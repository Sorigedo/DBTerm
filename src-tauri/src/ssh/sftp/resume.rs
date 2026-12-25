use super::*;
use russh_sftp::client::fs::File;
use sha2::{Digest, Sha256};
use std::io::SeekFrom;
use tokio::io::{AsyncSeek, AsyncSeekExt};

async fn check_boundary(
    local: &mut (impl AsyncRead + AsyncSeek + Unpin),
    remote: &mut (impl AsyncRead + AsyncSeek + Unpin),
    offset: u64,
) -> Result<(), String> {
    let start = offset.saturating_sub(CHUNK as u64);
    let mut a = vec![0; (offset - start) as usize];
    let mut b = vec![0; a.len()];
    local
        .seek(SeekFrom::Start(start))
        .await
        .map_err(|e| e.to_string())?;
    remote
        .seek(SeekFrom::Start(start))
        .await
        .map_err(|e| e.to_string())?;
    local.read_exact(&mut a).await.map_err(|e| e.to_string())?;
    remote.read_exact(&mut b).await.map_err(|e| e.to_string())?;
    if a != b {
        return Err("断点前内容已变化，已停止续传".into());
    }
    Ok(())
}

pub(super) async fn download(
    sftp: &SftpSession,
    path: &str,
    original: Option<&FileAttributes>,
    local: &mut tokio::fs::File,
    offset: u64,
) -> Result<File, String> {
    let before = original.ok_or("缺少源文件信息，无法续传")?;
    let mut file = sftp.open(path).await.map_err(|e| e.to_string())?;
    let after = file.metadata().await.map_err(|e| e.to_string())?;
    if before.size.is_none()
        || before.mtime.is_none()
        || before.size != after.size
        || before.mtime != after.mtime
        || offset > after.size.unwrap_or_default()
    {
        return Err("远程文件信息已变化或不完整，无法续传".into());
    }
    local.flush().await.map_err(|e| e.to_string())?;
    check_boundary(local, &mut file, offset).await?;
    Ok(file)
}

// Only flushed SFTP writes are checkpoints. Unacknowledged bytes are rewritten.
#[derive(Default)]
pub(super) struct Checkpoint {
    offset: u64,
    hash: Option<Sha256>,
}
impl Checkpoint {
    pub(super) async fn send(
        &mut self,
        local: &mut tokio::fs::File,
        file: File,
        cancel: &AtomicBool,
        mut progress: impl FnMut(u64),
        hash: &mut Option<Sha256>,
    ) -> Result<(), String> {
        let mut writer = tokio::io::BufWriter::with_capacity(CHUNK * 4, file);
        let mut pos = self.offset;
        let mut buf = vec![0; CHUNK];
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("传输已取消".into());
            }
            let n = local
                .read(&mut buf)
                .await
                .map_err(|e| format!("读取本地文件失败: {e}"))?;
            if n == 0 {
                break;
            }
            tokio::time::timeout(
                std::time::Duration::from_secs(60),
                writer.write_all(&buf[..n]),
            )
            .await
            .map_err(|_| "写入远程文件超时")?
            .map_err(|e| format!("写入远程文件失败: {e}"))?;
            if let Some(digest) = hash.as_mut() {
                digest.update(&buf[..n]);
            }
            pos += n as u64;
            if pos - self.offset >= 4 * 1024 * 1024 {
                writer
                    .flush()
                    .await
                    .map_err(|e| format!("刷新远程文件失败: {e}"))?;
                self.offset = pos;
                self.hash = hash.clone();
            }
            progress(pos);
        }
        writer
            .flush()
            .await
            .map_err(|e| format!("刷新远程文件失败: {e}"))?;
        writer
            .into_inner()
            .shutdown()
            .await
            .map_err(|e| format!("关闭上传文件失败: {e}"))?;
        Ok(())
    }

    pub(super) async fn reopen(
        &self,
        sftp: &SftpSession,
        temporary: &str,
        local: &mut tokio::fs::File,
        before: &std::fs::Metadata,
        hash: &mut Option<Sha256>,
    ) -> Result<File, String> {
        use russh_sftp::protocol::OpenFlags;
        let after = local.metadata().await.map_err(|e| e.to_string())?;
        if before.len() != after.len()
            || before.modified().is_err()
            || before.modified().ok() != after.modified().ok()
        {
            return Err("本地文件已变化，已停止续传".into());
        }
        let attrs = sftp
            .symlink_metadata(temporary)
            .await
            .map_err(|e| e.to_string())?;
        if !attrs.is_regular()
            || attrs.is_symlink()
            || !attrs
                .size
                .is_some_and(|len| len >= self.offset && len <= after.len())
        {
            return Err("暂存文件已变化，无法续传".into());
        }
        let mut file = sftp
            .open_with_flags(temporary, OpenFlags::READ | OpenFlags::WRITE)
            .await
            .map_err(|e| e.to_string())?;
        check_boundary(local, &mut file, self.offset).await?;
        if self.offset > 0 {
            *hash = self.hash.clone();
        } else if hash.is_some() {
            *hash = Some(Sha256::new());
        }
        Ok(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn resume_checks_bytes_and_leaves_both_at_exact_offset() {
        let input = vec![5; CHUNK + 37];
        let mut local = std::io::Cursor::new(input.clone());
        let mut remote = std::io::Cursor::new(input);
        check_boundary(&mut local, &mut remote, CHUNK as u64 + 1)
            .await
            .unwrap();
        assert_eq!(remote.position(), CHUNK as u64 + 1);
        assert_eq!(local.position(), remote.position());
        remote.get_mut()[CHUNK] = 6;
        assert!(check_boundary(&mut local, &mut remote, CHUNK as u64 + 1)
            .await
            .is_err());
        assert!(check_boundary(&mut local, &mut remote, CHUNK as u64 + 100)
            .await
            .is_err());
    }
}

#[cfg(test)]
pub(super) async fn check_upload_resume(sftp: &SftpSession, root: &Path) {
    let path = root.join("local.bin");
    let data = b"abcdef0123456789";
    std::fs::write(&path, data).unwrap();
    let mut local = tokio::fs::File::open(&path).await.unwrap();
    let meta = local.metadata().await.unwrap();
    let (target, mut stage) = create_upload_temp(sftp, "/dest").await.unwrap();
    stage.write_all(b"abcdefXXXX").await.unwrap();
    stage.shutdown().await.unwrap();
    let mut attrs = FileAttributes::empty();
    attrs.permissions = Some(0o100600);
    attrs.size = Some(10);
    sftp.set_metadata(&target, attrs).await.unwrap();
    let mut hash = Sha256::new();
    hash.update(&data[..6]);
    let mut checkpoint = Checkpoint {
        offset: 6,
        hash: Some(hash),
    };
    let mut state = Some(Sha256::new());
    let file = checkpoint
        .reopen(sftp, &target, &mut local, &meta, &mut state)
        .await
        .unwrap();
    let mut progress = 0;
    checkpoint
        .send(
            &mut local,
            file,
            &AtomicBool::new(false),
            |pos| progress = pos,
            &mut state,
        )
        .await
        .unwrap();
    assert_eq!(progress, data.len() as u64);
    assert_eq!(state.unwrap().finalize(), Sha256::digest(data));
    let mut actual = Vec::new();
    sftp.open(&target)
        .await
        .unwrap()
        .read_to_end(&mut actual)
        .await
        .unwrap();
    assert_eq!(actual, data);
    cleanup_upload_temp(sftp, &target).await;
}
