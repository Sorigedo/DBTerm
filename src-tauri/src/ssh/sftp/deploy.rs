use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Serialize, serde::Deserialize, Clone, Debug)]
pub struct Change {
    pub path: String,
    pub kind: String,
    pub local: Option<String>,
    pub remote: Option<String>,
}

#[derive(Serialize, Default)]
pub struct Report {
    pub changes: Vec<Change>,
    pub equal: usize,
    pub excluded: usize,
}

fn valid_name(name: &str) -> Result<(), String> {
    validate_sftp_path(name)?;
    if !safe_download_entry_name(name) || name.contains(':') {
        return Err(format!("不支持的部署路径段：{name}"));
    }
    Ok(())
}

// Rules match one component at any depth. Only prefix/suffix wildcards.
fn excluded(name: &str, rules: &[String]) -> bool {
    name.starts_with(".dbterm-")
        || rules.iter().any(|rule| {
            if let Some(suffix) = rule.strip_prefix('*') {
                name.ends_with(suffix)
            } else if let Some(prefix) = rule.strip_suffix('*') {
                name.starts_with(prefix)
            } else {
                name == rule
            }
        })
}

pub(super) async fn digest(
    mut reader: impl AsyncRead + Unpin,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let mut hash = Sha256::new();
    let mut buf = vec![0; CHUNK];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消比较".into());
        }
        let n = tokio::time::timeout(std::time::Duration::from_secs(60), reader.read(&mut buf))
            .await
            .map_err(|_| "读取文件超时")?
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(format!("{:x}", hash.finalize()));
        }
        hash.update(&buf[..n]);
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    Dir,
    File,
    Other,
}
fn remote_kind(attr: &FileAttributes) -> Kind {
    if attr.is_symlink() {
        Kind::Other
    } else if attr.is_dir() {
        Kind::Dir
    } else if attr.is_regular() {
        Kind::File
    } else {
        Kind::Other
    }
}

pub(super) async fn compare(
    sftp: &SftpSession,
    root: &Path,
    base: &str,
    rules: &[String],
    cancel: &AtomicBool,
) -> Result<Report, String> {
    validate_roots(root, base)?;
    if rules.len() > 128
        || rules.iter().any(|r| {
            r.is_empty()
                || r.len() > 255
                || r.contains(['/', '\\'])
                || r.matches('*').count() > 1
                || (r.contains('*') && !r.starts_with('*') && !r.ends_with('*'))
        })
    {
        return Err("排除规则按名称匹配，仅允许在开头或结尾使用一个 *".into());
    }
    let mut report = Report::default();
    let mut stack = vec![(String::new(), true, true)];
    let mut visited = 0;
    while let Some((rel, has_local, has_remote)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消比较".into());
        }
        let mut names: BTreeMap<String, (Option<Kind>, Option<Kind>)> = BTreeMap::new();
        if has_local {
            let mut dir = tokio::fs::read_dir(root.join(&rel))
                .await
                .map_err(|e| format!("无法读取本地目录 {rel}：{e}"))?;
            while let Some(entry) = dir.next_entry().await.map_err(|e| e.to_string())? {
                visited += 1;
                if visited > MAX_DIR_ENTRIES {
                    return Err("比较条目过多，请选择较小的目录".into());
                }
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| "文件名不是 UTF-8")?;
                valid_name(&name)?;
                let ty = entry.file_type().await.map_err(|e| e.to_string())?;
                names.entry(name).or_default().0 = Some(if ty.is_dir() {
                    Kind::Dir
                } else if ty.is_file() {
                    Kind::File
                } else {
                    Kind::Other
                });
            }
        }
        if has_remote {
            let dir = if rel.is_empty() {
                base.to_string()
            } else {
                join_path(base, &rel)
            };
            let entries = sftp
                .read_dir(&dir)
                .await
                .map_err(|e| format!("无法读取远程目录 {dir}：{e}"))?;
            for entry in entries {
                visited += 1;
                if visited > MAX_DIR_ENTRIES {
                    return Err("比较条目过多，请选择较小的目录".into());
                }
                let name = entry.file_name();
                valid_name(&name)?;
                names.entry(name).or_default().1 = Some(remote_kind(&entry.metadata()));
            }
        }
        for (name, (left, right)) in names {
            if cancel.load(Ordering::Relaxed) {
                return Err("已取消比较".into());
            }
            if excluded(&name, rules) {
                report.excluded += 1;
                continue;
            }
            let path = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            validate_sftp_path(&join_path(base, &path))?;
            let mut change = Change {
                path: path.clone(),
                kind: String::new(),
                local: None,
                remote: None,
            };
            use Kind::*;
            change.kind = match (left, right) {
                (Some(Dir), Some(Dir) | None) | (None, Some(Dir)) => {
                    stack.push((path, left.is_some(), right.is_some()));
                    continue;
                }
                (Some(File), Some(File) | None) => {
                    let file = tokio::fs::File::open(root.join(&path))
                        .await
                        .map_err(|e| format!("{path}：{e}"))?;
                    change.local = Some(digest(file, cancel).await?);
                    if right.is_some() {
                        let file = sftp
                            .open(join_path(base, &path))
                            .await
                            .map_err(|e| format!("{path}：{e}"))?;
                        change.remote = Some(digest(file, cancel).await?);
                        if change.local == change.remote {
                            report.equal += 1;
                            continue;
                        }
                        "modified"
                    } else {
                        "new"
                    }
                }
                (None, Some(File)) => "remote",
                _ => "conflict",
            }
            .into();
            report.changes.push(change);
        }
    }
    report.changes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(report)
}

fn validate_roots(root: &Path, base: &str) -> Result<(), String> {
    validate_sftp_path(base)?;
    if !root.is_absolute() || !base.starts_with('/') || base.split('/').any(|p| p == "..") {
        return Err("请选择有效的绝对目录".into());
    }
    Ok(())
}

pub(super) async fn prepare(
    sftp: &SftpSession,
    root: &Path,
    base: &str,
    change: &Change,
) -> Result<(PathBuf, String), String> {
    validate_roots(root, base)?;
    if change.local.is_none()
        || !matches!(
            (change.kind.as_str(), change.remote.is_some()),
            ("new", false) | ("modified", true)
        )
    {
        return Err("只能上传新增或已修改的普通文件".into());
    }
    let mut local = root.to_path_buf();
    let mut remote = base.to_string();
    let mut parts = change.path.split('/').peekable();
    for name in parts.clone() {
        valid_name(name)?;
    }
    while let Some(name) = parts.next() {
        local.push(name);
        remote = join_path(&remote, name);
        validate_sftp_path(&remote)?;
        let meta = tokio::fs::symlink_metadata(&local)
            .await
            .map_err(|e| e.to_string())?;
        if parts.peek().is_none() {
            if !meta.is_file() {
                return Err("本地文件类型已改变，请重新比较".into());
            }
            break;
        }
        if !meta.is_dir() {
            return Err("本地目录已变更或为符号链接".into());
        }
        match sftp.symlink_metadata(&remote).await {
            Ok(attr) if remote_kind(&attr) == Kind::Dir => {}
            Err(russh_sftp::client::error::Error::Status(s))
                if s.status_code == russh_sftp::protocol::StatusCode::NoSuchFile =>
            {
                sftp.create_dir(&remote)
                    .await
                    .map_err(|e| format!("创建目录失败 {remote}：{e}"))?;
            }
            _ => return Err(format!("远程目录不可用或为符号链接：{remote}")),
        }
    }
    Ok((local, remote))
}

pub(super) async fn verify_target(
    sftp: &SftpSession,
    path: &str,
    change: &Change,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let actual = match sftp.symlink_metadata(path).await {
        Ok(attr) if remote_kind(&attr) == Kind::File => {
            let file = sftp.open(path).await.map_err(|e| e.to_string())?;
            Some(digest(file, cancel).await?)
        }
        Err(russh_sftp::client::error::Error::Status(s))
            if s.status_code == russh_sftp::protocol::StatusCode::NoSuchFile =>
        {
            None
        }
        _ => return Err("远端文件状态不可确认，已停止上传".into()),
    };
    if actual != change.remote {
        return Err("远程文件在比较后发生了变化，请重新比较".into());
    }
    Ok(())
}
