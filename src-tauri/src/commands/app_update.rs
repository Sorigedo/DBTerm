use futures::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::Mutex,
};

const RELEASE_API: &str = "https://api.github.com/repos/Sorigedo/DBTerm/releases";

#[derive(Clone, Deserialize)]
struct ReleaseAsset {
    name: String,
    size: u64,
    browser_download_url: String,
    digest: Option<String>,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRelease {
    current_version: String,
    latest_version: String,
    release_url: String,
    download_available: bool,
    asset_name: Option<String>,
    release_notes: Vec<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedUpdate {
    version: String,
    asset_name: String,
    size: u64,
}

#[derive(Clone, Serialize)]
struct DownloadProgress {
    version: String,
    downloaded: u64,
    total: Option<u64>,
}

struct ReadyUpdate {
    info: DownloadedUpdate,
    path: PathBuf,
    sha256: String,
}

fn update_state() -> &'static Mutex<Option<ReadyUpdate>> {
    static STATE: OnceLock<Mutex<Option<ReadyUpdate>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(None))
}

fn client(download: bool) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(if download { 60 } else { 15 }))
        .user_agent(concat!("DBTerm/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("无法初始化更新服务：{e}"))
}

fn matching_asset_for<'a>(
    release: &'a GitHubRelease,
    os: &str,
    arch: &str,
) -> Option<&'a ReleaseAsset> {
    let version = release
        .tag_name
        .strip_prefix('v')
        .unwrap_or(&release.tag_name);
    let suffixes: &[&str] = match (os, arch) {
        ("macos", "aarch64") => &["macOS-Apple-Silicon-M-series.dmg", "macos-aarch64.dmg"],
        ("macos", "x86_64") => &["macOS-Intel.dmg", "macos-x86_64.dmg"],
        ("windows", "aarch64") => &["windows-aarch64-setup.exe"],
        ("windows", "x86_64") => &["windows-x86_64-setup.exe"],
        _ => return None,
    };
    suffixes.iter().find_map(|suffix| {
        let name = format!("DBTerm-v{version}-{suffix}");
        release
            .assets
            .iter()
            .find(|asset| asset.name == name && asset.size > 0)
    })
}

fn matching_asset(release: &GitHubRelease) -> Option<&ReleaseAsset> {
    matching_asset_for(release, std::env::consts::OS, std::env::consts::ARCH)
}

fn release_notes(body: Option<&str>) -> Vec<String> {
    body.unwrap_or_default()
        .lines()
        .map(str::trim)
        .take_while(|line| !matches!(*line, "## 安装包" | "## 发布说明"))
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.trim_start_matches(['-', '*', '+', ' ', '\t']).trim())
        .filter(|line| !line.is_empty())
        .map(|line| line.replace("**", "").replace('`', ""))
        .take(12)
        .collect()
}

async fn fetch_release(version: Option<&str>) -> Result<Option<GitHubRelease>, String> {
    let mut url = reqwest::Url::parse(RELEASE_API).map_err(|e| e.to_string())?;
    {
        let mut segments = url.path_segments_mut().map_err(|_| "更新服务地址无效")?;
        if let Some(version) = version {
            segments.push("tags").push(version);
        } else {
            segments.push("latest");
        }
    }
    let response = client(false)?
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("无法连接更新服务：{e}"))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let release: GitHubRelease = response
        .error_for_status()
        .map_err(|e| format!("更新服务暂时不可用：{e}"))?
        .json()
        .await
        .map_err(|e| format!("无法读取版本信息：{e}"))?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    Ok(Some(release))
}

#[tauri::command]
pub async fn check_app_update(app: tauri::AppHandle) -> Result<Option<AppRelease>, String> {
    let Some(release) = fetch_release(None).await? else {
        return Ok(None);
    };
    let asset_name = matching_asset(&release).map(|asset| asset.name.clone());
    Ok(Some(AppRelease {
        current_version: app.package_info().version.to_string(),
        latest_version: release.tag_name,
        release_url: "https://github.com/Sorigedo/DBTerm/releases/latest".into(),
        download_available: asset_name.is_some(),
        asset_name,
        release_notes: release_notes(release.body.as_deref()),
    }))
}

#[tauri::command]
pub async fn download_app_update(
    app: tauri::AppHandle,
    version: String,
) -> Result<DownloadedUpdate, String> {
    let mut state = update_state()
        .try_lock()
        .map_err(|_| "更新正在处理中，请稍候")?;
    if let Some(ready) = state.as_ref() {
        if ready.info.version == version && verify_download(ready).await.is_ok() {
            return Ok(ready.info.clone());
        }
    }
    let release = fetch_release(Some(&version))
        .await?
        .ok_or("该版本暂时无法下载，请重新检查更新")?;
    let asset = matching_asset(&release)
        .ok_or("该版本尚未提供适合当前系统的安装包")?
        .clone();
    let url = reqwest::Url::parse(&asset.browser_download_url).map_err(|_| "安装包地址无效")?;
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || !url
            .path()
            .starts_with("/Sorigedo/DBTerm/releases/download/")
    {
        return Err("更新服务返回的安装包地址无效".into());
    }
    let root = app
        .path()
        .app_cache_dir()
        .map_err(|e| format!("无法获取更新缓存目录：{e}"))?
        .join("updates");
    let dir = root.join(uuid::Uuid::new_v4().to_string());
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("无法创建更新缓存：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .await
            .map_err(|e| e.to_string())?;
    }
    let path = dir.join(&asset.name);
    let partial = dir.join("download.part");
    let result = async {
        let progress = |downloaded| {
            let _ = app.emit(
                "app:update-download-progress",
                DownloadProgress {
                    version: version.clone(),
                    downloaded,
                    total: Some(asset.size),
                },
            );
        };
        let sha256 = download_asset(
            &client(true)?,
            url,
            asset.size,
            asset.digest.as_deref(),
            &partial,
            &path,
            progress,
        )
        .await?;
        let downloaded = asset.size;
        Ok(ReadyUpdate {
            info: DownloadedUpdate {
                version: version.clone(),
                asset_name: asset.name,
                size: downloaded,
            },
            path,
            sha256,
        })
    }
    .await;
    match result {
        Ok(ready) => {
            if let Some(previous) = state.take() {
                if let Some(dir) = previous.path.parent() {
                    let _ = tokio::fs::remove_dir_all(dir).await;
                }
            }
            let info = ready.info.clone();
            *state = Some(ready);
            Ok(info)
        }
        Err(error) => {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            Err(error)
        }
    }
}

// Streaming core shared by the official-release command and isolated network tests.
async fn download_asset<F: Fn(u64)>(
    client: &reqwest::Client,
    url: reqwest::Url,
    size: u64,
    digest: Option<&str>,
    partial: &Path,
    path: &Path,
    progress: F,
) -> Result<String, String> {
    let result = async {
        let response = client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("下载安装包失败：{e}"))?
            .error_for_status()
            .map_err(|e| format!("下载安装包失败：{e}"))?;
        let mut file = tokio::fs::File::create(&partial)
            .await
            .map_err(|e| format!("无法保存安装包：{e}"))?;
        let mut stream = response.bytes_stream();
        let mut downloaded = 0u64;
        let mut hash = Sha256::new();
        let mut last_progress = Instant::now();
        progress(0);
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("下载中断，请重试：{e}"))?;
            downloaded = downloaded
                .checked_add(chunk.len() as u64)
                .ok_or("安装包大小无效")?;
            if downloaded > size {
                return Err("安装包大小与发布信息不一致，请重试".into());
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("保存安装包失败：{e}"))?;
            hash.update(&chunk);
            if last_progress.elapsed() >= Duration::from_millis(150) {
                progress(downloaded);
                last_progress = Instant::now();
            }
        }
        file.flush()
            .await
            .map_err(|e| format!("保存安装包失败：{e}"))?;
        file.sync_all()
            .await
            .map_err(|e| format!("保存安装包失败：{e}"))?;
        drop(file);
        let sha256 = hex::encode(hash.finalize());
        if downloaded != size {
            return Err("安装包下载不完整，请重试".into());
        }
        if let Some(digest) = digest.and_then(|digest| digest.strip_prefix("sha256:")) {
            if !sha256.eq_ignore_ascii_case(digest) {
                return Err("安装包完整性校验失败，请重试".into());
            }
        }
        tokio::fs::rename(&partial, &path)
            .await
            .map_err(|e| format!("保存安装包失败：{e}"))?;
        progress(downloaded);
        Ok(sha256)
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(partial).await;
    }
    result
}

async fn verify_download(ready: &ReadyUpdate) -> Result<(), String> {
    let mut file = tokio::fs::File::open(&ready.path)
        .await
        .map_err(|e| format!("无法读取已下载的安装包，请重新下载：{e}"))?;
    let mut hash = Sha256::new();
    let mut count = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buffer)
            .await
            .map_err(|e| format!("读取安装包失败：{e}"))?;
        if n == 0 {
            break;
        }
        count += n as u64;
        hash.update(&buffer[..n]);
    }
    if count != ready.info.size || hex::encode(hash.finalize()) != ready.sha256 {
        return Err("已下载的安装包发生变化，请重新下载".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn install_app_update(app: tauri::AppHandle, version: String) -> Result<(), String> {
    let state = update_state()
        .try_lock()
        .map_err(|_| "更新正在处理中，请稍候")?;
    let ready = state
        .as_ref()
        .filter(|ready| ready.info.version == version)
        .ok_or("请先下载安装包")?;
    verify_download(ready).await?;
    let installer = ready.path.clone();
    tokio::task::spawn_blocking(move || prepare_install(&installer))
        .await
        .map_err(|e| format!("无法准备安装：{e}"))??;
    crate::EXIT_CONFIRMED.store(true, std::sync::atomic::Ordering::SeqCst);
    app.exit(0);
    Ok(())
}

#[cfg(target_os = "macos")]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(target_os = "windows")]
fn powershell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn prepare_install(_installer: &Path) -> Result<(), String> {
    Err("当前系统请从发布页面下载安装包".into())
}

#[cfg(target_os = "macos")]
fn prepare_install(installer: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let current_app = exe
        .ancestors()
        .find(|path| path.extension().is_some_and(|ext| ext == "app"))
        .ok_or("请在已安装的 DBTerm 应用中执行自动安装")?;
    prepare_macos_install(installer, current_app, std::process::id())
}

#[cfg(target_os = "macos")]
fn prepare_macos_install(installer: &Path, current_app: &Path, pid: u32) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let target = if current_app.starts_with("/Volumes")
        || current_app.to_string_lossy().contains("/AppTranslocation/")
    {
        PathBuf::from("/Applications/DBTerm.app")
    } else {
        current_app.to_path_buf()
    };
    let dir = installer.parent().ok_or("安装包目录无效")?;
    let mount = dir.join("mount");
    let staged = dir.join("DBTerm.app");
    std::fs::create_dir_all(&mount).map_err(|e| e.to_string())?;
    let attached = Command::new("/usr/bin/hdiutil")
        .args(["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mount)
        .arg(installer)
        .output()
        .map_err(|e| format!("无法打开安装包：{e}"))?;
    if !attached.status.success() {
        return Err(format!(
            "无法打开安装包：{}",
            String::from_utf8_lossy(&attached.stderr)
        ));
    }
    let stage_result = (|| {
        let source = mount.join("DBTerm.app");
        let bundle_id = Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", "Print :CFBundleIdentifier"])
            .arg(source.join("Contents/Info.plist"))
            .output()
            .map_err(|e| e.to_string())?;
        if !bundle_id.status.success()
            || String::from_utf8_lossy(&bundle_id.stdout).trim() != "com.dbterm.client"
        {
            return Err("安装包内未找到正确的 DBTerm 应用".into());
        }
        let result = Command::new("/usr/bin/ditto")
            .arg(&source)
            .arg(&staged)
            .output()
            .map_err(|e| e.to_string())?;
        if !result.status.success() {
            return Err(format!(
                "准备应用失败：{}",
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        Ok::<(), String>(())
    })();
    let _ = Command::new("/usr/bin/hdiutil")
        .args(["detach", "-quiet"])
        .arg(&mount)
        .status();
    stage_result?;
    let script = macos_install_script(&target, &staged, dir, pid)?;
    let helper = dir.join("install-update.sh");
    std::fs::write(&helper, script).map_err(|e| format!("无法准备更新程序：{e}"))?;
    Command::new("/bin/sh")
        .arg(helper)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法启动更新程序：{e}"))?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_install_script(
    target: &Path,
    staged: &Path,
    dir: &Path,
    pid: u32,
) -> Result<String, String> {
    let id = uuid::Uuid::new_v4();
    let backup = target.with_file_name(format!(".DBTerm-backup-{id}.app"));
    let next = target.with_file_name(format!(".DBTerm-next-{id}.app"));
    let q = |path: &Path| shell_quote(&path.to_string_lossy());
    // Build the replacement beside the target before moving the working app away.
    let replace = format!("set -e; /bin/rm -rf {next}; /usr/bin/ditto {staged} {next}; if [ -e {target} ]; then /bin/mv {target} {backup}; fi; if /bin/mv {next} {target}; then /bin/rm -rf {backup} || true; else if [ -e {backup} ]; then /bin/mv {backup} {target}; fi; exit 1; fi", target=q(&target), backup=q(&backup), staged=q(&staged), next=q(&next));
    let privileged = format!(
        "do shell script {} with administrator privileges",
        serde_json::to_string(&replace).map_err(|e| e.to_string())?
    );
    let script = format!("#!/bin/sh\nfor attempt in $(/usr/bin/seq 1 240); do\n /bin/kill -0 {pid} 2>/dev/null || break\n /bin/sleep 0.25\ndone\n/bin/kill -0 {pid} 2>/dev/null && exit 1\nif /bin/sh -c {replace} || /usr/bin/osascript -e {privileged}; then\n /usr/bin/open {target}\n /bin/rm -rf {dir}\nelse\n /usr/bin/osascript -e 'display alert \"DBTerm 更新未完成\" message \"安装未能完成，原应用已保留。请重新打开 DBTerm 后重试。\"'\nfi\n", pid=pid, replace=shell_quote(&replace), privileged=shell_quote(&privileged), target=q(&target), dir=q(dir));
    Ok(script)
}

#[cfg(target_os = "windows")]
fn prepare_install(installer: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let dir = installer.parent().ok_or("安装包目录无效")?;
    let helper = dir.join("install-update.ps1");
    let script = format!("$ErrorActionPreference = 'Stop'\nWait-Process -Id {pid} -ErrorAction SilentlyContinue\ntry {{\n $installer = Start-Process -FilePath {installer} -Verb RunAs -PassThru\n $installer.WaitForExit()\n if ($installer.ExitCode -eq 0) {{ Remove-Item -LiteralPath {dir} -Recurse -Force }} else {{ throw ('安装程序退出代码：' + $installer.ExitCode) }}\n}} catch {{\n Add-Type -AssemblyName System.Windows.Forms\n [System.Windows.Forms.MessageBox]::Show('更新未完成，请重新打开 DBTerm 后重试。', 'DBTerm 更新')\n}}\n", pid=std::process::id(), installer=powershell_quote(&installer.to_string_lossy()), dir=powershell_quote(&dir.to_string_lossy()));
    std::fs::write(&helper, format!("\u{feff}{script}"))
        .map_err(|e| format!("无法准备更新程序：{e}"))?;
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(helper)
        .creation_flags(0x08000000 | 0x00000008)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法启动更新程序：{e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_exact_platform_installer() {
        let mut release = GitHubRelease {
            tag_name: "v0.2.11".into(),
            draft: false,
            prerelease: false,
            body: None,
            assets: vec![],
        };
        for (os, arch, suffix) in [
            ("macos", "aarch64", "macos-aarch64.dmg"),
            ("macos", "x86_64", "macos-x86_64.dmg"),
            ("macos", "aarch64", "macOS-Apple-Silicon-M-series.dmg"),
            ("macos", "x86_64", "macOS-Intel.dmg"),
            ("windows", "x86_64", "windows-x86_64-setup.exe"),
            ("windows", "aarch64", "windows-aarch64-setup.exe"),
        ] {
            let name = format!("DBTerm-v0.2.11-{suffix}");
            release.assets.push(ReleaseAsset {
                name: name.clone(),
                size: 1,
                browser_download_url: String::new(),
                digest: None,
            });
            assert_eq!(matching_asset_for(&release, os, arch).unwrap().name, name);
        }
        assert!(matching_asset_for(&release, "linux", "x86_64").is_none());
        release.tag_name = "0.2.12".into();
        assert!(matching_asset_for(&release, "macos", "aarch64").is_none());
    }

    #[test]
    fn release_notes_exclude_installer_instructions() {
        assert_eq!(
            release_notes(Some(
                "## DBTerm v0.2.11
- 更新内容
## 安装包
- Intel"
            )),
            ["更新内容"]
        );
    }

    #[tokio::test]
    async fn rejects_changed_or_truncated_download_before_installation() {
        let path = std::env::temp_dir().join(format!("dbterm-verify-{}", uuid::Uuid::new_v4()));
        tokio::fs::write(&path, b"installer").await.unwrap();
        let ready = ReadyUpdate {
            info: DownloadedUpdate {
                version: "v0.2.3".into(),
                asset_name: "update.dmg".into(),
                size: 9,
            },
            path: path.clone(),
            sha256: hex::encode(Sha256::digest(b"installer")),
        };
        assert!(verify_download(&ready).await.is_ok());
        tokio::fs::write(&path, b"modified!").await.unwrap();
        assert!(verify_download(&ready).await.is_err());
        tokio::fs::write(&path, b"short").await.unwrap();
        assert!(verify_download(&ready).await.is_err());
        tokio::fs::remove_file(path).await.unwrap();
    }

    #[tokio::test]
    async fn streams_http_chunks_and_rejects_incomplete_or_invalid_downloads() {
        use std::sync::{Arc, Mutex};
        use tokio::net::TcpListener;
        let root = std::env::temp_dir().join(format!("dbterm-download-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&root).await.unwrap();
        for (case, body, expected_size, digest, success) in [
            ("chunked", "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n4\r\ninst\r\n5\r\naller\r\n0\r\n\r\n", 9, Some(format!("sha256:{}", hex::encode(Sha256::digest(b"installer")))), true),
            ("truncated", "HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\nshort", 9, None, false),
            ("digest", "HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\ninstaller", 9, Some(format!("sha256:{}", "0".repeat(64))), false),
            ("oversize", "HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\ninstaller", 8, None, false),
            ("missing", "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", 9, None, false),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0u8; 4096];
                stream.read(&mut request).await.unwrap();
                for chunk in body.as_bytes().chunks(11) {
                    if stream.write_all(chunk).await.is_err() { break; }
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            });
            let partial = root.join(format!("{case}.part"));
            let path = root.join(case);
            let events = Arc::new(Mutex::new(Vec::new()));
            let values = events.clone();
            let http = reqwest::Client::builder().no_proxy().build().unwrap();
            let result = download_asset(&http, format!("http://{address}/installer").parse().unwrap(), expected_size, digest.as_deref(), &partial, &path, move |value| { values.lock().unwrap().push(value); }).await;
            assert_eq!(result.is_ok(), success, "{case}: {result:?}");
            assert!(!partial.exists(), "partial must be cleaned for {case}");
            assert_eq!(path.exists(), success, "only publish a verified file for {case}");
            if success {
                assert_eq!(tokio::fs::read(&path).await.unwrap(), b"installer");
                let progress = events.lock().unwrap();
                assert_eq!(progress.first(), Some(&0));
                assert_eq!(progress.last(), Some(&9));
            }
            server.await.unwrap();
        }
        tokio::fs::remove_dir_all(root).await.unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn installs_real_dmg_after_parent_exit_and_relaunches_the_app() {
        use std::{os::unix::fs::PermissionsExt, process::Command};
        let root = std::env::temp_dir().join(format!("dbterm-dmg-{}", uuid::Uuid::new_v4()));
        let source = root.join("source/DBTerm.app");
        let target = root.join("installed/DBTerm.app");
        let cache = root.join("cache");
        let marker = root.join("relaunched");
        std::fs::create_dir_all(source.join("Contents/MacOS")).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(target.join("old-version"), "old").unwrap();
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.dbterm.client</string><key>CFBundleExecutable</key><string>DBTerm</string><key>CFBundleName</key><string>DBTerm</string><key>CFBundlePackageType</key><string>APPL</string><key>CFBundleVersion</key><string>0.2.3</string><key>LSUIElement</key><true/></dict></plist>"#;
        std::fs::write(source.join("Contents/Info.plist"), plist).unwrap();
        let executable = source.join("Contents/MacOS/DBTerm");
        std::fs::write(
            &executable,
            format!(
                "#!/bin/sh\n/usr/bin/touch {}\n",
                shell_quote(&marker.to_string_lossy())
            ),
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        let image = cache.join("update.dmg");
        let created = Command::new("/usr/bin/hdiutil")
            .args(["create", "-quiet", "-srcfolder"])
            .arg(root.join("source"))
            .args(["-volname", "DBTermUpdateTest", "-format", "UDZO"])
            .arg(&image)
            .output()
            .unwrap();
        assert!(
            created.status.success(),
            "{}",
            String::from_utf8_lossy(&created.stderr)
        );
        let mut parent = Command::new("/bin/sleep").arg("20").spawn().unwrap();
        prepare_macos_install(&image, &target, parent.id()).unwrap();
        assert!(
            target.join("old-version").exists(),
            "must preserve active app before parent exits"
        );
        parent.kill().unwrap();
        parent.wait().unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while (!marker.exists() || cache.exists()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(marker.exists(), "new app must actually be launched");
        assert!(!target.join("old-version").exists());
        assert!(target.join("Contents/MacOS/DBTerm").exists());
        assert!(
            !cache.exists(),
            "download, mounted image and helper must be cleaned"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn quotes_installer_paths_without_shell_interpolation() {
        assert_eq!(shell_quote("/Users/O'Brien/$x"), "'/Users/O'\\''Brien/$x'");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_update_script_replaces_app_and_cleans_download_cache() {
        let root =
            std::env::temp_dir().join(format!("dbterm-update-test-{}", uuid::Uuid::new_v4()));
        let target = root.join("O'Brien $target.app");
        let cache = root.join("download cache");
        let staged = cache.join("DBTerm.app");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::write(target.join("version"), "old").unwrap();
        std::fs::write(staged.join("version"), "new").unwrap();
        let script = macos_install_script(&target, &staged, &cache, u32::MAX).unwrap();
        let helper = root.join("update.sh");
        std::fs::write(&helper, script).unwrap();
        assert!(std::process::Command::new("/bin/sh")
            .arg("-n")
            .arg(&helper)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("/bin/sh")
            .arg(&helper)
            .status()
            .unwrap()
            .success());
        assert_eq!(
            std::fs::read_to_string(target.join("version")).unwrap(),
            "new"
        );
        assert!(!cache.exists());
        assert!(!root.join("$target.app").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn quotes_powershell_paths_without_interpolation() {
        assert_eq!(
            powershell_quote("C:\\O'Brien\\$x.exe"),
            "'C:\\O''Brien\\$x.exe'"
        );
    }
}
