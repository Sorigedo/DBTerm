use crate::{
    keychain,
    models::{ConnConfig, DiskEntry, FileEntry, ProcessInfo, ServerPerf},
    ssh::{SshCmd, SshHandle, SshState, safe_lock},
    storage::StorageState,
};
use tauri::{Manager, State};
use tokio::sync::mpsc;

// exec_command caps collected output at 32 MiB; Base64 expands by 4/3.
const REMOTE_DOWNLOAD_MAX_BYTES: u64 = 24 * 1024 * 1024;

/// Publish a fallback download without truncating an existing local file.
/// The staging file is a sibling so the final rename is atomic on Unix/macOS.
/// Existing symlinks and non-regular files are rejected before publication.
async fn publish_download_bytes(target: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let parent = target.parent().ok_or("下载目标没有父目录")?;
    let name = target
        .file_name()
        .ok_or("下载目标文件名为空")?
        .to_string_lossy();
    let staging = parent.join(format!(
        ".dbterm-download-{}-{}",
        name,
        uuid::Uuid::new_v4()
    ));
    let result = async {
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staging)
            .await
            .map_err(|e| format!("创建下载临时文件失败: {e}"))?;
        tokio::io::AsyncWriteExt::write_all(&mut file, bytes)
            .await
            .map_err(|e| format!("写入下载临时文件失败: {e}"))?;
        tokio::io::AsyncWriteExt::flush(&mut file)
            .await
            .map_err(|e| format!("刷新下载临时文件失败: {e}"))?;
        file.sync_all()
            .await
            .map_err(|e| format!("刷盘下载临时文件失败: {e}"))?;
        drop(file);

        match tokio::fs::symlink_metadata(target).await {
            Ok(meta) if !meta.file_type().is_file() => {
                return Err("本地目标不是普通文件，已拒绝覆盖".to_string());
            }
            Ok(meta) => {
                tokio::fs::set_permissions(&staging, meta.permissions())
                    .await
                    .map_err(|e| format!("保留原文件权限失败，原文件未修改: {e}"))?;
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("检查本地目标失败，原文件未修改: {e}"));
            }
            _ => {}
        }
        tokio::fs::rename(&staging, target)
            .await
            .map_err(|e| format!("发布下载失败，原文件未修改: {e}"))
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&staging).await;
    }
    result
}

fn local_file_entry(path: std::path::PathBuf, meta: std::fs::Metadata) -> FileEntry {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| chrono::DateTime::<chrono::Utc>::from_timestamp(d.as_secs() as i64, 0))
        .map(|dt| dt.with_timezone(&chrono::Local))
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default();
    FileEntry {
        name,
        path: path.to_string_lossy().into_owned(),
        is_dir: meta.is_dir(),
        size: if meta.is_file() { meta.len() } else { 0 },
        modified,
        permissions: if meta.is_dir() {
            "drwxr-xr-x"
        } else {
            "-rw-r--r--"
        }
        .to_string(),
    }
}

/// 列出本地目录（SSH 文件管理全功能窗口左侧使用）
#[tauri::command]
pub async fn list_local_files(path: String) -> Result<Vec<FileEntry>, String> {
    let p = std::path::PathBuf::from(if path.trim().is_empty() {
        "."
    } else {
        path.trim()
    });
    if !p.is_absolute() {
        return Err("本地路径必须是绝对路径".to_string());
    }
    let meta = tokio::fs::metadata(&p)
        .await
        .map_err(|e| format!("读取本地路径失败: {e}"))?;
    if !meta.is_dir() {
        return Err("本地路径不是文件夹".to_string());
    }
    let mut rd = tokio::fs::read_dir(&p)
        .await
        .map_err(|e| format!("读取本地目录失败: {e}"))?;
    let mut entries = Vec::new();
    while let Some(ent) = rd
        .next_entry()
        .await
        .map_err(|e| format!("读取本地目录失败: {e}"))?
    {
        let path = ent.path();
        let meta = match ent.metadata().await {
            Ok(m) => m,
            Err(_) => continue,
        };
        entries.push(local_file_entry(path, meta));
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

/// 本地文件管理起始目录
#[tauri::command]
pub fn get_local_start_path(app: tauri::AppHandle) -> Result<String, String> {
    app.path()
        .download_dir()
        .or_else(|_| app.path().home_dir())
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|e| format!("无法获取本地目录: {e}"))
}

fn require_absolute_local_path(path: &str) -> Result<std::path::PathBuf, String> {
    let p = std::path::PathBuf::from(path.trim());
    if !p.is_absolute() {
        return Err("本地路径必须是绝对路径".to_string());
    }
    Ok(p)
}

/// 删除本地文件或目录（全功能文件管理窗口左侧使用）
#[tauri::command]
pub async fn delete_local_file(path: String) -> Result<(), String> {
    let p = require_absolute_local_path(&path)?;
    let meta = tokio::fs::metadata(&p)
        .await
        .map_err(|e| format!("读取本地路径失败: {e}"))?;
    if meta.is_dir() {
        tokio::fs::remove_dir_all(&p)
            .await
            .map_err(|e| format!("删除本地文件夹失败: {e}"))?;
    } else {
        tokio::fs::remove_file(&p)
            .await
            .map_err(|e| format!("删除本地文件失败: {e}"))?;
    }
    Ok(())
}

/// 重命名/移动本地文件或目录
#[tauri::command]
pub async fn rename_local_file(from: String, to: String) -> Result<(), String> {
    let from_path = require_absolute_local_path(&from)?;
    let to_path = require_absolute_local_path(&to)?;
    tokio::fs::rename(&from_path, &to_path)
        .await
        .map_err(|e| format!("重命名本地文件失败: {e}"))?;
    Ok(())
}

/// 创建本地目录
#[tauri::command]
pub async fn create_local_dir(path: String) -> Result<(), String> {
    let p = require_absolute_local_path(&path)?;
    tokio::fs::create_dir_all(&p)
        .await
        .map_err(|e| format!("创建本地文件夹失败: {e}"))?;
    Ok(())
}

/// 建立 SSH 连接
/// session_id: 每个 Tab 的唯一 ID（用作状态 key，事件 payload 中的 id）
/// conn_id:    连接配置 ID（用于查找主机/用户名/密码等）
#[tauri::command]
pub async fn connect_ssh(
    session_id: String,
    conn_id: String,
    run_id: Option<String>,
    app: tauri::AppHandle,
    ssh_state: State<'_, SshState>,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    // 加载连接配置（按 conn_id 查找）
    let configs = storage
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .load()?;
    let config: ConnConfig = configs
        .into_iter()
        .find(|c| c.id == conn_id)
        .ok_or_else(|| format!("连接不存在: {conn_id}"))?;

    // 从密码文件读取密码
    let password = keychain::get_password(&conn_id)?;

    let (tx, rx) = mpsc::unbounded_channel::<SshCmd>();
    // The UI chooses the run ID before invoking this command so it can reject
    // stale events even if the old session emits before this IPC call returns.
    let run_id = match run_id {
        Some(value) if uuid::Uuid::parse_str(&value).is_ok() => value,
        Some(_) => return Err("无效的 SSH 会话标识".to_string()),
        None => uuid::Uuid::new_v4().to_string(),
    };

    // 取旧句柄（同 sessionId 的重连场景），插入新句柄
    let old_tx = {
        let mut map = safe_lock(&ssh_state);
        let old = map.get(&session_id).map(|h| h.tx.clone());
        map.insert(
            session_id.clone(),
            SshHandle {
                tx,
                run_id: run_id.clone(),
                conn_id: conn_id.clone(),
            },
        );
        old
    };
    if let Some(old) = old_tx {
        let _ = old.send(SshCmd::Disconnect);
    }

    // 在 tokio 后台运行 SSH 会话（以 session_id 为事件 ID）
    let app_clone = app.clone();
    let sid_clone = session_id.clone();
    let state_clone = ssh_state.inner().clone();
    let run_id_clone = run_id.clone();
    tokio::spawn(async move {
        crate::ssh::run_session(
            sid_clone.clone(),
            run_id_clone.clone(),
            config,
            password,
            rx,
            app_clone,
        )
        .await;
        let mut map = safe_lock(&state_clone);
        if map
            .get(&sid_clone)
            .map(|h| h.run_id == run_id_clone)
            .unwrap_or(false)
        {
            map.remove(&sid_clone);
        }
    });

    Ok(run_id)
}

/// 向 SSH 通道写入数据（键盘输入）
#[tauri::command]
pub fn write_to_ssh(
    id: String,
    data: Vec<u8>,
    ssh_state: State<'_, SshState>,
) -> Result<(), String> {
    let map = ssh_state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let handle = map
        .get(&id)
        .ok_or_else(|| format!("SSH 会话不存在: {id}"))?;
    handle
        .tx
        .send(SshCmd::Write(data))
        .map_err(|_| "会话已断开".to_string())
}

/// 调整 PTY 大小
#[tauri::command]
pub fn resize_pty(
    id: String,
    cols: u32,
    rows: u32,
    ssh_state: State<'_, SshState>,
) -> Result<(), String> {
    let map = ssh_state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let handle = map
        .get(&id)
        .ok_or_else(|| format!("SSH 会话不存在: {id}"))?;
    handle
        .tx
        .send(SshCmd::Resize { cols, rows })
        .map_err(|_| "会话已断开".to_string())
}

/// 同步全局代理设置（设置中心 → 后端；连接级未配置代理时生效）
#[tauri::command]
pub fn set_global_proxy(
    proxy_type: String,
    host: String,
    port: u16,
    username: String,
    password: String,
) -> Result<(), String> {
    crate::ssh::set_global_proxy(crate::ssh::GlobalProxy {
        proxy_type,
        host,
        port,
        username,
        password,
    });
    Ok(())
}

/// 应答 MFA 交互式认证提示（answers 为 null 表示用户取消）
#[tauri::command]
pub fn respond_ssh_mfa(request_id: String, answers: Option<Vec<String>>) -> Result<(), String> {
    crate::ssh::mfa_respond(&request_id, answers)
}

/// 主动断开 SSH 连接
#[tauri::command]
pub fn disconnect_ssh(id: String, run_id: Option<String>, ssh_state: State<'_, SshState>) -> Result<(), String> {
    let conn_id = {
        let map = ssh_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let handle = map.get(&id).filter(|h| run_id.as_ref().is_none_or(|run| run == &h.run_id));
        if let Some(h) = handle {
            h.tx.send(SshCmd::Disconnect).ok();
        }
        handle.map(|h| h.conn_id.clone())
    };
    // 用户主动断开：一并释放该连接缓存的 SFTP 会话。
    // 注意：SFTP 池以「连接 ID」为键，而 id 是 tab.id（会话 key），必须用句柄里的 conn_id 反查，否则永不命中 → 句柄泄漏。
    if let Some(cid) = conn_id {
        crate::ssh::sftp::invalidate(&cid);
    }
    Ok(())
}

/// 删除连接配置时，按配置 ID 断开其全部终端标签会话。
pub fn disconnect_connection_sessions(conn_id: &str, ssh_state: &SshState) {
    let mut matched = false;
    {
        let map = ssh_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for handle in map.values().filter(|handle| handle.conn_id == conn_id) {
            let _ = handle.tx.send(SshCmd::Disconnect);
            matched = true;
        }
    }
    // SFTP 缓存由配置 ID 索引，不依赖是否仍有在线 SSH 标签。
    if matched {
        crate::ssh::sftp::invalidate(conn_id);
    }
}

/// 查询某 sessionId 的 SSH 会话是否仍存活（标签撕离：新窗口判断能否直接接管）
#[tauri::command]
pub fn ssh_session_alive(id: String, ssh_state: State<'_, SshState>) -> bool {
    safe_lock(&ssh_state).contains_key(&id)
}

/// 取某 sessionId 当前 SSH 会话的 runId（接管后用于过滤旧事件；不存在返回 None）
#[tauri::command]
pub fn ssh_session_runid(id: String, ssh_state: State<'_, SshState>) -> Option<String> {
    safe_lock(&ssh_state).get(&id).map(|h| h.run_id.clone())
}

// ── 辅助：加载配置 + 密码 ─────────────────────────────

async fn load_conn(
    id: &str,
    storage: &State<'_, StorageState>,
) -> Result<(ConnConfig, Option<String>), String> {
    let configs = storage
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .load()?;
    let config = configs
        .into_iter()
        .find(|c| c.id == id)
        .ok_or_else(|| format!("连接不存在: {id}"))?;
    let password = crate::keychain::get_password(id)?;
    Ok((config, password))
}

/// 在 SSH 服务器上执行单条命令并返回输出
/// 安全限制：长度上限 4096 字节，拒绝管道/重定向/命令替换等危险 shell 元字符
#[tauri::command]
pub async fn exec_ssh_command(
    id: String,
    command: String,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    if command.len() > 4096 {
        return Err("命令长度超过上限（4096 字节）".to_string());
    }
    // 拒绝 shell 元字符：管道、重定向、命令替换、后台执行、换行符等
    const FORBIDDEN: &[char] = &['|', ';', '>', '<', '&', '`', '\0', '\n', '\r'];
    if command.chars().any(|c| FORBIDDEN.contains(&c)) {
        return Err("命令含危险字符（禁止管道/重定向/命令替换等 shell 元字符）".to_string());
    }
    if command.contains("$(") || command.contains("${") {
        return Err("命令含危险字符（禁止命令/变量替换）".to_string());
    }
    let (config, password) = load_conn(&id, &storage).await?;
    crate::ssh::exec_command(&config, password.as_deref(), &command).await
}

/// 获取服务器性能数据
#[tauri::command]
pub async fn get_server_perf(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<ServerPerf, String> {
    let (config, password) = load_conn(&id, &storage).await?;

    let script = r#"/bin/sh -c '
echo "===CPU1===";
cat /proc/stat | head -65;
sleep 0.3;
echo "===CPU2===";
cat /proc/stat | head -65;
echo "===MEM===";
cat /proc/meminfo | head -10;
echo "===NET===";
cat /proc/net/dev;
echo "===PS===";
ps -eo pid,comm,%cpu,%mem,rss --sort=-%cpu --no-headers 2>/dev/null | head -300;
echo "===HOST===";
hostname 2>/dev/null;
echo "===USER===";
whoami;
echo "===OS===";
cat /etc/os-release 2>/dev/null | grep -m1 PRETTY_NAME | tr -d "\"" | sed "s/PRETTY_NAME=//";
echo "===UPTIME===";
uptime | sed "s/.*up //" | sed "s/,  [0-9]* user.*//";
echo "===DISK===";
df -P --block-size=1 -x tmpfs -x squashfs -x devtmpfs -x overlay 2>/dev/null | grep -v "^Filesystem";
echo "===END==="
'"#;

    let ip = config.host.clone().unwrap_or_default();
    let raw = crate::ssh::exec_command(&config, password.as_deref(), script).await?;
    parse_perf_output(&raw, &ip)
}

/// 杀死远程进程
#[tauri::command]
pub async fn kill_process(
    id: String,
    pid: u32,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    // 拒绝特殊 PID：0 发信号给整个进程组，1 为 init
    if pid == 0 || pid == 1 {
        return Err(format!("不允许对 PID={pid} 发送 kill 信号"));
    }
    let (config, password) = load_conn(&id, &storage).await?;
    crate::ssh::exec_command(&config, password.as_deref(), &format!("kill -9 {pid}")).await?;
    Ok(())
}

fn parse_perf_output(raw: &str, ip: &str) -> Result<ServerPerf, String> {
    let mut sections: std::collections::HashMap<&str, Vec<&str>> = std::collections::HashMap::new();
    let mut cur_key: Option<&str> = None;
    let mut cur_lines: Vec<&str> = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("===") && trimmed.ends_with("===") {
            if let Some(key) = cur_key {
                sections.insert(key, cur_lines.clone());
            }
            cur_key = Some(trimmed);
            cur_lines = Vec::new();
        } else {
            cur_lines.push(line);
        }
    }
    if let Some(key) = cur_key {
        sections.insert(key, cur_lines);
    }

    let cpu1_lines = sections.get("===CPU1===").cloned().unwrap_or_default();
    let cpu2_lines = sections.get("===CPU2===").cloned().unwrap_or_default();
    let mem_lines  = sections.get("===MEM===").cloned().unwrap_or_default();
    let net_lines  = sections.get("===NET===").cloned().unwrap_or_default();
    let ps_lines   = sections.get("===PS===").cloned().unwrap_or_default();
    let disk_lines = sections.get("===DISK===").cloned().unwrap_or_default();

    let hostname = sections
        .get("===HOST===")
        .and_then(|v| v.first())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let username = sections
        .get("===USER===")
        .and_then(|v| v.first())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let os = sections
        .get("===OS===")
        .and_then(|v| v.first())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "Linux".into());

    let uptime = sections
        .get("===UPTIME===")
        .and_then(|v| v.first())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let (cpu_total, cpu_cores) = calc_cpu_usage(&cpu1_lines, &cpu2_lines);
    let cpu_count = cpu_cores.len() as u32;
    let (mem_total, mem_used, swap_total, swap_used) = parse_meminfo(&mem_lines);
    let (net_rx, net_tx) = parse_net_dev(&net_lines);
    let disks = parse_disks(&disk_lines);
    // 合计所有真实分区，反映服务器实际总存储
    let disk_total: u64 = disks.iter().map(|d| d.total).sum();
    let disk_used:  u64 = disks.iter().map(|d| d.used).sum();
    let processes = parse_processes(&ps_lines);

    Ok(ServerPerf {
        hostname, username, os, uptime,
        ip: ip.to_string(),
        cpu_total, cpu_cores, cpu_count,
        mem_total, mem_used, swap_total, swap_used,
        disk_total, disk_used, disks,
        net_rx, net_tx,
        processes,
    })
}

#[derive(Default)]
struct CpuTimes { user: u64, nice: u64, sys: u64, idle: u64, iowait: u64, irq: u64, softirq: u64, steal: u64 }

impl CpuTimes {
    fn total(&self) -> u64 { self.user + self.nice + self.sys + self.idle + self.iowait + self.irq + self.softirq + self.steal }
    fn idle_total(&self) -> u64 { self.idle + self.iowait }
}

fn parse_cpu_line(line: &str) -> Option<CpuTimes> {
    let nums: Vec<u64> = line.split_whitespace().skip(1).take(8)
        .filter_map(|s| s.parse().ok()).collect();
    if nums.len() < 4 { return None; }
    Some(CpuTimes {
        user: nums[0], nice: nums[1], sys: nums[2], idle: nums[3],
        iowait: nums.get(4).copied().unwrap_or(0),
        irq:    nums.get(5).copied().unwrap_or(0),
        softirq:nums.get(6).copied().unwrap_or(0),
        steal:  nums.get(7).copied().unwrap_or(0),
    })
}

fn cpu_pct(b: &CpuTimes, a: &CpuTimes) -> f32 {
    let total = a.total().saturating_sub(b.total());
    let idle  = a.idle_total().saturating_sub(b.idle_total());
    if total == 0 {
        return 0.0;
    }
    ((1.0 - idle as f32 / total as f32) * 100.0).clamp(0.0, 100.0)
}

fn calc_cpu_usage(before: &[&str], after: &[&str]) -> (f32, Vec<f32>) {
    let b_map: std::collections::HashMap<String, CpuTimes> = before
        .iter()
        .filter(|l| l.starts_with("cpu"))
        .filter_map(|l| {
            let key = l.split_whitespace().next()?.to_string();
            Some((key, parse_cpu_line(l)?))
        })
        .collect();

    let mut total = 0.0f32;
    let mut cores = Vec::new();
    let mut core_idx = 0u32;

    for line in after.iter().filter(|l| l.starts_with("cpu")) {
        let key = match line.split_whitespace().next() {
            Some(k) => k,
            None => continue,
        };
        let a = match parse_cpu_line(line) {
            Some(t) => t,
            None => continue,
        };
        if let Some(b) = b_map.get(key) {
            let pct = cpu_pct(b, &a);
            if key == "cpu" {
                total = pct;
            } else if key.starts_with("cpu") && key[3..].parse::<u32>().is_ok() {
                while cores.len() < core_idx as usize {
                    cores.push(0.0);
                }
                cores.push(pct);
                core_idx += 1;
            }
        }
    }
    (total, cores)
}

fn parse_meminfo(lines: &[&str]) -> (u64, u64, u64, u64) {
    let mut vals: std::collections::HashMap<&str, u64> = std::collections::HashMap::new();
    for line in lines {
        if let Some((key, rest)) = line.split_once(':') {
            let kb: u64 = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            vals.insert(key.trim(), kb * 1024);
        }
    }
    let mem_total  = *vals.get("MemTotal").unwrap_or(&0);
    let mem_avail = *vals
        .get("MemAvailable")
        .or_else(|| vals.get("MemFree"))
        .unwrap_or(&0);
    let mem_used   = mem_total.saturating_sub(mem_avail);
    let swap_total = *vals.get("SwapTotal").unwrap_or(&0);
    let swap_free  = *vals.get("SwapFree").unwrap_or(&0);
    let swap_used  = swap_total.saturating_sub(swap_free);
    (mem_total, mem_used, swap_total, swap_used)
}

fn parse_net_dev(lines: &[&str]) -> (u64, u64) {
    let mut rx_total = 0u64;
    let mut tx_total = 0u64;
    for line in lines {
        let t = line.trim();
        if !t.contains(':') || t.starts_with("Inter") || t.starts_with("face") {
            continue;
        }
        let after_colon = match t.split_once(':') {
            Some((iface, rest)) => {
                if iface.trim() == "lo" {
                    continue;
                }
            rest
            }
            None => continue,
        };
        let nums: Vec<u64> = after_colon
            .split_whitespace()
            .filter_map(|s| s.parse().ok())
            .collect();
        if nums.len() >= 9 {
            rx_total += nums[0];
            tx_total += nums[8];
        }
    }
    (rx_total, tx_total)
}

fn parse_processes(lines: &[&str]) -> Vec<ProcessInfo> {
    lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 5 {
                return None;
            }
            Some(ProcessInfo {
                pid:     parts[0].parse().ok()?,
                name:    parts[1].to_string(),
                cpu_pct: parts[2].parse().unwrap_or(0.0),
                mem_mb:  parts[4].parse::<f32>().unwrap_or(0.0) / 1024.0,
                status:  String::new(),
            })
        })
        .collect()
}

fn parse_disks(lines: &[&str]) -> Vec<DiskEntry> {
    // df -P --block-size=1 POSIX 格式: Filesystem 1B-blocks Used Available Capacity% Mountpoint
    lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 6 {
                return None;
            }
            let total: u64 = parts[1].parse().ok()?;
            let used:  u64 = parts[2].parse().ok()?;
            Some(DiskEntry {
                mount: parts[5].to_string(),
                total,
                used,
            })
        })
        .collect()
}

/// 连接是否启用 SFTP 协议（默认启用；关闭后回退 exec 命令模式）
fn sftp_enabled(config: &ConnConfig) -> bool {
    crate::ssh::SshExtra::from_config(config).enable_sftp
}

/// 列出远程目录
#[tauri::command]
pub async fn list_files(
    id: String,
    path: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<FileEntry>, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if sftp_enabled(&config) {
        return crate::ssh::sftp::list_dir(&config, password.as_deref(), &path).await;
    }
    crate::ssh::validate_remote_path(&path)?;
    // ls -la with a parseable format
    let cmd = format!(
        r#"ls -la --time-style='+%Y-%m-%d %H:%M' "{}" 2>&1 | tail -n +2"#,
        path.replace('"', "\\\"")
    );
    let raw = crate::ssh::exec_command(&config, password.as_deref(), &cmd).await?;
    Ok(parse_ls_output(&raw, &path))
}

/// 文件管理器起始路径：SFTP 默认路径或远程 $HOME；附带非致命警告
#[tauri::command]
pub async fn get_file_start_path(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<crate::ssh::sftp::StartPath, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if sftp_enabled(&config) {
        return crate::ssh::sftp::resolve_start_path(&config, password.as_deref()).await;
    }
    let home = crate::ssh::exec_command(&config, password.as_deref(), "echo \"$HOME\"").await?;
    let home = home.trim();
    Ok(crate::ssh::sftp::StartPath {
        path: if home.is_empty() {
            "/".to_string()
        } else {
            home.to_string()
        },
        warning: None,
    })
}

/// 取消正在进行的 SFTP 传输
#[tauri::command]
pub fn cancel_sftp_transfer(transfer_id: String) -> Result<(), String> {
    crate::ssh::sftp::cancel_transfer(&transfer_id);
    Ok(())
}

fn parse_ls_output(raw: &str, base_path: &str) -> Vec<FileEntry> {
    let mut entries = Vec::new();
    for line in raw.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        // --time-style='+%Y-%m-%d %H:%M' 产生 2 个日期字段，名称在 index 7
        // 普通 ls -l 产生 3 个日期字段(月 日 时间)，名称在 index 8
        // 统一：至少 8 个字段，并根据第 5 字段格式判断偏移
        if parts.len() < 8 {
            continue;
        }
        let perms = parts[0];
        let is_dir = perms.starts_with('d');
        let is_link = perms.starts_with('l');
        let size: u64 = parts[4].parse().unwrap_or(0);
        // 如果 parts[5] 包含 '-' 则是 YYYY-MM-DD 格式（--time-style），name 在 index 7
        // 否则是 "Mon Day HH:MM" 格式，name 在 index 8
        let (date, name_start) = if parts[5].contains('-') {
            (format!("{} {}", parts[5], parts[6]), 7)
        } else {
            (
                format!("{} {} {}", parts[5], parts[6], parts.get(7).unwrap_or(&"")),
                8,
            )
        };
        if parts.len() <= name_start {
            continue;
        }
        let name_part = parts[name_start..].join(" ");
        // Remove link target (name -> target)
        let name = if is_link {
            name_part
                .split(" -> ")
                .next()
                .unwrap_or(&name_part)
                .to_string()
        } else {
            name_part.clone()
        };
        if name == "." || name == ".." {
            continue;
        }
        let path = format!("{}/{}", base_path.trim_end_matches('/'), name);
        entries.push(FileEntry {
            name,
            path,
            is_dir: is_dir || is_link,
            size: if is_dir { 0 } else { size },
            modified: date,
            permissions: perms.to_string(),
        });
    }
    // Dirs first
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));
    entries
}

/// 删除远程文件或目录
#[tauri::command]
pub async fn delete_file(
    id: String,
    path: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if sftp_enabled(&config) {
        return crate::ssh::sftp::remove(&config, password.as_deref(), &path).await;
    }
    crate::ssh::validate_remote_path(&path)?;
    let cmd = format!(r#"rm -rf "{}""#, path.replace('"', "\\\""));
    crate::ssh::exec_command(&config, password.as_deref(), &cmd).await?;
    Ok(())
}

/// 重命名/移动远程文件
#[tauri::command]
pub async fn rename_file(
    id: String,
    from: String,
    to: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if sftp_enabled(&config) {
        return crate::ssh::sftp::rename(&config, password.as_deref(), &from, &to).await;
    }
    crate::ssh::validate_remote_path(&from)?;
    crate::ssh::validate_remote_path(&to)?;
    let cmd = format!(
        r#"mv "{}" "{}""#,
        from.replace('"', "\\\""),
        to.replace('"', "\\\"")
    );
    crate::ssh::exec_command(&config, password.as_deref(), &cmd).await?;
    Ok(())
}

/// 创建远程目录
#[tauri::command]
pub async fn create_dir(
    id: String,
    path: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if sftp_enabled(&config) {
        return crate::ssh::sftp::mkdir(&config, password.as_deref(), &path).await;
    }
    crate::ssh::validate_remote_path(&path)?;
    let cmd = format!(r#"mkdir -p "{}""#, path.replace('"', "\\\""));
    crate::ssh::exec_command(&config, password.as_deref(), &cmd).await?;
    Ok(())
}

/// 下载远程文件，保存到本地 Downloads 目录，返回本地路径
#[tauri::command]
pub async fn download_file(
    id: String,
    remote_path: String,
    transfer_id: Option<String>,
    app: tauri::AppHandle,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if sftp_enabled(&config) {
        let download_dir = app
            .path()
            .download_dir()
            .map_err(|e| format!("无法获取下载目录: {e}"))?;
        let tid = transfer_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        return crate::ssh::sftp::download(
            &config,
            password.as_deref(),
            &remote_path,
            &download_dir,
            &tid,
            &app,
        )
        .await;
    }
    crate::ssh::validate_remote_path(&remote_path)?;
    let cmd = format!(r#"base64 "{}" 2>&1"#, remote_path.replace('"', "\\\""));
    let b64 = crate::ssh::exec_command(&config, password.as_deref(), &cmd).await?;

    use base64::{Engine, engine::general_purpose::STANDARD};
    let max_encoded = REMOTE_DOWNLOAD_MAX_BYTES.saturating_add(2) / 3 * 4;
    if b64.len() as u64 > max_encoded {
        return Err(format!(
            "远程文件超过回退下载上限 {} MiB",
            REMOTE_DOWNLOAD_MAX_BYTES / 1024 / 1024
        ));
    }
    let bytes = STANDARD
        .decode(
            b64.chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>(),
        )
        .map_err(|e| format!("base64 解码失败: {e}"))?;

    let filename = remote_path
        .split('/')
        .last()
        .unwrap_or("download")
        .to_string();
    let download_dir = app
        .path()
        .download_dir()
        .map_err(|e| format!("无法获取下载目录: {e}"))?;
    let local_path = download_dir.join(&filename);

    publish_download_bytes(&local_path, &bytes).await?;

    Ok(local_path.to_string_lossy().into_owned())
}

/// 下载远程文件到指定本地目录，返回本地路径
#[tauri::command]
pub async fn download_file_to(
    id: String,
    remote_path: String,
    local_dir: String,
    transfer_id: String,
    app: tauri::AppHandle,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if !sftp_enabled(&config) {
        return Err("该连接未启用 SFTP，无法下载到指定目录".to_string());
    }
    let local = std::path::PathBuf::from(&local_dir);
    if !local.is_absolute() {
        return Err("本地目录必须是绝对路径".to_string());
    }
    let meta = tokio::fs::metadata(&local)
        .await
        .map_err(|e| format!("读取本地目录失败: {e}"))?;
    if !meta.is_dir() {
        return Err("目标本地路径不是文件夹".to_string());
    }
    crate::ssh::sftp::download(
        &config,
        password.as_deref(),
        &remote_path,
        &local,
        &transfer_id,
        &app,
    )
    .await
}

/// 修改远程文件权限
#[tauri::command]
pub async fn chmod_file(
    id: String,
    path: String,
    mode: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    // mode 仅允许 3-4 位八进制
    let valid = (3..=4).contains(&mode.len()) && mode.chars().all(|c| ('0'..='7').contains(&c));
    if !valid {
        return Err("权限必须是 3-4 位八进制数字，如 644 或 0755".to_string());
    }
    let (config, password) = load_conn(&id, &storage).await?;
    if sftp_enabled(&config) {
        let bits = u32::from_str_radix(&mode, 8).map_err(|_| "权限格式错误".to_string())?;
        return crate::ssh::sftp::chmod(&config, password.as_deref(), &path, bits).await;
    }
    crate::ssh::validate_remote_path(&path)?;
    let cmd = format!(r#"chmod {mode} "{path}""#);
    crate::ssh::exec_command(&config, password.as_deref(), &cmd).await?;
    Ok(())
}

/// 清除指定主机的 known_hosts 记录（用于 TOFU 密钥变更后重新信任）
#[tauri::command]
pub async fn clear_host_key(host: String, port: u16) -> Result<(), String> {
    crate::ssh::clear_host_key(&host, port)
}

/// 上传本地文件到远程服务器（exec channel + base64 传输，SFTP 关闭时的回退路径）
#[tauri::command]
pub async fn upload_file(
    id: String,
    remote_path: String,
    content_base64: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    crate::ssh::validate_remote_path(&remote_path)?;
    use base64::{Engine, engine::general_purpose::STANDARD};
    let cleaned: String = content_base64
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let bytes = STANDARD
        .decode(&cleaned)
        .map_err(|e| format!("base64解码失败: {e}"))?;

    let (config, password) = load_conn(&id, &storage).await?;
    crate::ssh::upload_bytes(&config, password.as_deref(), &remote_path, &bytes).await
}

/// 按本地路径流式上传（SFTP 优先；回退模式分块读取、校验后原子替换）
#[tauri::command]
pub async fn upload_file_path(
    id: String,
    remote_path: String,
    local_path: String,
    transfer_id: Option<String>,
    app: tauri::AppHandle,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    let (config, password) = load_conn(&id, &storage).await?;
    let local = std::path::PathBuf::from(&local_path);
    if sftp_enabled(&config) {
        let tid = transfer_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        return crate::ssh::sftp::upload(
            &config,
            password.as_deref(),
            &local,
            &remote_path,
            &tid,
            &app,
        )
        .await;
    }
    crate::ssh::validate_remote_path(&remote_path)?;
    if !local.is_absolute() {
        return Err("本地路径必须是绝对路径".to_string());
    }
    crate::ssh::upload_path(&config, password.as_deref(), &remote_path, &local).await
}

/// 递归下载远程目录到本地下载目录，返回本地路径
#[tauri::command]
pub async fn download_dir(
    id: String,
    remote_path: String,
    transfer_id: String,
    app: tauri::AppHandle,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if !sftp_enabled(&config) {
        return Err("该连接未启用 SFTP，无法下载目录".to_string());
    }
    let download_dir = app
        .path()
        .download_dir()
        .map_err(|e| format!("无法获取下载目录: {e}"))?;
    crate::ssh::sftp::download_dir(
        &config,
        password.as_deref(),
        &remote_path,
        &download_dir,
        &transfer_id,
        &app,
    )
    .await
}

/// 递归下载远程目录到指定本地目录，返回本地路径
#[tauri::command]
pub async fn download_dir_to(
    id: String,
    remote_path: String,
    local_dir: String,
    transfer_id: String,
    app: tauri::AppHandle,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if !sftp_enabled(&config) {
        return Err("该连接未启用 SFTP，无法下载目录".to_string());
    }
    let local = std::path::PathBuf::from(&local_dir);
    if !local.is_absolute() {
        return Err("本地目录必须是绝对路径".to_string());
    }
    let meta = tokio::fs::metadata(&local)
        .await
        .map_err(|e| format!("读取本地目录失败: {e}"))?;
    if !meta.is_dir() {
        return Err("目标本地路径不是文件夹".to_string());
    }
    crate::ssh::sftp::download_dir(
        &config,
        password.as_deref(),
        &remote_path,
        &local,
        &transfer_id,
        &app,
    )
    .await
}

/// 递归上传本地目录到远程路径下
#[tauri::command]
pub async fn upload_dir(
    id: String,
    remote_base: String,
    local_path: String,
    transfer_id: String,
    app: tauri::AppHandle,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if !sftp_enabled(&config) {
        return Err("该连接未启用 SFTP，无法上传目录".to_string());
    }
    let local = std::path::PathBuf::from(&local_path);
    crate::ssh::sftp::upload_dir(
        &config,
        password.as_deref(),
        &local,
        &remote_base,
        &transfer_id,
        &app,
    )
    .await
}

// ── 远程文件在线编辑 ──────────────────────────────────────

const REMOTE_EDIT_MAX_BYTES: u64 = 1024 * 1024; // 1 MB 上限（文本文件够用）

/// 读取远程文件内容（SFTP 优先；回退 base64 exec）
#[tauri::command]
pub async fn read_remote_file(
    id: String,
    path: String,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    crate::ssh::validate_remote_path(&path)?;
    let (config, password) = load_conn(&id, &storage).await?;
    if sftp_enabled(&config) {
        return crate::ssh::sftp::read_text_file(
            &config,
            password.as_deref(),
            &path,
            REMOTE_EDIT_MAX_BYTES,
        )
        .await;
    }
    // 回退：exec base64 解码
    let cmd = format!(
        r#"wc -c < "{}" 2>/dev/null && base64 "{}" 2>&1"#,
        path.replace('"', "\\\""),
        path.replace('"', "\\\"")
    );
    let raw = crate::ssh::exec_command(&config, password.as_deref(), &cmd).await?;
    let mut lines = raw.lines();
    // 第一行是文件大小
    let size: u64 = lines.next().unwrap_or("0").trim().parse().unwrap_or(0);
    if size > REMOTE_EDIT_MAX_BYTES {
        return Err(format!("文件过大（{} 字节），在线编辑限制 1 MB", size));
    }
    let b64: String = lines.collect::<Vec<_>>().join("");
    use base64::{Engine, engine::general_purpose::STANDARD};
    let bytes = STANDARD
        .decode(
            b64.chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>(),
        )
        .map_err(|e| format!("base64 解码失败: {e}"))?;
    String::from_utf8(bytes).map_err(|_| "文件包含非 UTF-8 内容，无法在线编辑".to_string())
}

/// 保存远程文件（SFTP write；回退 base64 echo）
#[tauri::command]
pub async fn write_remote_file(
    id: String,
    path: String,
    content: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    crate::ssh::validate_remote_path(&path)?;
    let (config, password) = load_conn(&id, &storage).await?;
    let bytes = content.into_bytes();
    if sftp_enabled(&config) {
        return crate::ssh::sftp::write_file(&config, password.as_deref(), &path, bytes).await;
    }
    // Reuse verified staging and replacement; never redirect into the original.
    crate::ssh::upload_bytes(&config, password.as_deref(), &path, &bytes).await
}

// ── SSH Config 文件导入 ───────────────────────────────────

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConfigHost {
    pub alias: String,
    pub hostname: String,
    pub user: String,
    pub port: u16,
    pub identity_file: String,
    pub proxy_jump: String,
}

/// 解析 ~/.ssh/config 返回所有 Host 块（*通配符跳过）
#[tauri::command]
pub fn parse_ssh_config() -> Result<Vec<SshConfigHost>, String> {
    let path = crate::tester::expand_home("~/.ssh/config");
    if !path.exists() {
        return Ok(vec![]);
    }
    let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;

    let mut hosts: Vec<SshConfigHost> = Vec::new();
    let mut cur: Option<SshConfigHost> = None;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((key, val)) = trimmed.split_once(|c: char| c.is_whitespace()) {
            let key = key.trim().to_lowercase();
            let val = val.trim().to_string();
            match key.as_str() {
                "host" => {
                    if let Some(h) = cur.take() {
                        if !h.alias.contains('*') && !h.hostname.is_empty() {
                            hosts.push(h);
                        }
                    }
                    cur = Some(SshConfigHost {
                        alias: val,
                        hostname: String::new(),
                        user: String::new(),
                        port: 22,
                        identity_file: String::new(),
                        proxy_jump: String::new(),
                    });
                }
                "hostname" => {
                    if let Some(h) = &mut cur {
                        h.hostname = val;
                    }
                }
                "user" => {
                    if let Some(h) = &mut cur {
                        h.user = val;
                    }
                }
                "port" => {
                    if let Some(h) = &mut cur {
                        h.port = val.parse().unwrap_or(22);
                    }
                }
                "identityfile" => {
                    if let Some(h) = &mut cur {
                        h.identity_file = val;
                    }
                }
                "proxyjump" => {
                    if let Some(h) = &mut cur {
                        h.proxy_jump = val;
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(h) = cur {
        if !h.alias.contains('*') && !h.hostname.is_empty() {
            hosts.push(h);
        }
    }
    Ok(hosts)
}

// ── 连接配置加密导出/备份（Argon2id + AES-256-GCM） ──

#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct EncryptedConnectionBackup {
    version: u8,
    connections: Vec<serde_json::Value>,
    groups: Vec<serde_json::Value>,
    connection_groups: serde_json::Map<String, serde_json::Value>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EncryptedConnectionImportResult {
    count: usize,
    groups: Vec<serde_json::Value>,
    connection_groups: serde_json::Map<String, serde_json::Value>,
}

fn parse_encrypted_backup(plain: &[u8]) -> Result<EncryptedConnectionBackup, String> {
    let value: serde_json::Value = serde_json::from_slice(plain)
        .map_err(|_| "口令错误或数据已损坏".to_string())?;
    if value.is_array() {
        let connections = serde_json::from_value(value)
            .map_err(|_| "连接格式错误".to_string())?;
        return Ok(EncryptedConnectionBackup { connections, ..Default::default() });
    }
    serde_json::from_value(value).map_err(|e| format!("连接备份格式错误: {e}"))
}

/// 导出所有连接配置（含 keychain 密码）为加密 JSON，password 为加密口令
#[tauri::command]
pub fn export_connections_encrypted(
    password: String,
    groups: Option<Vec<serde_json::Value>>,
    connection_groups: Option<serde_json::Map<String, serde_json::Value>>,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use aes_gcm::{aead::{Aead, KeyInit}, Aes256Gcm, Nonce};
    use argon2::{Algorithm, Argon2, Params, Version};

    let conns = storage.lock().unwrap_or_else(std::sync::PoisonError::into_inner).load()?;
    // 收集密码
    let mut export_rows: Vec<serde_json::Value> = Vec::new();
    for c in &conns {
        let pwd = crate::keychain::get_password(&c.id).unwrap_or(None);
        let mut row = serde_json::to_value(c).map_err(|e| e.to_string())?;
        if let Some(p) = pwd {
            row["_password"] = serde_json::Value::String(p);
        }
        export_rows.push(row);
    }
    let backup = EncryptedConnectionBackup {
        version: 2,
        connections: export_rows,
        groups: groups.unwrap_or_default(),
        connection_groups: connection_groups.unwrap_or_default(),
    };
    let plain = serde_json::to_vec(&backup).map_err(|e| e.to_string())?;

    let salt = uuid::Uuid::new_v4().into_bytes();
    let nonce = uuid::Uuid::new_v4().as_bytes()[..12].to_vec();
    let params = Params::new(19_456, 2, 1, Some(32)).map_err(|e| e.to_string())?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; 32];
    argon.hash_password_into(password.as_bytes(), &salt, &mut key).map_err(|e| e.to_string())?;
    let nonce_ref = Nonce::try_from(nonce.as_slice()).map_err(|_| "加密随机数长度错误".to_string())?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?
        .encrypt(&nonce_ref, plain.as_ref())
        .map_err(|_| "加密连接备份失败".to_string())?;
    // 版本化格式：魔数(4) + salt(16) + nonce(12) + AES-GCM ciphertext/tag
    let mut out = b"DBT2".to_vec();
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    out.extend(cipher);
    Ok(STANDARD.encode(&out))
}

/// 从加密 JSON 导入连接配置
#[tauri::command]
pub fn import_connections_encrypted(
    data: String,
    password: String,
    storage: State<'_, StorageState>,
) -> Result<EncryptedConnectionImportResult, String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use aes_gcm::{aead::{Aead, KeyInit}, Aes256Gcm, Nonce};
    use argon2::{Algorithm, Argon2, Params, Version};

    let raw = STANDARD.decode(data.trim()).map_err(|e| format!("解码失败: {e}"))?;
    let plain = if raw.starts_with(b"DBT2") {
        if raw.len() < 4 + 16 + 12 + 16 { return Err("数据格式错误".to_string()); }
        let salt = &raw[4..20];
        let nonce = &raw[20..32];
        let params = Params::new(19_456, 2, 1, Some(32)).map_err(|e| e.to_string())?;
        let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let mut key = [0u8; 32];
        argon.hash_password_into(password.as_bytes(), salt, &mut key).map_err(|e| e.to_string())?;
        let nonce_ref = Nonce::try_from(nonce).map_err(|_| "数据格式错误".to_string())?;
        Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?
            .decrypt(&nonce_ref, &raw[32..])
            .map_err(|_| "口令错误或数据已损坏".to_string())?
    } else {
        // 兼容旧版无认证 XOR 备份，仅用于迁移；新导出永不再生成该格式。
        use sha2::{Digest, Sha256};
        if raw.len() < 17 { return Err("数据格式错误".to_string()); }
        let salt = &raw[..16];
        let cipher = &raw[16..];
        let mut h = Sha256::new(); h.update(password.as_bytes()); h.update(salt);
        let mut buf = h.finalize().to_vec();
        let mut plain = Vec::with_capacity(cipher.len());
        for b in cipher {
            if plain.len() % 32 == 0 && !plain.is_empty() {
                let mut h = Sha256::new(); h.update(&buf); h.update(&(plain.len() as u32).to_le_bytes()); buf = h.finalize().to_vec();
            }
            plain.push(b ^ buf[plain.len() % 32]);
        }
        plain
    };

    let backup = parse_encrypted_backup(&plain)?;

    // 第一遍：全部解析完毕才写入，防止 JSON 格式错误导致部分导入留下脏数据
    let mut parsed: Vec<(crate::models::ConnConfig, Option<String>)> = Vec::new();
    for row in backup.connections {
        let pwd = row.get("_password").and_then(|v| v.as_str()).map(|s| s.to_string());
        let mut config_val = row.clone();
        config_val.as_object_mut().map(|m| m.remove("_password"));
        let config: crate::models::ConnConfig = serde_json::from_value(config_val)
            .map_err(|e| format!("连接格式错误: {e}"))?;
        parsed.push((config, pwd));
    }
    let configs: Vec<_> = parsed.iter().map(|(config, _)| config.clone()).collect();
    let password_updates: Vec<_> = parsed
        .into_iter()
        .filter_map(|(config, pwd)| pwd.map(|p| (config.id, p)))
        .collect();
    let count = configs.len();
    let storage_guard = storage.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let data_dir = storage_guard.data_dir();
    crate::connection_import::apply(&data_dir, &storage_guard, configs, password_updates)?;
    Ok(EncryptedConnectionImportResult {
        count,
        groups: backup.groups,
        connection_groups: backup.connection_groups,
    })
}

#[cfg(test)]
mod encrypted_backup_tests {
    use super::parse_encrypted_backup;

    #[test]
    fn encrypted_backup_preserves_groups_and_connection_mapping() {
        let plain = br#"{"version":2,"connections":[{"id":"conn-a"}],"groups":[{"id":"group-a","name":"\u751f\u4ea7"}],"connectionGroups":{"conn-a":"group-a"}}"#;
        let backup = parse_encrypted_backup(plain).unwrap();
        assert_eq!(backup.version, 2);
        assert_eq!(backup.connections.len(), 1);
        assert_eq!(backup.groups[0]["name"], "生产");
        assert_eq!(backup.connection_groups["conn-a"], "group-a");
    }

    #[test]
    fn encrypted_backup_still_imports_legacy_connection_array() {
        let plain = br#"[{"id":"conn-a"}]"#;
        let backup = parse_encrypted_backup(plain).unwrap();
        assert_eq!(backup.connections.len(), 1);
        assert!(backup.groups.is_empty());
        assert!(backup.connection_groups.is_empty());
    }
}

#[tauri::command]
pub async fn create_ssh_archive(
    id: String,
    directory: String,
    names: Vec<String>,
    local_dir: Option<String>,
    transfer_id: String,
    app: tauri::AppHandle,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if !sftp_enabled(&config) {
        return Err("请先启用 SFTP".into());
    }
    let local = local_dir.map(std::path::PathBuf::from);
    if local.as_ref().is_some_and(|dir| !dir.is_absolute() || !dir.is_dir()) {
        return Err("请选择有效的本地目录".into());
    }
    crate::ssh::sftp::archive::create(
        &config, password.as_deref(), &directory, &names, local.as_deref(), &transfer_id, &app,
    ).await
}

#[tauri::command]
pub async fn preview_local_text(path: String) -> Result<String, String> {
    use tokio::io::AsyncReadExt;
    let path = std::path::PathBuf::from(path);
    if !path.is_absolute() {
        return Err("本地路径必须是绝对路径".into());
    }
    let meta = tokio::fs::symlink_metadata(&path).await.map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("仅支持预览普通文件".into());
    }
    if meta.len() > REMOTE_EDIT_MAX_BYTES {
        return Err("预览仅支持 1 MB 以内的文本文件".into());
    }
    let file = tokio::fs::File::open(path).await.map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(REMOTE_EDIT_MAX_BYTES + 1).read_to_end(&mut bytes).await.map_err(|e| e.to_string())?;
    if bytes.len() as u64 > REMOTE_EDIT_MAX_BYTES {
        return Err("预览仅支持 1 MB 以内的文本文件".into());
    }
    String::from_utf8(bytes).map_err(|_| "仅支持预览 UTF-8 文本".into())
}

#[tauri::command]
pub async fn compare_ssh_directories(
    id: String,
    local_dir: String,
    remote_dir: String,
    rules: Vec<String>,
    transfer_id: String,
    storage: State<'_, StorageState>,
) -> Result<crate::ssh::sftp::deploy::Report, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if !sftp_enabled(&config) {
        return Err("目录比较需要启用 SFTP".into());
    }
    crate::ssh::sftp::compare_deployment(
        &config, password.as_deref(), std::path::Path::new(&local_dir), &remote_dir, &rules, &transfer_id,
    ).await
}

#[tauri::command]
pub async fn upload_ssh_change(
    id: String,
    local_dir: String,
    remote_dir: String,
    change: crate::ssh::sftp::deploy::Change,
    transfer_id: String,
    app: tauri::AppHandle,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    let (config, password) = load_conn(&id, &storage).await?;
    if !sftp_enabled(&config) {
        return Err("增量上传需要启用 SFTP".into());
    }
    crate::ssh::sftp::upload_deployment(
        &config, password.as_deref(), std::path::Path::new(&local_dir), &remote_dir,
        &change, &transfer_id, &app,
    ).await
}
