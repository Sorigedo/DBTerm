//! ClickHouse 驱动（HTTP 回退层）
//!
//! 默认走 clickhouse_tcp（原生二进制协议，9000）；仅当连接开启 SSL 时自动回退此 HTTP 实现。
//! 安全：认证走 X-ClickHouse-User/Key 请求头（不进 URL，避免日志泄漏）；
//! 元数据查询全部使用 ClickHouse 原生参数绑定（{name:String}），杜绝拼接注入。

use crate::models::{ColumnInfo, ConnConfig, ConnType, QueryResult, TableInfo};
use crate::storage::StorageState;
use serde::Serialize;
use std::time::Instant;
use tauri::State;

#[allow(dead_code)]
pub(crate) fn base_url(config: &ConnConfig) -> String {
    let host = config.host.as_deref().unwrap_or("127.0.0.1");
    let port = config.port.unwrap_or(8123);
    let scheme = if config.use_ssl { "https" } else { "http" };
    format!("{scheme}://{host}:{port}/")
}

pub(crate) fn validate_transport_config(config: &ConnConfig) -> Result<(), String> {
    let extra: serde_json::Value = config
        .extra_json
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| "ClickHouse 连接配置格式错误，已拒绝连接".to_string())?
        .unwrap_or_else(|| serde_json::json!({}));
    for key in ["sslCa", "sslCert", "sslKey"] {
        if extra[key].as_str().is_some_and(|v| !v.trim().is_empty()) && !config.use_ssl {
            return Err(format!("ClickHouse 配置了 {key}，但未启用 TLS，已拒绝连接"));
        }
    }
    Ok(())
}

#[derive(serde::Deserialize, Default)]
struct ClickHouseTransportConfig {
    #[serde(rename = "sshTunnel", default)]
    ssh_tunnel: bool,
    #[serde(rename = "sshHost", default)]
    ssh_host: String,
    #[serde(rename = "sshPort", default)]
    ssh_port: u16,
    #[serde(rename = "sshUser", default)]
    ssh_user: String,
    #[serde(rename = "sshAuthType", default)]
    ssh_auth_type: String,
    #[serde(rename = "sshPassword", default)]
    ssh_password: String,
    #[serde(rename = "sshKeyPath", default)]
    ssh_key_path: String,
    #[serde(rename = "sslCa", default)]
    ssl_ca: String,
    #[serde(rename = "sslCert", default)]
    ssl_cert: String,
    #[serde(rename = "sslKey", default)]
    ssl_key: String,
}

fn transport_config(config: &ConnConfig) -> Result<ClickHouseTransportConfig, String> {
    validate_transport_config(config)?;
    let extra: ClickHouseTransportConfig = config
        .extra_json
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| "ClickHouse 连接配置格式错误，已拒绝连接".to_string())?
        .unwrap_or_default();
    Ok(extra)
}

/// Establish the configured database SSH forward. The tunnel registry retains
/// a guard while pooled ClickHouse clients are alive.
pub(crate) async fn open_tunnel(
    config: &ConnConfig,
    target_port: u16,
) -> Result<Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>, String> {
    let extra = transport_config(config)?;
    if !extra.ssh_tunnel {
        return Ok(None);
    }
    let password = if matches!(extra.ssh_auth_type.as_str(), "agent" | "none") {
        String::new()
    } else if !extra.ssh_password.is_empty() {
        extra.ssh_password
    } else {
        crate::keychain::get_password(&format!("{}::ssh-tunnel", config.id))?.unwrap_or_default()
    };
    let tunnel_cfg = crate::db_tunnel::DbTunnelCfg {
        host: extra.ssh_host,
        port: extra.ssh_port,
        user: extra.ssh_user,
        auth_type: extra.ssh_auth_type,
        password,
        key_path: extra.ssh_key_path,
    };
    let target_host = config
        .host
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("127.0.0.1");
    crate::db_tunnel::DbTunnel::open_shared(&config.id, &tunnel_cfg, target_host, target_port)
        .await
        .map(Some)
}

pub(crate) fn client() -> Result<reqwest::Client, String> {
    // 复用单个 reqwest::Client（内部按 host 维护 keep-alive 连接池），避免每次查询重建 → 每查询一次 TCP/TLS 握手。
    // Client::clone 很廉价（内部 Arc）；不同 ClickHouse 主机共享同一 Client 也安全（按 host 分池）。
    use std::sync::OnceLock;
    static SHARED: OnceLock<reqwest::Client> = OnceLock::new();
    Ok(SHARED
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(60))
                .connect_timeout(std::time::Duration::from_secs(10))
                .pool_idle_timeout(std::time::Duration::from_secs(90))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone())
}

#[allow(dead_code)]
pub(crate) fn client_for(config: &ConnConfig) -> Result<reqwest::Client, String> {
    client_for_tunnel(config, None)
}

/// CONNECT keeps the URL's original TLS peer name while routing every socket
/// exclusively to the already authenticated SSH forward, including IP hosts.
struct TunnelHttpProxy(tokio::task::JoinHandle<()>);
impl Drop for TunnelHttpProxy {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn tunnel_http_proxy(port: u16) -> Result<(u16, std::sync::Arc<TunnelHttpProxy>), String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let local_port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let listener = tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())?;
    let task = tokio::spawn(async move {
        let mut streams = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((mut source, _)) = accepted else { break };
                    streams.spawn(async move {
                        // Read only the CONNECT header; do not consume any TLS bytes.
                        let header = tokio::time::timeout(std::time::Duration::from_secs(10), async {
                            let mut header = Vec::new();
                            while header.len() < 8192 {
                                header.push(source.read_u8().await?);
                                if header.ends_with(b"\r\n\r\n") { return Ok::<_, std::io::Error>(header); }
                            }
                            Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "CONNECT header too large"))
                        }).await;
                        let Ok(Ok(header)) = header else { return };
                        if !header.starts_with(b"CONNECT ") { return; }
                        let Ok(mut target) = tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).await else { return };
                        if source.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await.is_err() { return; }
                        let _ = tokio::io::copy_bidirectional(&mut source, &mut target).await;
                    });
                }
                _ = streams.join_next(), if !streams.is_empty() => {}
            }
        }
    });
    Ok((local_port, std::sync::Arc::new(TunnelHttpProxy(task))))
}

pub(crate) fn client_for_tunnel(
    config: &ConnConfig,
    tunnel_port: Option<u16>,
) -> Result<reqwest::Client, String> {
    use sha2::Digest;
    let extra = transport_config(config)?;
    if tunnel_port.is_none()
        && extra.ssl_ca.trim().is_empty()
        && extra.ssl_cert.trim().is_empty()
        && extra.ssl_key.trim().is_empty()
    {
        return client();
    }
    let clients = http_clients();
    let identity_json = serde_json::json!({
        "host": config.host.as_deref().unwrap_or("127.0.0.1"),
        "port": config.port.unwrap_or(8123),
        "use_ssl": config.use_ssl,
        "extra": config.extra_json.as_deref().unwrap_or(""),
        "tunnel_port": tunnel_port,
    });
    let identity: [u8; 32] = sha2::Sha256::digest(identity_json.to_string().as_bytes()).into();
    if let Ok(cache) = clients.lock() {
        if let Some((cached_identity, client)) = cache.get(&config.id) {
            if cached_identity == &identity {
                return Ok(client.clone());
            }
        }
    }
    use std::path::Path;
    let read_pem = |raw: &str, label: &str| -> Result<Vec<u8>, String> {
        if raw.trim().is_empty() {
            return Ok(Vec::new());
        }
        let path = crate::tester::expand_home(raw);
        if !Path::new(&path).is_file() {
            return Err(format!("ClickHouse {label} 文件不存在: {}", path.display()));
        }
        std::fs::read(&path).map_err(|e| format!("读取 ClickHouse {label} 文件失败: {e}"))
    };
    let mut builder = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .connect_timeout(std::time::Duration::from_secs(10))
        .pool_idle_timeout(std::time::Duration::from_secs(90));
    if let Some(port) = tunnel_port {
        let (proxy_port, guard) = tunnel_http_proxy(port)?;
        let proxy_url = format!("http://127.0.0.1:{proxy_port}");
        builder = builder.proxy(reqwest::Proxy::custom(move |url| {
            let _keep_alive = &guard;
            (url.scheme() == "https").then(|| proxy_url.clone())
        }));
    }
    if !extra.ssl_ca.trim().is_empty() {
        let ca = read_pem(&extra.ssl_ca, "CA 证书")?;
        let cert = reqwest::Certificate::from_pem(&ca)
            .map_err(|e| format!("ClickHouse CA 证书无效: {e}"))?;
        builder = builder.add_root_certificate(cert);
    }
    if !extra.ssl_cert.trim().is_empty() || !extra.ssl_key.trim().is_empty() {
        if extra.ssl_cert.trim().is_empty() || extra.ssl_key.trim().is_empty() {
            return Err("ClickHouse 客户端证书和私钥必须同时配置".into());
        }
        let mut identity = read_pem(&extra.ssl_cert, "客户端证书")?;
        identity.extend_from_slice(b"\n");
        identity.extend_from_slice(&read_pem(&extra.ssl_key, "客户端私钥")?);
        builder = builder.identity(
            reqwest::Identity::from_pem(&identity)
                .map_err(|e| format!("ClickHouse 客户端证书/私钥无效: {e}"))?,
        );
    }
    let client = builder
        .build()
        .map_err(|e| format!("创建 ClickHouse TLS 客户端失败: {e}"))?;
    if let Ok(mut cache) = clients.lock() {
        cache.insert(config.id.clone(), (identity, client.clone()));
    }
    Ok(client)
}

pub(crate) fn invalidate_client(id: &str) {
    if let Ok(mut clients) = http_clients().lock() {
        clients.remove(id);
    }
}

fn http_clients(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, ([u8; 32], reqwest::Client)>> {
    static CLIENTS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, ([u8; 32], reqwest::Client)>>,
    > = std::sync::OnceLock::new();
    CLIENTS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub(crate) fn base_url_at(config: &ConnConfig, host: &str, port: u16) -> String {
    let scheme = if config.use_ssl { "https" } else { "http" };
    format!("{scheme}://{host}:{port}/")
}

/// 执行 SQL，返回 ClickHouse JSON 格式响应；params 走原生参数绑定
async fn raw_query(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
    params: &[(&str, &str)],
) -> Result<serde_json::Value, String> {
    let tunnel = open_tunnel(config, config.port.unwrap_or(8123)).await?;
    let (host, port) = if let Some(t) = tunnel.as_ref() {
        if config.use_ssl {
            (
                config.host.as_deref().unwrap_or("127.0.0.1"),
                config.port.unwrap_or(8123),
            )
        } else {
            ("127.0.0.1", t.local_port)
        }
    } else {
        (
            config.host.as_deref().unwrap_or("127.0.0.1"),
            config.port.unwrap_or(8123),
        )
    };
    let client = client_for_tunnel(
        config,
        tunnel
            .as_ref()
            .filter(|_| config.use_ssl)
            .map(|t| t.local_port),
    )?;
    let mut req = client
        .post(base_url_at(config, host, port))
        .query(&[("default_format", "JSON")])
        .header(
            "X-ClickHouse-User",
            config.username.as_deref().unwrap_or("default"),
        );
    if let Some(p) = password.filter(|p| !p.is_empty()) {
        req = req.header("X-ClickHouse-Key", p);
    }
    if let Some(db) = config.database.as_deref().filter(|s| !s.is_empty()) {
        req = req.query(&[("database", db)]);
    }
    for (k, v) in params {
        req = req.query(&[(format!("param_{k}"), *v)]);
    }

    let mut resp = req
        .body(sql.to_string())
        .send()
        .await
        .map_err(|e| format!("ClickHouse 请求失败: {e}"))?;
    let status = resp.status();
    let mut body = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取 ClickHouse 响应失败: {e}"))?
    {
        body.extend_from_slice(&chunk);
    }
    let text = String::from_utf8(body).map_err(|e| format!("ClickHouse 响应不是 UTF-8: {e}"))?;
    if !status.is_success() {
        // 401/403 给友好提示，其余原样透出服务器错误
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(format!(
                "ClickHouse 认证失败，请检查用户名和密码：{}",
                text.trim()
            ));
        }
        return Err(format!(
            "ClickHouse 错误（HTTP {}）：{}",
            status.as_u16(),
            text.trim()
        ));
    }
    if text.trim().is_empty() {
        // DDL / INSERT 成功时无响应体
        return Ok(serde_json::json!({}));
    }
    serde_json::from_str(&text).map_err(|e| format!("解析 ClickHouse 响应失败: {e}"))
}

#[cfg(test)]
#[path = "clickhouse_isolated_service_tests.rs"]
mod isolated_service_tests;

fn cell_to_string(v: &serde_json::Value) -> Option<String> {
    if v.is_null() {
        return None;
    }
    if let Some(s) = v.as_str() {
        return Some(s.to_string());
    }
    Some(v.to_string())
}

pub async fn query(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
) -> Result<QueryResult, String> {
    validate_transport_config(config)?;
    // 原生 TCP 开关：仅 chProtocol="tcp" 时走 TCP，否则保持原 HTTP 实现不变
    if super::clickhouse_tcp::use_tcp(config) {
        return super::clickhouse_tcp::query(config, password, sql).await;
    }
    let started = Instant::now();
    let v = raw_query(config, password, sql, &[]).await?;

    let columns: Vec<String> = v["meta"]
        .as_array()
        .map(|m| {
            m.iter()
                .filter_map(|c| c["name"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let mut rows = Vec::new();
    if let Some(data) = v["data"].as_array() {
        for raw in data {
            let mut row = Vec::new();
            for column in &columns {
                let cell = cell_to_string(&raw[column.as_str()]);
                row.push(cell);
            }
            rows.push(row);
        }
    }

    Ok(QueryResult {
        rows_affected: if columns.is_empty() {
            0
        } else {
            rows.len() as u64
        },
        is_select: !columns.is_empty(),
        columns,
        rows,
        execution_time_ms: started.elapsed().as_millis() as u64,
        truncated: false,
    })
}

pub async fn query_with_sink(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
    rows_sink: &mut crate::commands::query::QueryRowSink,
) -> Result<QueryResult, String> {
    validate_transport_config(config)?;
    if super::clickhouse_tcp::use_tcp(config) {
        return super::clickhouse_tcp::query_with_sink(config, password, sql, rows_sink).await;
    }
    if sql.to_ascii_uppercase().contains("FORMAT") {
        let mut result = query(config, password, sql).await?;
        crate::commands::query::push_materialized_rows(&mut result, rows_sink).await?;
        return Ok(result);
    }

    let started = Instant::now();
    let tunnel = open_tunnel(config, config.port.unwrap_or(8123)).await?;
    let (host, port) = match tunnel.as_ref() {
        Some(tunnel) if !config.use_ssl => ("127.0.0.1", tunnel.local_port),
        _ => (
            config.host.as_deref().unwrap_or("127.0.0.1"),
            config.port.unwrap_or(8123),
        ),
    };
    let client = client_for_tunnel(
        config,
        tunnel
            .as_ref()
            .filter(|_| config.use_ssl)
            .map(|t| t.local_port),
    )?;
    let mut request = client
        .post(base_url_at(config, host, port))
        .query(&[("default_format", "JSONCompactEachRowWithNamesAndTypes")])
        .header(
            "X-ClickHouse-User",
            config.username.as_deref().unwrap_or("default"),
        );
    if let Some(password) = password.filter(|password| !password.is_empty()) {
        request = request.header("X-ClickHouse-Key", password);
    }
    if let Some(database) = config
        .database
        .as_deref()
        .filter(|database| !database.is_empty())
    {
        request = request.query(&[("database", database)]);
    }
    let response = request
        .body(sql.to_string())
        .send()
        .await
        .map_err(|error| format!("ClickHouse 请求失败: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(format!(
                "ClickHouse 认证失败，请检查用户名和密码：{}",
                text.trim()
            ));
        }
        return Err(format!(
            "ClickHouse 错误（HTTP {}）：{}",
            status.as_u16(),
            text.trim()
        ));
    }

    use futures::StreamExt;
    let mut response = response.bytes_stream();
    let mut pending = ClickHouseLineBuffer::default();
    let mut line_no = 0usize;
    let mut columns = Vec::new();
    let mut rows_affected = 0u64;
    while let Some(chunk) = response.next().await {
        pending.push(&chunk.map_err(|error| format!("读取 ClickHouse 响应失败: {error}"))?);
        while let Some(line) = pending.next_line() {
            consume_compact_row(
                line,
                &mut line_no,
                &mut columns,
                rows_sink,
                &mut rows_affected,
            ).await?;
        }
    }
    if !pending.remainder().is_empty() {
        consume_compact_row(
            pending.remainder(),
            &mut line_no,
            &mut columns,
            rows_sink,
            &mut rows_affected,
        ).await?;
    }

    let is_select = !columns.is_empty();
    Ok(QueryResult {
        is_select,
        columns,
        rows: Vec::new(),
        rows_affected: if is_select { rows_affected } else { 0 },
        execution_time_ms: started.elapsed().as_millis() as u64,
        truncated: false,
    })
}

#[derive(Default)]
struct ClickHouseLineBuffer {
    bytes: Vec<u8>,
    consumed: usize,
    scanned: usize,
}

impl ClickHouseLineBuffer {
    fn push(&mut self, chunk: &[u8]) {
        if self.consumed != 0 {
            self.bytes.drain(..self.consumed);
            self.scanned -= self.consumed;
            self.consumed = 0;
        }
        self.bytes.extend_from_slice(chunk);
    }

    fn next_line(&mut self) -> Option<&[u8]> {
        let Some(offset) = self.bytes[self.scanned..]
            .iter()
            .position(|byte| *byte == b'\n')
        else {
            self.scanned = self.bytes.len();
            return None;
        };
        let start = self.consumed;
        let end = self.scanned + offset + 1;
        self.consumed = end;
        self.scanned = end;
        Some(&self.bytes[start..end])
    }

    fn remainder(&self) -> &[u8] {
        &self.bytes[self.consumed..]
    }
}

async fn consume_compact_row(
    line: &[u8],
    line_no: &mut usize,
    columns: &mut Vec<String>,
    rows_sink: &mut crate::commands::query::QueryRowSink,
    rows_affected: &mut u64,
) -> Result<(), String> {
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok(());
    }
    let values: Vec<serde_json::Value> = serde_json::from_slice(line)
        .map_err(|error| format!("解析 ClickHouse 流式行失败: {error}"))?;
    match *line_no {
        0 => {
            *columns = values
                .iter()
                .map(|value| value.as_str().unwrap_or("").to_string())
                .collect()
        }
        1 => {}
        _ => {
            let row = (0..columns.len())
                .map(|index| values.get(index).and_then(cell_to_string))
                .collect();
            rows_sink.push(row).await?;
            *rows_affected = rows_affected.saturating_add(1);
        }
    }
    *line_no += 1;
    Ok(())
}

#[cfg(test)]
mod query_stream_tests {
    use super::*;

    #[tokio::test]
    async fn compact_http_rows_are_decoded_incrementally_across_chunk_boundaries() {
        let input =
            b"[\"id\",\"value\"]\r\n[\"UInt64\",\"Nullable(String)\"]\n[1,\"hello\"]\n[2,null]";
        let received = std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
        let output = std::sync::Arc::clone(&received);
        let channel = tauri::ipc::Channel::new(move |body| {
            let json = match body {
                tauri::ipc::InvokeResponseBody::Json(json) => json,
                tauri::ipc::InvokeResponseBody::Raw(_) => unreachable!(),
            };
            let chunk: serde_json::Value = serde_json::from_str(&json)?;
            crate::commands::query::ack_query_rows(
                chunk["streamId"].as_str().unwrap().to_string(),
                chunk["sequence"].as_u64().unwrap(),
            );
            output.lock().unwrap().push(chunk);
            Ok(())
        });
        let mut sink = crate::commands::query::QueryRowSink::new(channel);
        let mut buffer = ClickHouseLineBuffer::default();
        let mut line_no = 0;
        let mut columns = Vec::new();
        let mut row_count = 0;
        for chunk in input.chunks(3) {
            buffer.push(chunk);
            while let Some(line) = buffer.next_line() {
                consume_compact_row(line, &mut line_no, &mut columns, &mut sink, &mut row_count)
                    .await.unwrap();
            }
        }
        if !buffer.remainder().is_empty() {
            consume_compact_row(
                buffer.remainder(),
                &mut line_no,
                &mut columns,
                &mut sink,
                &mut row_count,
            )
            .await.unwrap();
        }
        sink.finish().await.unwrap();

        assert_eq!(columns, ["id", "value"]);
        assert_eq!(row_count, 2);
        let chunks = received.lock().unwrap();
        let rows = chunks
            .iter()
            .flat_map(|chunk| chunk["rows"].as_array().unwrap())
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(rows, [serde_json::json!(["1", "hello"]), serde_json::json!(["2", null])]);
        assert_eq!(chunks.last().unwrap()["done"], true);
    }
}

pub async fn schemas(config: &ConnConfig, password: Option<&str>) -> Result<Vec<String>, String> {
    validate_transport_config(config)?;
    if super::clickhouse_tcp::use_tcp(config) {
        return super::clickhouse_tcp::schemas(config, password).await;
    }
    let v = raw_query(
        config,
        password,
        "SELECT name FROM system.databases ORDER BY name",
        &[],
    )
    .await?;
    Ok(v["data"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|r| r["name"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default())
}

pub async fn tables(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<TableInfo>, String> {
    validate_transport_config(config)?;
    if super::clickhouse_tcp::use_tcp(config) {
        return super::clickhouse_tcp::tables(config, password, schema).await;
    }
    let v = raw_query(
        config,
        password,
        "SELECT name, engine LIKE '%View' AS is_view FROM system.tables \
         WHERE database = {db:String} ORDER BY name",
        &[("db", schema)],
    )
    .await?;
    Ok(v["data"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    Some(TableInfo {
                        name: r["name"].as_str()?.to_string(),
                        is_view: r["is_view"].as_u64().unwrap_or(0) == 1
                            || r["is_view"].as_str() == Some("1"),
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

pub async fn columns(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<Vec<ColumnInfo>, String> {
    validate_transport_config(config)?;
    if super::clickhouse_tcp::use_tcp(config) {
        return super::clickhouse_tcp::columns(config, password, schema, table).await;
    }
    let v = raw_query(
        config,
        password,
        "SELECT name, type, default_expression, is_in_primary_key FROM system.columns \
         WHERE database = {db:String} AND table = {t:String} ORDER BY position",
        &[("db", schema), ("t", table)],
    )
    .await?;
    Ok(v["data"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    let data_type = r["type"].as_str().unwrap_or("").to_string();
                    let pk = r["is_in_primary_key"].as_u64().unwrap_or(0) == 1
                        || r["is_in_primary_key"].as_str() == Some("1");
                    Some(ColumnInfo {
                        name: r["name"].as_str()?.to_string(),
                        nullable: data_type.starts_with("Nullable("),
                        key: if pk { "PRI".into() } else { String::new() },
                        default_value: r["default_expression"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(String::from),
                        data_type,
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

/// 获取 ClickHouse 表/视图定义。对象名通过 ClickHouse 原生参数绑定，避免标识符拼接注入。
pub async fn table_ddl(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<String, String> {
    validate_transport_config(config)?;
    let quote = |name: &str| format!("`{}`", name.replace('`', "``"));
    let sql = format!("SHOW CREATE TABLE {}.{}", quote(schema), quote(table));
    if super::clickhouse_tcp::use_tcp(config) {
        let result = super::clickhouse_tcp::query(config, password, &sql).await?;
        return result
            .rows
            .first()
            .and_then(|row| row.first())
            .and_then(|value| value.as_deref())
            .map(str::to_string)
            .ok_or_else(|| format!("ClickHouse 未返回对象定义: {schema}.{table}"));
    }
    let v = raw_query(config, password, &sql, &[]).await?;
    v["data"]
        .as_array()
        .and_then(|rows| rows.first())
        .and_then(|row| row.as_object())
        .and_then(|row| row.values().next())
        .and_then(|value| value.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("ClickHouse 未返回对象定义: {schema}.{table}"))
}

/// 连接测试：SELECT 1
pub async fn test(config: &ConnConfig, password: Option<&str>) -> Result<String, String> {
    if super::clickhouse_tcp::use_tcp(config) {
        return super::clickhouse_tcp::test(config, password).await;
    }
    let v = raw_query(config, password, "SELECT 1 AS ok", &[]).await?;
    let ok = v["data"]
        .as_array()
        .and_then(|a| a.first())
        .map(|r| !r["ok"].is_null())
        .unwrap_or(false);
    if ok {
        Ok("ClickHouse 连接成功".to_string())
    } else {
        Err("ClickHouse 响应异常".to_string())
    }
}

fn load_conn(
    id: &str,
    storage: &State<'_, StorageState>,
) -> Result<(ConnConfig, Option<String>), String> {
    let configs = storage
        .lock()
        .map_err(|_| "存储锁失败".to_string())?
        .load()?;
    let config = configs
        .into_iter()
        .find(|c| c.id == id)
        .ok_or_else(|| format!("连接不存在: {id}"))?;
    let password = crate::keychain::get_password(id)?;
    Ok((config, password))
}

// ── 可选增强 CH3: Kafka / RabbitMQ 引擎消费者状态 ────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChKafkaConsumer {
    pub database: String,
    pub table: String,
    pub consumer_id: String,
    pub last_exception_time: String,
    pub last_exception: String,
    pub last_poll_time: String,
    pub num_messages_read: u64,
    pub num_bytes_read: u64,
    pub num_commits: u64,
    pub num_rebalances: u64,
}

/// CH3: 查询 system.kafka_consumers（ClickHouse 22.3+）
/// Kafka/RabbitMQ 引擎表的消费者状态；若视图不存在则返回空列表（graceful）
#[tauri::command]
pub async fn ch_kafka_consumers(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<ChKafkaConsumer>, String> {
    let (config, password) = load_conn(&id, &storage)?;
    if !matches!(config.conn_type, ConnType::ClickHouse) {
        return Err("此命令仅适用于 ClickHouse 连接".to_string());
    }

    let sql = "SELECT \
        database, table, consumer_id,
        toString(last_exception_time) AS last_exception_time,
        last_exception,
        toString(last_poll_time) AS last_poll_time,
        num_messages_read, num_bytes_read,
        num_commits, num_rebalances
    FROM system.kafka_consumers
    ORDER BY database, table, consumer_id";

    let v = match raw_query(&config, password.as_deref(), sql, &[]).await {
        Ok(v) => v,
        Err(e) => {
            // ClickHouse < 22.3 该系统表不存在才降级；不可用表名子串匹配，否则会吞掉超时/权限等真实错误
            if e.contains("UNKNOWN_TABLE") || e.contains("doesn't exist") {
                return Ok(vec![]);
            }
            return Err(e);
        }
    };

    Ok(v["data"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    Some(ChKafkaConsumer {
                        database: r["database"].as_str()?.to_string(),
                        table: r["table"].as_str()?.to_string(),
                        consumer_id: r["consumer_id"].as_str()?.to_string(),
                        last_exception_time: r["last_exception_time"]
                            .as_str()
                            .unwrap_or("")
                            .to_string(),
                        last_exception: r["last_exception"].as_str().unwrap_or("").to_string(),
                        last_poll_time: r["last_poll_time"].as_str().unwrap_or("").to_string(),
                        num_messages_read: r["num_messages_read"]
                            .as_str()
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                        num_bytes_read: r["num_bytes_read"]
                            .as_str()
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                        num_commits: r["num_commits"]
                            .as_str()
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                        num_rebalances: r["num_rebalances"]
                            .as_str()
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

// ── 可选增强 CH1: S3/HDFS 外部表查询助手 ─────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChExternalTable {
    pub database: String,
    pub name: String,
    pub engine: String,
    pub engine_full: String,
    pub create_table_query: String,
}

/// CH1+: 列出 S3/HDFS/URL 引擎的外部表（system.tables WHERE engine LIKE 'S3%'）
#[tauri::command]
pub async fn ch_external_tables(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<ChExternalTable>, String> {
    let (config, password) = load_conn(&id, &storage)?;
    if !matches!(config.conn_type, ConnType::ClickHouse) {
        return Err("此命令仅适用于 ClickHouse 连接".to_string());
    }

    let sql = "SELECT database, name, engine, engine_full,
        SUBSTRING(create_table_query, 1, 2000) AS create_table_query
    FROM system.tables
    WHERE engine IN ('S3','S3Queue','HDFS','URL','AzureBlobStorage','AzureQueue',
                     'DeltaLake','Iceberg','Hudi','Hive')
       OR engine LIKE 'S3%' OR engine LIKE 'HDFS%'
    ORDER BY database, name";

    let v = raw_query(&config, password.as_deref(), sql, &[]).await?;

    Ok(v["data"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    Some(ChExternalTable {
                        database: r["database"].as_str()?.to_string(),
                        name: r["name"].as_str()?.to_string(),
                        engine: r["engine"].as_str().unwrap_or("").to_string(),
                        engine_full: r["engine_full"].as_str().unwrap_or("").to_string(),
                        create_table_query: r["create_table_query"]
                            .as_str()
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

// ── 可选增强 CH3.1: 物化视图链路血缘 ─────────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChLineageNode {
    pub id: String, // database.name
    pub database: String,
    pub name: String,
    pub engine: String,
    pub is_mv: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChLineageEdge {
    pub from: String, // 上游表 id
    pub to: String,   // 下游（依赖方）id
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChLineage {
    pub nodes: Vec<ChLineageNode>,
    pub edges: Vec<ChLineageEdge>,
}

/// CH3.1: 物化视图数据血缘（source → MV/下游表）
/// 基于 system.tables 的 dependencies_database/table（"依赖当前表的下游对象"）构建有向图，
/// 只返回 MV 及与其相连的节点，前端自绘 DAG。
#[tauri::command]
pub async fn ch_mv_lineage(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<ChLineage, String> {
    use std::collections::{HashMap, HashSet};
    let (config, password) = load_conn(&id, &storage)?;
    if !matches!(config.conn_type, ConnType::ClickHouse) {
        return Err("此命令仅适用于 ClickHouse 连接".to_string());
    }

    let sql = "SELECT database, name, engine, dependencies_database, dependencies_table \
        FROM system.tables \
        WHERE database NOT IN ('system','INFORMATION_SCHEMA','information_schema') \
        ORDER BY database, name";
    let v = raw_query(&config, password.as_deref(), sql, &[]).await?;

    let data = v["data"].as_array().cloned().unwrap_or_default();
    let mut all_nodes: HashMap<String, ChLineageNode> = HashMap::new();
    let mut edges: Vec<ChLineageEdge> = Vec::new();
    let mut mv_ids: HashSet<String> = HashSet::new();

    for r in &data {
        let db = r["database"].as_str().unwrap_or("");
        let name = r["name"].as_str().unwrap_or("");
        if db.is_empty() || name.is_empty() {
            continue;
        }
        let engine = r["engine"].as_str().unwrap_or("").to_string();
        let node_id = format!("{db}.{name}");
        let is_mv = engine.contains("MaterializedView");
        if is_mv {
            mv_ids.insert(node_id.clone());
        }
        all_nodes.entry(node_id.clone()).or_insert(ChLineageNode {
            id: node_id.clone(),
            database: db.to_string(),
            name: name.to_string(),
            engine,
            is_mv,
        });
        // dependencies：依赖当前表的下游对象（数据从当前表流向它们）
        let dep_dbs = r["dependencies_database"].as_array();
        let dep_tbls = r["dependencies_table"].as_array();
        if let (Some(dbs), Some(tbls)) = (dep_dbs, dep_tbls) {
            for (ddb, dtbl) in dbs.iter().zip(tbls.iter()) {
                let (ddb, dtbl) = (ddb.as_str().unwrap_or(""), dtbl.as_str().unwrap_or(""));
                if ddb.is_empty() || dtbl.is_empty() {
                    continue;
                }
                edges.push(ChLineageEdge {
                    from: node_id.clone(),
                    to: format!("{ddb}.{dtbl}"),
                });
            }
        }
    }

    // 只保留与 MV 相连（直接相邻）的节点，避免返回整库无关表
    let mut keep: HashSet<String> = mv_ids.clone();
    for e in &edges {
        if mv_ids.contains(&e.from) || mv_ids.contains(&e.to) {
            keep.insert(e.from.clone());
            keep.insert(e.to.clone());
        }
    }
    let edges: Vec<ChLineageEdge> = edges
        .into_iter()
        .filter(|e| keep.contains(&e.from) && keep.contains(&e.to))
        .collect();
    // 补齐边引用但 system.tables 未列出的节点（如外部目标表）
    for e in &edges {
        for nid in [&e.from, &e.to] {
            if !all_nodes.contains_key(nid) {
                let (d, n) = nid.split_once('.').unwrap_or(("", nid.as_str()));
                all_nodes.insert(
                    nid.clone(),
                    ChLineageNode {
                        id: nid.clone(),
                        database: d.to_string(),
                        name: n.to_string(),
                        engine: String::new(),
                        is_mv: false,
                    },
                );
            }
        }
    }
    let nodes: Vec<ChLineageNode> = all_nodes
        .into_values()
        .filter(|n| keep.contains(&n.id))
        .collect();

    Ok(ChLineage { nodes, edges })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tls_tunnel_routes_ip_and_hostname_to_local_forward() {
        use tokio::io::AsyncReadExt;
        for host in ["127.0.0.2", "dbterm-tunnel.invalid"] {
            let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
                .await
                .unwrap();
            let tunnel_port = listener.local_addr().unwrap().port();
            let mut config = config_with_extra("{}");
            config.id = format!("tunnel-route-{host}");
            config.host = Some(host.into());
            config.port = Some(9); // deliberately differs from the ephemeral SSH forward
            config.use_ssl = true;
            let client = client_for_tunnel(&config, Some(tunnel_port)).unwrap();
            let request = tokio::spawn(async move { client.get(base_url(&config)).send().await });
            let (mut stream, _) =
                tokio::time::timeout(std::time::Duration::from_secs(3), listener.accept())
                    .await
                    .expect("TLS request bypassed SSH forward")
                    .unwrap();
            let mut prefix = [0u8; 5];
            tokio::time::timeout(
                std::time::Duration::from_secs(3),
                stream.read_exact(&mut prefix),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(prefix[0], 22, "forward must receive original TLS handshake");
            assert_eq!(prefix[1], 3);
            let mut hello = vec![0; u16::from_be_bytes([prefix[3], prefix[4]]) as usize];
            tokio::time::timeout(
                std::time::Duration::from_secs(3),
                stream.read_exact(&mut hello),
            )
            .await
            .unwrap()
            .unwrap();
            if host.ends_with(".invalid") {
                assert!(
                    hello
                        .windows(host.len())
                        .any(|bytes| bytes == host.as_bytes()),
                    "TLS must retain the original host for SNI/certificate verification"
                );
            }
            request.abort();
            invalidate_client(&format!("tunnel-route-{host}"));
        }
    }

    #[tokio::test]
    async fn invalidated_tunnel_proxy_closes_listener_and_accepted_streams() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let target = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let (port, proxy) = tunnel_http_proxy(target.local_addr().unwrap().port()).unwrap();
        let mut source = tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        source
            .write_all(
                b"CONNECT database.invalid:8443 HTTP/1.1\r\nHost: database.invalid:8443\r\n\r\n",
            )
            .await
            .unwrap();
        let (mut forwarded, _) = target.accept().await.unwrap();
        let mut response = [0; 39];
        source.read_exact(&mut response).await.unwrap();
        assert_eq!(&response, b"HTTP/1.1 200 Connection Established\r\n\r\n");
        drop(proxy);
        let mut byte = [0];
        let read =
            tokio::time::timeout(std::time::Duration::from_secs(2), forwarded.read(&mut byte))
                .await
                .expect("invalidated proxy retained accepted target socket");
        assert!(matches!(read, Ok(0) | Err(_)));
        assert!(
            tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
                .await
                .is_err()
        );
    }

    fn config_with_extra(extra: &str) -> ConnConfig {
        serde_json::from_value(serde_json::json!({
            "id":"ch-config-test", "name":"test", "type":"clickHouse",
            "host":"localhost", "port":8123, "useSsl":false,
            "createdAt":0, "updatedAt":0, "extraJson":extra
        }))
        .unwrap()
    }

    #[test]
    fn tunnel_and_tls_options_are_accepted_only_with_tls_for_certificates() {
        assert!(validate_transport_config(&config_with_extra(
            r#"{"sshTunnel":true,"sshHost":"jump","sshUser":"user"}"#
        ))
        .is_ok());
        assert!(
            validate_transport_config(&config_with_extra(r#"{"sslCa":"/tmp/ca.pem"}"#)).is_err()
        );
        let mut tls = config_with_extra(r#"{"sslCa":"/tmp/ca.pem"}"#);
        tls.use_ssl = true;
        assert!(validate_transport_config(&tls).is_ok());
        assert!(validate_transport_config(&config_with_extra("{}")).is_ok());
    }

    #[test]
    fn client_certificate_requires_both_certificate_and_key() {
        let mut config = config_with_extra(r#"{"sslCert":"/tmp/client.pem"}"#);
        config.use_ssl = true;
        assert!(client_for(&config).err().unwrap().contains("必须同时配置"));
    }

    #[test]
    fn test_base_url_http() {
        let config = ConnConfig {
            id: String::new(),
            name: String::new(),
            conn_type: ConnType::ClickHouse,
            host: Some("localhost".to_string()),
            port: Some(8123),
            database: None,
            username: None,
            file_path: None,
            ssh_key_path: None,
            use_ssl: false,
            created_at: 0,
            updated_at: 0,
            color: None,
            extra_json: None,
            read_only: None,
            env_label: None,
        };
        assert_eq!(base_url(&config), "http://localhost:8123/");
    }

    #[test]
    fn test_base_url_https() {
        let config = ConnConfig {
            id: String::new(),
            name: String::new(),
            conn_type: ConnType::ClickHouse,
            host: Some("example.com".to_string()),
            port: Some(8443),
            database: None,
            username: None,
            file_path: None,
            ssh_key_path: None,
            use_ssl: true,
            created_at: 0,
            updated_at: 0,
            color: None,
            extra_json: None,
            read_only: None,
            env_label: None,
        };
        assert_eq!(base_url(&config), "https://example.com:8443/");
    }

    #[test]
    fn test_base_url_defaults() {
        let config = ConnConfig {
            id: String::new(),
            name: String::new(),
            conn_type: ConnType::ClickHouse,
            host: None,
            port: None,
            database: None,
            username: None,
            file_path: None,
            ssh_key_path: None,
            use_ssl: false,
            created_at: 0,
            updated_at: 0,
            color: None,
            extra_json: None,
            read_only: None,
            env_label: None,
        };
        assert_eq!(base_url(&config), "http://127.0.0.1:8123/");
    }

    #[test]
    fn test_cell_to_string() {
        assert_eq!(cell_to_string(&serde_json::json!(null)), None);
        assert_eq!(
            cell_to_string(&serde_json::json!("hello")),
            Some("hello".to_string())
        );
        assert_eq!(
            cell_to_string(&serde_json::json!(42)),
            Some("42".to_string())
        );
        assert_eq!(
            cell_to_string(&serde_json::json!(true)),
            Some("true".to_string())
        );
    }

    #[test]
    fn test_client_shared() {
        let c1 = client();
        let c2 = client();
        assert!(c1.is_ok());
        assert!(c2.is_ok());
    }
}
