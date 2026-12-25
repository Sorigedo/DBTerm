use super::*;
use russh::ChannelMsg;
use std::time::Duration;
use tokio::time::timeout;

// Only the generated UUID enters the command. Send the absolute directory and NUL-delimited ./names
// on stdin so neither the login shell nor tar parses file names as options.
const COMMAND: &str = r#"sh -c 'IFS= read -r dir && cd "$dir" && exec tar -czf - --null -T -'"#;

// Publish with a hard link so a concurrent file is never overwritten.
fn remote_command(id: uuid::Uuid) -> String {
    format!(
        r#"sh -c '
IFS= read -r dir && cd "$dir" || exit 1
umask 077
mkdir .dbterm-{id} || exit 1
trap "rm -f .dbterm-{id}/data; rmdir .dbterm-{id}" EXIT
tar -czf .dbterm-{id}/data --null -T - && ln .dbterm-{id}/data DBterm-{id}.tar.gz
'"#
    )
}

fn manifest(directory: &str, names: &[String]) -> Result<Vec<u8>, String> {
    validate_sftp_path(directory)?;
    if !directory.starts_with('/') || directory.split('/').any(|s| s == "..") {
        return Err("请选择远程绝对目录".into());
    }
    if names.is_empty() || names.len() > MAX_DIR_ENTRIES {
        return Err("请选择文件或分批打包".into());
    }
    let mut input = format!("{directory}\n").into_bytes();
    for name in names {
        validate_sftp_path(name)?;
        if !safe_download_entry_name(name) {
            return Err("压缩列表包含非法文件名".into());
        }
        input.extend_from_slice(b"./");
        input.extend_from_slice(name.as_bytes());
        input.push(0);
    }
    Ok(input)
}

pub async fn create(
    config: &ConnConfig,
    password: Option<&str>,
    directory: &str,
    names: &[String],
    local_dir: Option<&Path>,
    transfer_id: &str,
    app: &tauri::AppHandle,
) -> Result<String, String> {
    let input = manifest(directory, names)?;
    let extra = SshExtra::from_config(config);
    if extra.sftp_sudo {
        return Err("提权 SFTP 不支持远程打包，请使用普通下载".into());
    }
    let id = uuid::Uuid::new_v4();
    let name = format!("DBterm-{id}.tar.gz");
    let target = local_dir.map(|dir| dir.join(&name));
    let command = if target.is_some() {
        COMMAND.to_string()
    } else {
        remote_command(id)
    };
    let (cancel, _guard) = register_cancel(transfer_id);
    let mut progress = ProgressEmitter::new(app, &config.id, transfer_id, &name, "download", 0);
    let mut transferred = 0u64;
    let stream = async {
        let limit = Duration::from_secs(extra.connect_timeout.clamp(5, 300));
        let (_handle, channel) = timeout(limit, async {
            let (handle, _) = connect_and_auth(config, password, None).await?;
            let channel = handle
                .channel_open_session()
                .await
                .map_err(|e| e.to_string())?;
            channel
                .exec(true, command.as_str())
                .await
                .map_err(|e| e.to_string())?;
            Ok::<_, String>((handle, channel))
        })
        .await
        .map_err(|_| "连接打包通道超时")??;
        let mut output = match &target {
            Some(path) => Some(LocalDownloadStage::file(path).await?),
            None => None,
        };
        let (mut reader, writer) = channel.split();
        let send = async {
            writer
                .data(input.as_slice())
                .await
                .map_err(|e| e.to_string())?;
            writer.eof().await.map_err(|e| e.to_string())
        };
        let receive = async {
            let mut status = None;
            let mut header = Vec::new();
            let mut stderr = Vec::new();
            loop {
                match timeout(Duration::from_secs(600), reader.wait())
                    .await
                    .map_err(|_| "等待压缩数据超时")?
                {
                    Some(ChannelMsg::Data { data }) => {
                        let Some((_, file)) = output.as_mut() else {
                            continue;
                        };
                        header.extend(data.iter().take(3 - header.len()).copied());
                        file.write_all(&data)
                            .await
                            .map_err(|e| format!("写入压缩包失败：{e}"))?;
                        transferred += data.len() as u64;
                        progress.tick(transferred);
                    }
                    Some(ChannelMsg::ExtendedData { data, .. }) => {
                        stderr.extend(data.iter().take(2048 - stderr.len()).copied());
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => status = Some(exit_status),
                    Some(ChannelMsg::Failure | ChannelMsg::ExitSignal { .. }) => {
                        return Err("远端拒绝或中断打包".to_string())
                    }
                    Some(ChannelMsg::Close) | None => break,
                    _ => {}
                }
            }
            if status != Some(0)
                || (output.is_some() && (header != [0x1f, 0x8b, 8] || transferred < 18))
            {
                return Err(format!(
                    "打包失败，请检查 SSH 命令权限和 tar --null 支持，或改用普通下载。{}",
                    String::from_utf8_lossy(&stderr)
                ));
            }
            if let Some((_, file)) = output.as_mut() {
                file.flush().await.map_err(|e| e.to_string())?;
            }
            Ok(())
        };
        tokio::try_join!(send, receive)?;
        Ok::<_, String>(output.map(|(stage, _)| stage))
    };
    let stage = tokio::select! {
        result = stream => result?,
        _ = async {
            while !cancel.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        } => return Err("传输已取消".into()),
    };
    let (Some(stage), Some(target)) = (stage, target) else {
        return Ok(join_path(directory, &name));
    };
    if cancel.load(Ordering::Relaxed) {
        return Err("传输已取消".into());
    }
    stage.commit(&target).await?;
    progress.finish(transferred, None);
    Ok(target.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_names_are_data() {
        assert_eq!(
            manifest("/a b", &["-C".into(), "$(x) '中文".into()]).unwrap(),
            "/a b\n./-C\0./$(x) '中文\0".as_bytes()
        );
        for name in ["", "..", ".", "../escape", "a/b", "a\\b", "x\n", "x\0y"] {
            assert!(manifest("/", &[name.into()]).is_err());
        }
        assert!(manifest("/a\nb", &["a".into()]).is_err());
        assert!(manifest("/", &[]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn archive_stream_includes_only_selected_entries() {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let root = std::env::temp_dir().join(format!("dbterm archive {}", uuid::Uuid::new_v4()));
        let dir = root.join("code");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.php"), b"<?php echo 42;").unwrap();
        std::fs::write(root.join("-C"), b"literal").unwrap();
        std::fs::write(root.join("unselected"), b"private").unwrap();
        let input = manifest(root.to_str().unwrap(), &["-C".into(), "code".into()]).unwrap();
        let mut child = Command::new("sh")
            .args(["-c", COMMAND])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&input).unwrap();
        let output = child.wait_with_output().unwrap();
        let id = uuid::Uuid::new_v4();
        let saved = root.join(format!("DBterm-{id}.tar.gz"));
        let run = |input: &[u8]| {
            let mut child = Command::new("sh")
                .args(["-c", &remote_command(id)])
                .stdin(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(input).unwrap();
            child.wait().unwrap().success()
        };
        assert!(!run(
            &manifest(root.to_str().unwrap(), &["missing".into()]).unwrap()
        ));
        assert!(!saved.exists());
        assert!(run(&input));
        let bytes = std::fs::read(&saved).unwrap();
        assert!(bytes.starts_with(&[31, 139, 8]));
        assert!(!run(&input));
        assert_eq!(std::fs::read(&saved).unwrap(), bytes);
        assert!(!root.join(format!(".dbterm-{id}")).exists());
        std::fs::remove_dir_all(&root).unwrap();
        assert!(output.status.success());
        let mut list = Command::new("tar")
            .args(["-tzf", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        list.stdin
            .take()
            .unwrap()
            .write_all(&output.stdout)
            .unwrap();
        let result = list.wait_with_output().unwrap();
        assert!(result.status.success());
        let files = String::from_utf8(result.stdout).unwrap();
        assert!(files.contains("./-C") && files.contains("./code/index.php"));
        assert!(!files.contains("unselected"));
    }
}
