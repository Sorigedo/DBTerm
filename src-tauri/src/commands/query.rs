//! # Database Query Module
//!
//! Core database query execution and metadata retrieval for all supported database types.
//!
//! This module provides:
//! - SQL query execution with cancellation support
//! - Connection pooling for MySQL, PostgreSQL, Redis, MongoDB, DuckDB, SQL Server
//! - Database/schema/table/column metadata queries
//! - DDL (CREATE TABLE) generation
//! - Stored procedures/functions/triggers listing
//! - Multi-database abstraction via connection dispatching
//!
//! ## Supported Database Types
//!
//! - **MySQL/MariaDB/TiDB/OceanBase** - via `mysql_async`
//! - **PostgreSQL/KingBase/OpenGauss** - via `tokio-postgres`
//! - **SQLite** - via `rusqlite`
//! - **Redis** - via `redis` crate
//! - **MongoDB** - via `mongodb` official driver
//! - **DuckDB** - via C API dynamic loading
//! - **SQL Server** - via `tiberius` pure Rust driver
//! - **Oracle** - via OCI dynamic loading
//! - **ClickHouse** - via HTTP interface
//!
//! ## Architecture
//!
//! All queries are tagged with `/* DBTerm */` comment for identification in
//! database process lists and slow query logs.
//!
//! Connection configurations are parsed from `extra_json` field in [`ConnConfig`],
//! supporting SSL/TLS, SSH tunneling, and database-specific options.

use std::time::{Duration, Instant};
use tauri::{ipc::Channel, State};
use tracing::instrument;
use crate::{
    models::{ColumnInfo, ConnConfig, ConnType, QueryResult, TableInfo},
    storage::StorageState,
};
use super::sqlite_admin::SqliteAttachMap;
use super::duckdb::{DuckPool, dispatch_duck_query_with_target, dispatch_duck_schemas, dispatch_duck_tables};
use super::driver::DriverRegistry;
use super::sqlserver::{SsPool, dispatch_ss_query, dispatch_ss_schemas, dispatch_ss_tables, dispatch_ss_db_schemas, dispatch_ss_schema_tables};
mod strategy;
mod row_limit;
mod cancellation;
mod mysql;
mod postgres;
mod sqlite;
mod duckdb;
mod clickhouse;
mod connection_config;
mod sql_ident;
#[cfg(test)]
mod updates;
mod pool_identity;
use connection_config::DbConnCfg;
#[cfg(test)]
use mysql::CachedMyPool;
#[cfg(test)]
use postgres::CachedPgPool;
pub(crate) use row_limit::{apply_query_row_limit, is_query_stmt};
#[cfg(test)]
pub(super) use row_limit::{apply_sqlserver_row_limit, has_limit_clause, supports_auto_row_limit};
pub(crate) use cancellation::{abort_register_for, validate_cancel_token, QueryLease};
pub use cancellation::cancel_abort_for;
#[cfg(test)]
use cancellation::{abort_reg, AbortEntry};
pub(crate) use mysql::cell as mysql_cell;
pub(crate) use mysql::MySqlPwdExt;

#[cfg(test)]
async fn mysql_query(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
    cancel_token: Option<&str>,
) -> Result<QueryResult, String> {
    mysql::query(config, password, sql, cancel_token).await
}

// ── Client identification & connection configuration ─────────────────────────

/// SQL client tag added to all queries for identification in database logs
///
/// This comment appears in:
/// - MySQL: `SHOW PROCESSLIST`
/// - PostgreSQL: `pg_stat_activity`
/// - SQL Server: `sys.dm_exec_requests`
/// - Slow query logs
const CLIENT_TAG: &str = "/* DBTerm */";

/// Prepends client tag to SQL statement
fn tag_sql(sql: &str) -> String { format!("{CLIENT_TAG} {sql}") }

pub(crate) fn resolve_sql_tls_mode(config: &ConnConfig, explicit: &str) -> Result<&'static str, String> {
    if let Some(raw) = config.extra_json.as_deref().filter(|s| !s.trim().is_empty()) {
        let extra: serde_json::Value = serde_json::from_str(raw).map_err(|_| "连接扩展配置损坏，无法核验 TLS 模式，已拒绝连接".to_string())?;
        if !extra.is_object() || extra.get("sslMode").is_some_and(|v| !v.is_string()) {
            return Err("TLS 模式配置类型无效，已拒绝连接".into());
        }
        if extra.get("sslMode").and_then(|v| v.as_str()).is_some_and(|mode| mode != explicit) {
            return Err("连接配置解析失败，TLS 模式与原始设置不一致，已拒绝连接".into());
        }
    }
    match explicit {
        "" if config.use_ssl => Ok("require"),
        "" | "disabled" => Ok("disabled"),
        "require" => Ok("require"),
        "verify-ca" => Ok("verify-ca"),
        "verify-full" => Ok("verify-full"),
        _ => Err("未知 TLS 模式，已拒绝连接；请在连接设置中明确选择加密策略".into()),
    }
}

pub(crate) fn mysql_tls_mode(config: &ConnConfig, explicit: &str) -> Result<sqlx::mysql::MySqlSslMode, String> {
    mysql::tls_mode(config, explicit)
}

pub(crate) fn pg_tls_mode(config: &ConnConfig, explicit: &str) -> Result<sqlx::postgres::PgSslMode, String> {
    postgres::tls_mode(config, explicit)
}

fn validate_read_only_init_sql(cfg: &DbConnCfg, read_only: bool) -> Result<(), String> {
    if read_only && !cfg.init_sql.trim().is_empty() {
        return Err("只读连接不能执行初始化 SQL；请移除初始化语句后连接".into());
    }
    Ok(())
}

/// Include all persisted settings, database credentials and effective tunnel
/// credentials. IDs are only lookup keys; never evidence that endpoints match.
pub(crate) fn pool_identity(config: &ConnConfig, password: Option<&str>, tunnel_password: &str) -> Result<[u8; 32], String> {
    pool_identity::identity(config, password, tunnel_password)
}

pub(crate) async fn pool_build_lock(id: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    use std::sync::{Arc, OnceLock, Weak};
    type Locks = std::collections::HashMap<String, Weak<tokio::sync::Mutex<()>>>;
    static LOCKS: OnceLock<tokio::sync::Mutex<Locks>> = OnceLock::new();
    let mut locks = LOCKS.get_or_init(|| tokio::sync::Mutex::new(Locks::new())).lock().await;
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(id).and_then(Weak::upgrade) { return lock; }
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    locks.insert(id.to_string(), Arc::downgrade(&lock));
    lock
}

const QUERY_POOL_CACHE_IDLE: Duration = Duration::from_secs(300);

fn reap_idle_query_pools(now: std::time::Instant) {
    mysql::reap_idle_pools(now);
    postgres::reap_idle_pools(now);
    sqlite::reap_idle_pools(now);
}

fn start_query_pool_maintenance() {
    static STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    STARTED.get_or_init(|| {
        tokio::spawn(async {
            let mut interval=tokio::time::interval(Duration::from_secs(60));
            interval.tick().await;
            loop {
                interval.tick().await;
                reap_idle_query_pools(std::time::Instant::now());
            }
        });
    });
}

/// 建立 MySQL/MariaDB 连接，自动处理 SSH 隧道、SSL、超时、init SQL
/// 返回 `(连接, 隧道守卫)`；隧道守卫必须与连接同生命周期
#[instrument(skip(config, password), fields(conn_id = %config.id, conn_type = "MySQL"))]
pub(crate) async fn mysql_connect(config: &ConnConfig, password: Option<&str>)
    -> Result<(sqlx::mysql::MySqlConnection, Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>), String>
{
    mysql::connect(config, password).await
}

// ── MySQL 连接池 ───────────────────────────────────────────────────────────────
// 仅供「非取消、高频」的元数据/浏览路径(schemas/tables/columns)复用，缓解每查询新建连接导致的连接数暴增。
// 查询执行路径(mysql_query)仍用独占连接：取消要靠关连接中止，不能走池。
#[cfg(test)]
fn mysql_pool_reg() -> &'static std::sync::Mutex<std::collections::HashMap<String, mysql::CachedMyPool>> {
    mysql::pool_reg()
}

/// 失效某连接的 MySQL 池（保存/删除连接配置后调用，使新主机/密码/只读等生效）。
pub fn invalidate_mysql_pool(id: &str) {
    mysql::invalidate_pool(id)
}

/// 取得（或惰性建立）该连接的 MySQL 连接池；隧道已死则重建。
#[cfg(test)]
async fn mysql_pool(config: &ConnConfig, password: Option<&str>) -> Result<sqlx::mysql::MySqlPool, String> {
    mysql::pool(config, password).await
}

/// 建立 PostgreSQL 连接，自动处理 SSH 隧道、SSL、超时、init SQL、application_name
#[instrument(skip(config, password), fields(conn_id = %config.id, conn_type = "PostgreSQL"))]
pub(crate) async fn pg_connect(config: &ConnConfig, password: Option<&str>)
    -> Result<(sqlx::postgres::PgConnection, Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>), String>
{
    postgres::connect(config, password).await
}

// ── PostgreSQL 连接池（同 MySQL：仅供浏览路径复用；查询执行仍用独占连接以支持取消）──
#[cfg(test)]
fn pg_pool_reg() -> &'static std::sync::Mutex<std::collections::HashMap<String, postgres::CachedPgPool>> {
    postgres::pool_reg()
}
pub fn invalidate_pg_pool(id: &str) {
    postgres::invalidate_pool(id)
}
#[cfg(test)]
async fn pg_pool(config: &ConnConfig, password: Option<&str>) -> Result<sqlx::postgres::PgPool, String> {
    postgres::pool(config, password).await
}

// ── SQLite 浏览连接池（只供 list_tables / list_columns / list_tables_meta）──
// SQLite 读操作可并发（WAL 模式下）；写路径仍用独占连接。
#[cfg(test)]
fn sqlite_pool_reg() -> &'static std::sync::Mutex<std::collections::HashMap<String, sqlite::CachedSqlitePool>> {
    sqlite::pool_reg()
}

pub fn invalidate_sqlite_pool(id: &str) {
    sqlite::invalidate_pool(id)
}

#[cfg(test)]
async fn sqlite_browse_pool(config: &ConnConfig) -> Result<sqlx::SqlitePool, String> {
    sqlite::browse_pool(config).await
}

// ── Tauri commands ────────────────────────────────────────────────────────────

/// UI 的选中项在 PG/Oracle 中是 schema，而不是物理数据库。
/// 仅修改本次查询的有效配置；不改保存的连接，也不改用户 SQL。
pub(crate) fn apply_selected_query_target(config: &mut ConnConfig, selected: Option<&str>) -> Result<Option<String>, String> {
    strategy::apply_selected_target(config, selected)
}

#[cfg(test)]
fn selected_pg_search_path(config: &ConnConfig) -> Result<Option<String>, String> {
    postgres::selected_search_path(config)
}

/// SHOW CREATE TRIGGER records these values as part of the trigger definition.
/// Apply them only to a detached creation session so pooled queries stay intact.
pub use mysql::MysqlStatementContext;

#[cfg(test)]
fn mysql_context_settings(context: &MysqlStatementContext) -> [(&'static str, &str); 3] {
    mysql::context_settings(context)
}

/// Read just the CREATE header; the body may use mode-specific string syntax.
/// Keep quoted account names opaque and never rebuild the original SQL.
#[cfg(test)]
fn encode_mysql_statement(sql: &str, context: &MysqlStatementContext) -> Result<Vec<u8>, String> {
    mysql::encode_statement(sql, context)
}

fn validate_mysql_statement_context(kind: &ConnType, sql: &str, context: &MysqlStatementContext) -> Result<(), String> {
    mysql::validate_statement_context(kind, sql, context)
}

#[tauri::command]
pub async fn execute_query(
    id: String,
    sql: String,
    database: Option<String>,   // 查询页选中的 schema/库：按引擎应用，保留 PG/Oracle 物理服务
    row_limit: Option<u64>,     // 前端行数上限（None = 全量，Some(n) = 追加 LIMIT n）
    cancel_token: Option<String>, // 查询取消令牌：独立 IPC 参数，不写入 SQL 文本
    mysql_context: Option<MysqlStatementContext>,
    mysql_context_validate_only: Option<bool>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
    ss_pool: State<'_, SsPool>,
) -> Result<QueryResult, String> {
    execute_query_inner(
        id, sql, database, row_limit, cancel_token, mysql_context,
        mysql_context_validate_only, storage, duck_pool, registry, ss_pool, None,
    ).await
}

async fn execute_query_inner(
    id: String,
    sql: String,
    database: Option<String>,
    row_limit: Option<u64>,
    cancel_token: Option<String>,
    mysql_context: Option<MysqlStatementContext>,
    mysql_context_validate_only: Option<bool>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
    ss_pool: State<'_, SsPool>,
    mut rows_sink: Option<&mut QueryRowSink>,
) -> Result<QueryResult, String> {
    let (mut config, password) = load_conn(&id, &storage)?;
    validate_cancel_token(cancel_token.as_deref())?;
    // 集中只读护栏（fail-closed）：只读连接拒绝非查询语句。覆盖所有引擎——
    // MySQL/DuckDB/SQLServer/ClickHouse 的单独路径此前没有引擎级只读，这里统一兜底。
    // 引擎级只读（PG/SQLite session、MySQL session、DuckDB access_mode）作为更精确的第二重保障。
    if config.read_only == Some(true) && !is_read_only_safe_stmt(&sql, &config.conn_type) {
        return Err("该连接为只读模式，已拒绝写操作".to_string());
    }
    if let Some(context) = mysql_context.as_ref() {
        validate_mysql_statement_context(&config.conn_type, &sql, context)?;
    }
    let selected_schema = apply_selected_query_target(&mut config, database.as_deref())?;

    if mysql_context.is_some() || mysql_context_validate_only == Some(true) {
        if mysql_context.is_some() && mysql_context_validate_only != Some(true) {
            drop(storage);
        }
        return mysql::execute_context_request(
            &config,
            password.as_deref(),
            &sql,
            cancel_token,
            mysql_context,
            mysql_context_validate_only,
            rows_sink.take(),
        ).await;
    }

    let (effective_sql, limit_applied) = apply_query_row_limit(&sql, row_limit, &config.conn_type);
    if config.conn_type == ConnType::SqlServer {
        let mut r = if let Some(sink) = rows_sink.as_deref_mut() {
            super::sqlserver::dispatch_ss_query_with_sink(&id, &config, &effective_sql, &ss_pool, sink).await?
        } else {
            dispatch_ss_query(&id, &config, &effective_sql, &ss_pool).await?
        };
        r.truncated = limit_applied;
        return Ok(r);
    }
    if config.conn_type == ConnType::Oracle {
        let mut r = if let Some(sink) = rows_sink.as_deref_mut() {
            super::oracle::execute_query_in_schema_stream(config, effective_sql, password, &*registry, selected_schema, sink).await?
        } else {
            super::oracle::execute_query_in_schema_impl(config, effective_sql, password, &*registry, selected_schema).await?
        };
        r.truncated = limit_applied;
        return Ok(r);
    }

    if config.conn_type == ConnType::Duckdb {
        let mut r = if let Some(sink) = rows_sink.as_deref_mut() {
            super::duckdb::dispatch_duck_query_with_target_and_sink(&id, &config, &effective_sql, &duck_pool, &registry, cancel_token.as_deref(), selected_schema.as_deref(), sink).await?
        } else {
            dispatch_duck_query_with_target(&id, &config, &effective_sql, &duck_pool, &registry, cancel_token.as_deref(), selected_schema.as_deref()).await?
        };
        r.truncated = limit_applied;
        return Ok(r);
    }
    drop(storage);
    let mut r = if let Some(sink) = rows_sink.as_deref_mut() {
        strategy::execute_with_sink(&config, password.as_deref(), &effective_sql, cancel_token.as_deref(), sink).await?
    } else {
        dispatch_query(&config, password.as_deref(), &effective_sql, cancel_token.as_deref()).await?
    };
    r.truncated = limit_applied;
    Ok(r)
}

const QUERY_ROW_CHANNEL_BATCH_ROWS: usize = 256;
const QUERY_ROW_CHANNEL_TARGET_BYTES: usize = 1024 * 1024;

#[derive(Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueryRowsChunk {
    rows: Vec<Vec<Option<String>>>,
    done: bool,
    stream_id: String,
    sequence: u64,
}

type QueryRowAckKey = (String, u64);

enum QueryRowAckSender {
    Async(tokio::sync::oneshot::Sender<()>),
    Blocking(std::sync::mpsc::SyncSender<()>),
}

fn query_row_acknowledgements() -> &'static std::sync::Mutex<std::collections::HashMap<QueryRowAckKey, QueryRowAckSender>> {
    static ACKS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<QueryRowAckKey, QueryRowAckSender>>> = std::sync::OnceLock::new();
    ACKS.get_or_init(Default::default)
}

#[tauri::command]
pub fn ack_query_rows(stream_id: String, sequence: u64) {
    let key = (stream_id, sequence);
    let sender = query_row_acknowledgements().lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
    match sender {
        Some(QueryRowAckSender::Async(sender)) => { let _ = sender.send(()); }
        Some(QueryRowAckSender::Blocking(sender)) => { let _ = sender.send(()); }
        None => {}
    }
}

struct QueryRowStream {
    id: String,
    next_sequence: std::sync::atomic::AtomicU64,
}

impl Drop for QueryRowStream {
    fn drop(&mut self) {
        query_row_acknowledgements().lock().unwrap_or_else(|e| e.into_inner())
            .retain(|(stream_id, _), _| stream_id != &self.id);
    }
}

pub(crate) struct QueryRowSink {
    channel: Channel<QueryRowsChunk>,
    stream: std::sync::Arc<QueryRowStream>,
    batch: Vec<Vec<Option<String>>>,
    batch_bytes: usize,
    rows_sent: u64,
}

impl QueryRowSink {
    pub(crate) fn new(channel: Channel<QueryRowsChunk>) -> Self {
        Self {
            channel,
            stream: std::sync::Arc::new(QueryRowStream {
                id: uuid::Uuid::new_v4().simple().to_string(),
                next_sequence: std::sync::atomic::AtomicU64::new(0),
            }),
            batch: Vec::with_capacity(QUERY_ROW_CHANNEL_BATCH_ROWS),
            batch_bytes: 0,
            rows_sent: 0,
        }
    }

    pub(crate) async fn push(&mut self, row: Vec<Option<String>>) -> Result<(), String> {
        let row_bytes = row.iter().flatten().fold(0usize, |size, value| {
            size.saturating_add(value.len()).saturating_add(24)
        });
        if !self.batch.is_empty()
            && (self.batch.len() >= QUERY_ROW_CHANNEL_BATCH_ROWS
                || self.batch_bytes.saturating_add(row_bytes) > QUERY_ROW_CHANNEL_TARGET_BYTES)
        {
            self.flush(false).await?;
        }
        self.batch_bytes = self.batch_bytes.saturating_add(row_bytes);
        self.batch.push(row);
        self.rows_sent = self.rows_sent.saturating_add(1);
        Ok(())
    }

    pub(crate) fn push_blocking(&mut self, row: Vec<Option<String>>) -> Result<(), String> {
        let row_bytes = row.iter().flatten().fold(0usize, |size, value| {
            size.saturating_add(value.len()).saturating_add(24)
        });
        if !self.batch.is_empty()
            && (self.batch.len() >= QUERY_ROW_CHANNEL_BATCH_ROWS
                || self.batch_bytes.saturating_add(row_bytes) > QUERY_ROW_CHANNEL_TARGET_BYTES)
        {
            self.flush_blocking(false)?;
        }
        self.batch_bytes = self.batch_bytes.saturating_add(row_bytes);
        self.batch.push(row);
        self.rows_sent = self.rows_sent.saturating_add(1);
        Ok(())
    }

    pub(crate) fn rows_sent(&self) -> u64 { self.rows_sent }

    pub(crate) fn worker(&self) -> Self {
        Self {
            channel: self.channel.clone(),
            stream: self.stream.clone(),
            batch: Vec::with_capacity(QUERY_ROW_CHANNEL_BATCH_ROWS),
            batch_bytes: 0,
            rows_sent: 0,
        }
    }

    fn take_chunk(&mut self, done: bool) -> QueryRowsChunk {
        let rows = std::mem::replace(&mut self.batch, Vec::with_capacity(QUERY_ROW_CHANNEL_BATCH_ROWS));
        self.batch_bytes = 0;
        let sequence = self.stream.next_sequence.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        QueryRowsChunk { rows, done, stream_id: self.stream.id.clone(), sequence }
    }

    async fn flush(&mut self, done: bool) -> Result<(), String> {
        let chunk = self.take_chunk(done);
        if done {
            return self.channel.send(chunk).map_err(|e| format!("发送查询结果失败: {e}"));
        }
        let key = (chunk.stream_id.clone(), chunk.sequence);
        let (sender, receiver) = tokio::sync::oneshot::channel();
        query_row_acknowledgements().lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone(), QueryRowAckSender::Async(sender));
        if let Err(error) = self.channel.send(chunk) {
            query_row_acknowledgements().lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
            return Err(format!("发送查询结果失败: {error}"));
        }
        receiver.await.map_err(|_| "查询结果接收端已关闭".to_string())
    }

    fn flush_blocking(&mut self, done: bool) -> Result<(), String> {
        let chunk = self.take_chunk(done);
        if done {
            return self.channel.send(chunk).map_err(|e| format!("发送查询结果失败: {e}"));
        }
        let key = (chunk.stream_id.clone(), chunk.sequence);
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        query_row_acknowledgements().lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone(), QueryRowAckSender::Blocking(sender));
        if let Err(error) = self.channel.send(chunk) {
            query_row_acknowledgements().lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
            return Err(format!("发送查询结果失败: {error}"));
        }
        receiver.recv().map_err(|_| "查询结果接收端已关闭".to_string())
    }

    pub(crate) async fn finish(mut self) -> Result<(), String> {
        self.flush(true).await
    }

    pub(crate) fn flush_pending_blocking(&mut self) -> Result<(), String> {
        if self.batch.is_empty() { return Ok(()); }
        self.flush_blocking(false)
    }
}

pub(crate) async fn push_materialized_rows(result: &mut QueryResult, sink: &mut QueryRowSink) -> Result<(), String> {
    for row in std::mem::take(&mut result.rows) { sink.push(row).await?; }
    Ok(())
}

#[tauri::command]
pub async fn execute_query_stream(
    id: String,
    sql: String,
    database: Option<String>,
    row_limit: Option<u64>,
    cancel_token: Option<String>,
    mysql_context: Option<MysqlStatementContext>,
    mysql_context_validate_only: Option<bool>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
    ss_pool: State<'_, SsPool>,
    rows_channel: Channel<QueryRowsChunk>,
) -> Result<QueryResult, String> {
    let mut sink = QueryRowSink::new(rows_channel);
    let result = execute_query_inner(
        id,
        sql,
        database,
        row_limit,
        cancel_token,
        mysql_context,
        mysql_context_validate_only,
        storage,
        duck_pool,
        registry,
        ss_pool,
        Some(&mut sink),
    ).await?;
    sink.finish().await?;
    Ok(result)
}

#[tauri::command]
pub async fn list_schemas(
    id: String,
    storage: State<'_, StorageState>,
    attach_map: State<'_, SqliteAttachMap>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
    ss_pool: State<'_, SsPool>,
    redis_pool: State<'_, super::redis::RedisPool>,
    mongo_pool: State<'_, super::mongo::MongoPool>,
) -> Result<Vec<String>, String> {
    let (config, password) = load_conn(&id, &storage)?;
    if config.conn_type == ConnType::Duckdb {
        return dispatch_duck_schemas(&id, &config, &duck_pool, &registry).await;
    }
    if config.conn_type == ConnType::SqlServer {
        return dispatch_ss_schemas(&id, &config, &ss_pool).await;
    }
    if config.conn_type == ConnType::Oracle {
        return super::oracle::list_schemas_impl(config, password, &*registry).await;
    }
    // Redis / MongoDB：用各自的连接池列出逻辑库（资产树「自动获取数据库列表」）
    if config.conn_type == ConnType::Redis {
        return super::redis::list_db_schemas(&id, &redis_pool, &storage).await;
    }
    if config.conn_type == ConnType::Mongodb {
        return super::mongo::list_db_schemas(&id, &mongo_pool, &config, password.as_deref()).await;
    }
    let attaches = attach_map.lock().unwrap().get(&id).cloned().unwrap_or_default();
    drop(storage);
    drop(attach_map);
    if matches!(config.conn_type, ConnType::Sqlite) {
        let mut schemas = vec!["main".to_string()];
        schemas.extend(attaches.into_iter().map(|(alias, _)| alias));
        Ok(schemas)
    } else {
        dispatch_schemas(&config, password.as_deref()).await
    }
}

/// SQL Server 专属：列出某数据库内的 SS-level Schema（dbo/HumanResources 等）
#[tauri::command]
pub async fn list_ss_db_schemas(
    id: String,
    database: String,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
) -> Result<Vec<String>, String> {
    let (config, _) = load_conn(&id, &storage)?;
    dispatch_ss_db_schemas(&id, &config, &database, &ss_pool).await
}

/// SQL Server 专属：列出 database.ss_schema 下的表和视图
#[tauri::command]
pub async fn list_ss_schema_tables(
    id: String,
    database: String,
    ss_schema: String,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
) -> Result<Vec<crate::models::TableInfo>, String> {
    let (config, _) = load_conn(&id, &storage)?;
    dispatch_ss_schema_tables(&id, &config, &database, &ss_schema, &ss_pool).await
}

#[tauri::command]
pub async fn list_tables(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
    attach_map: State<'_, SqliteAttachMap>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
    ss_pool: State<'_, SsPool>,
) -> Result<Vec<TableInfo>, String> {
    let (config, password) = load_conn(&id, &storage)?;
    if !schema.is_empty() {
        if config.conn_type == ConnType::Duckdb {
            if let Some((catalog, duck_schema)) = schema.split_once('\u{1f}') {
                validate_ident(catalog)?;
                validate_ident(duck_schema)?;
            } else { validate_ident(&schema)?; }
        } else { validate_ident(&schema)?; }
    }
    if config.conn_type == ConnType::Duckdb {
        return dispatch_duck_tables(&id, &config, &schema, &duck_pool, &registry).await;
    }
    if config.conn_type == ConnType::SqlServer {
        return dispatch_ss_tables(&id, &config, &schema, &ss_pool).await;
    }
    if config.conn_type == ConnType::Oracle {
        return super::oracle::list_tables_impl(config, schema, password, &*registry).await;
    }
    let attaches = attach_map.lock().unwrap().get(&id).cloned().unwrap_or_default();
    drop(storage);
    drop(attach_map);
    if matches!(config.conn_type, ConnType::Sqlite) {
        if let Some(tables) = sqlite::tables_for_schema(&config, &schema, &attaches).await? {
            return Ok(tables);
        }
    }
    dispatch_tables(&config, password.as_deref(), &schema).await
}

#[tauri::command]
pub async fn table_columns(
    id: String,
    schema: String,
    table: String,
    ss_schema: Option<String>,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<Vec<ColumnInfo>, String> {
    let (config, password) = load_conn(&id, &storage)?;
    drop(storage);
    strategy::table_columns(&id, &config, password.as_deref(), &schema, &table,
        ss_schema.as_deref(), &ss_pool, &duck_pool, &registry).await
}

/// 一次性拉取整个 schema 的「表名 → 列名」映射，供 SQL 编辑器智能补全用。
/// 用单条 information_schema/系统表查询，替代前端「逐表 N 次往返」（远程库可省几十次 RTT）。
/// 仅 MySQL 系 / PG 系 / SQLite 走此快路径；其它方言返回 Err，由前端回退逐表加载。
#[tauri::command]
pub async fn schema_columns(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
    if !schema.is_empty() { validate_ident(&schema)?; }
    let (config, password) = load_conn(&id, &storage)?;
    drop(storage);
    strategy::schema_columns(&id, &config, password.as_deref(), &schema, &ss_pool, &registry).await
}

// ── 表元数据（SchemaBrowser 用）────────────────────────────────────────────

#[derive(serde::Serialize)]
pub struct TableMetaInfo {
    pub name: String,
    pub comment: String,
    #[serde(rename = "rowCount")]      pub row_count: i64,
    #[serde(rename = "dataLength")]    pub data_length: i64,
    #[serde(rename = "indexLength")]   pub index_length: i64,
    #[serde(rename = "autoIncrement")] pub auto_increment: Option<i64>,
    pub engine: String,
    pub charset: String,
    #[serde(rename = "updatedAt")]     pub updated_at: Option<String>,
    #[serde(rename = "createdAt")]     pub created_at: Option<String>,
    #[serde(rename = "tableType")]     pub table_type: String,
}

#[tauri::command]
pub async fn list_tables_meta(
    id: String,
    schema: String,
    ss_schema: Option<String>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
    ss_pool: State<'_, SsPool>,
) -> Result<Vec<TableMetaInfo>, String> {
    let (config, password) = load_conn(&id, &storage)?;
    if !schema.is_empty() {
        if config.conn_type == ConnType::Duckdb {
            if let Some((catalog, duck_schema)) = schema.split_once('\u{1f}') {
                validate_ident(catalog)?;
                validate_ident(duck_schema)?;
            } else { validate_ident(&schema)?; }
        } else { validate_ident(&schema)?; }
    }
    drop(storage);
    strategy::table_metadata(&id, &config, password.as_deref(), &schema,
        ss_schema.as_deref(), &duck_pool, &registry, &ss_pool).await
}

// ── 例程 & DDL ───────────────────────────────────────────────────────────────

// RoutineInfo 已移至 models.rs（避免与 sqlserver/mod.rs 的循环依赖）
pub use crate::models::RoutineInfo;

#[tauri::command]
pub async fn list_routines(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<Vec<RoutineInfo>, String> {
    if !schema.is_empty() { validate_ident(&schema)?; }
    let (config, password) = load_conn(&id, &storage)?;
    drop(storage);
    strategy::list_routines(&id, &config, password.as_deref(), &schema, &ss_pool, &registry).await
}

// ── SQLite 对象列表（S1.1：索引 + 触发器）─────────────────────────────────────

#[derive(serde::Serialize)]
pub struct SqliteExtraObject {
    pub name:     String,
    pub tbl_name: String,
}

#[derive(serde::Serialize)]
pub struct SqliteExtraObjects {
    pub indexes:  Vec<SqliteExtraObject>,
    pub triggers: Vec<SqliteExtraObject>,
}

#[tauri::command]
pub async fn sqlite_list_objects(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<SqliteExtraObjects, String> {
    let (config, _) = load_conn(&id, &storage)?;
    drop(storage);
    if !matches!(config.conn_type, ConnType::Sqlite) {
        return Err("仅 SQLite 连接支持此操作".into());
    }
    sqlite::list_objects(&config).await
}

// ── SQLite 表标志（S1.2：STRICT / WITHOUT ROWID）─────────────────────────────

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SqliteTableFlags {
    pub is_strict:        bool,
    pub is_without_rowid: bool,
}

#[tauri::command]
pub async fn sqlite_table_flags(
    id: String,
    table: String,
    storage: State<'_, StorageState>,
) -> Result<SqliteTableFlags, String> {
    let (config, _) = load_conn(&id, &storage)?;
    drop(storage);
    if !matches!(config.conn_type, ConnType::Sqlite) {
        return Err("仅 SQLite 连接支持此命令".into());
    }
    validate_ident(&table)?;
    sqlite::table_flags(&config, &table).await
}

#[tauri::command]
pub async fn get_table_ddl(
    id: String,
    schema: String,
    table: String,
    ss_schema: Option<String>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
    ss_pool: State<'_, SsPool>,
) -> Result<String, String> {
    validate_ident(&table)?;
    let (config, password) = load_conn(&id, &storage)?;
    if !schema.is_empty() {
        if config.conn_type == ConnType::Duckdb {
            if let Some((catalog, duck_schema)) = schema.split_once('\u{1f}') {
                validate_ident(catalog)?;
                validate_ident(duck_schema)?;
            } else { validate_ident(&schema)?; }
        } else { validate_ident(&schema)?; }
    }
    drop(storage);
    strategy::table_ddl(&id, &config, password.as_deref(), &schema, &table,
        ss_schema.as_deref(), &duck_pool, &registry, &ss_pool).await
}

/// 按方言取「函数 / 存储过程」定义脚本。kind: "function" | "procedure"。
#[tauri::command]
pub async fn get_mysql_archive_object_sql(
    id: String, schema: String, name: String, kind: String,
    storage: State<'_, StorageState>,
) -> Result<String,String> {
    validate_ident(&name)?;
    if !schema.is_empty() { validate_ident(&schema)?; }
    let (config,password)=load_conn(&id,&storage)?;
    if !matches!(config.conn_type,ConnType::Mysql|ConnType::Mariadb|ConnType::Tidb|ConnType::OceanBase) { return Err("此归档上下文仅支持 MySQL 系".into()); }
    let (mut conn,_tunnel)=mysql_connect(&config,password.as_deref()).await?;
    mysql_archive_object_sql(&mut conn,&schema,&name,&kind).await
}

async fn mysql_archive_object_sql(conn: &mut sqlx::mysql::MySqlConnection,schema:&str,name:&str,kind:&str) -> Result<String,String> {
    mysql::archive_object_sql(conn, schema, name, kind).await
}

/// MySQL=SHOW CREATE，PG=pg_get_functiondef，SQL Server=OBJECT_DEFINITION，Oracle=ALL_SOURCE。
#[tauri::command]
pub async fn get_routine_ddl(
    id: String,
    schema: String,
    name: String,
    kind: String,
    storage: State<'_, StorageState>,
    registry: State<'_, DriverRegistry>,
    ss_pool: State<'_, SsPool>,
) -> Result<String, String> {
    validate_ident(&name)?;
    if !schema.is_empty() { validate_ident(&schema)?; }
    let (config, password) = load_conn(&id, &storage)?;
    drop(storage);
    strategy::routine_ddl(&id, config, password, &schema, &name, &kind, &registry, &ss_pool).await
}

// ── 单元格行内编辑 ────────────────────────────────────────────────────────────

/// 标识符校验：拦截控制字符与超长；引用转义由各方言 quote 函数负责
fn validate_ident(s: &str) -> Result<(), String> {
    if s.is_empty() || s.len() > 128 || s.chars().any(|c| c.is_control()) {
        return Err("非法标识符".to_string());
    }
    Ok(())
}

#[cfg(test)]
fn q_mysql(s: &str) -> String { mysql::quote_ident(s) }
#[cfg(test)]
fn mysql_use_database_sql(database: &str) -> String { mysql::use_database_sql(database) }
#[cfg(test)]
fn q_dq(s: &str) -> String { sql_ident::quote_double(s) }

/// 更新单个单元格：参数绑定防注入；事务内校验影响行数 == 1，否则回滚
#[tauri::command]
pub async fn update_cell(
    id: String,
    schema: String,
    table: String,
    ss_schema: Option<String>,
    column: String,
    new_value: Option<String>,
    pk_columns: Vec<String>,
    pk_values: Vec<Option<String>>,
    expected_values: Option<Vec<Option<String>>>,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<(), String> {
    if pk_columns.is_empty() || pk_columns.len() != pk_values.len() {
        return Err("主键信息无效，无法定位行".to_string());
    }
    validate_ident(&table)?;
    validate_ident(&column)?;
    if !schema.is_empty() { validate_ident(&schema)?; }
    for c in &pk_columns { validate_ident(c)?; }

    let (config, password) = load_conn(&id, &storage)?;
    drop(storage);
    // 只读护栏（fail-closed）：行内编辑不走 execute_query，须在此单独拦截，否则只读连接仍可改数。
    if config.read_only == Some(true) {
        return Err("该连接为只读模式，已拒绝写操作".to_string());
    }
    let expected=expected_values.ok_or("缺少原始值并发校验基线，请刷新结果后重试")?;
    if expected.len()!=1{return Err("原始值基线数量无效".into());}
    strategy::inline_edit(&id, &config, password.as_deref(), &schema, &table, &column,
        new_value, &pk_columns, &pk_values, &expected[0], ss_schema.as_deref(), &ss_pool, &registry).await
}

/// Caller owns transaction/locks; the SELECT holds metadata stable until its boundary.
pub(crate) async fn mysql_require_atomic_table(
    conn: &mut sqlx::mysql::MySqlConnection, schema: &str, table: &str,
) -> Result<(), String> {
    mysql::require_atomic_table(conn, schema, table).await
}

pub(crate) fn validate_mysql_inline_edit(engine: Option<&str>, kind: &str) -> Result<(), String> {
    mysql::validate_inline_edit(engine, kind)
}

fn update_rollback_error<E: std::fmt::Display>(reason: &str, rollback: Result<(), E>) -> String {
    match rollback {
        Ok(()) => format!("{reason}；已回滚"),
        Err(e) => format!("{reason}；回滚未确认: {e}；请核查数据库，勿重复写入"),
    }
}

#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CellRowUpdate {
    columns: Vec<String>,
    values: Vec<Option<String>>,
    pk_columns: Vec<String>,
    pk_values: Vec<Option<String>>,
    #[serde(default)]
    expected_values: Option<Vec<Option<String>>>,
}

#[tauri::command]
pub async fn update_cells(id: String, schema: String, table: String, changes: Vec<CellRowUpdate>, storage: State<'_, StorageState>) -> Result<(), String> {
    validate_ident(&table)?;
    if !schema.is_empty() { validate_ident(&schema)?; }
    if changes.is_empty() || changes.len() > 10000 { return Err("批量修改行数必须介于 1 和 10000".into()); }
    for change in &changes {
        if change.columns.is_empty() || change.columns.len() != change.values.len() || change.pk_columns.is_empty() || change.pk_columns.len() != change.pk_values.len() {
            return Err("批量修改字段或定位信息无效，未执行任何修改".into());
        }
        validate_update_baseline(change)?;
        let mut seen = std::collections::HashSet::new();
        for c in &change.columns { validate_ident(c)?; if !seen.insert(c) { return Err("同一行包含重复修改字段，未执行任何修改".into()); } }
        for c in &change.pk_columns { validate_ident(c)?; }
    }
    if changes.len() > 1 && changes.iter().any(|change| change.columns.iter().any(|c| change.pk_columns.contains(c))) {
        return Err("多行修改同时改变定位字段，可能重定向后续记录；请先单独保存该行，暂存变更已保留".into());
    }
    let (config, password) = load_conn(&id, &storage)?;
    drop(storage);
    if config.read_only == Some(true) { return Err("该连接为只读模式，已拒绝写操作".into()); }
    strategy::bulk_edit(&config, password.as_deref(), &schema, &table, &changes).await
}

#[cfg(test)]
#[path = "optimistic_update_tests.rs"]
mod optimistic_update_tests;
#[cfg(test)]
#[path = "commit_disconnect_tests.rs"]
pub(crate) mod commit_disconnect_tests;
#[cfg(test)]
#[path = "query/strategy_tests.rs"]
mod strategy_tests;

fn validate_update_baseline(change:&CellRowUpdate)->Result<&[Option<String>],String>{
    change.expected_values.as_deref().filter(|values|values.len()==change.columns.len()).ok_or_else(||"缺少原始值并发校验基线或数量无效，请刷新后重试".into())
}
fn update_conflict()->String{"记录已被其他会话修改或原始值无法精确核验，未覆盖新值；请刷新后重新编辑".into()}

#[cfg(test)]
fn cell_update_sql(target: &str, change: &CellRowUpdate, mysql: bool, pg_types: Option<&[String]>) -> (String, String) {
    updates::cell_update_sql(target, change, mysql, pg_types)
}

#[cfg(test)]
async fn mysql_update_cells(config: &ConnConfig, password: Option<&str>, schema: &str, table: &str, changes: &[CellRowUpdate]) -> Result<(), String> {
    mysql::update_cells(config, password, schema, table, changes).await
}

#[cfg(test)]
async fn pg_update_cells(config: &ConnConfig, password: Option<&str>, schema: &str, table: &str, changes: &[CellRowUpdate]) -> Result<(), String> {
    postgres::update_cells(config, password, schema, table, changes).await
}

#[cfg(test)]
async fn sqlite_update_cells(url: &str, table: &str, changes: &[CellRowUpdate]) -> Result<(), String> {
    sqlite::update_cells(url, table, changes).await
}

#[cfg(test)]
async fn mysql_update_cell(
    config: &ConnConfig, password: Option<&str>,
    schema: &str, table: &str, column: &str,
    new_value: Option<String>, pk_columns: &[String], pk_values: &[Option<String>],
) -> Result<(), String> {
    mysql::update_cell(config, password, schema, table, column, new_value, pk_columns, pk_values).await
}

#[cfg(test)]
async fn sqlite_update_cell(
    url: &str, table: &str, column: &str,
    new_value: Option<String>, pk_columns: &[String], pk_values: &[Option<String>],
) -> Result<(), String> {
    sqlite::update_cell(url, table, column, new_value, pk_columns, pk_values).await
}

fn update_count_err(n: u64) -> String {
    if n == 0 {
        "未找到匹配行（或值未变化）".to_string()
    } else {
        format!("预期影响 1 行，实际影响 {n} 行")
    }
}

// ── helpers ───────────────────────────────────────────────────────────────────

fn load_conn(
    id: &str,
    storage: &State<'_, StorageState>,
) -> Result<(ConnConfig, Option<String>), String> {
    let configs = storage.lock().unwrap().load()?;
    let config = configs
        .into_iter()
        .find(|c| c.id == id)
        .ok_or_else(|| format!("连接不存在: {id}"))?;
    let password = crate::keychain::get_password(id)?;
    Ok((config, password))
}

/// 去掉 SQL 开头的注释（块注释 /* ... */ 与行注释 -- ...）和空白，便于按首关键字判断语句类型。
pub(crate) fn strip_leading_comments(sql: &str) -> &str {
    let mut s = sql.trim_start();
    loop {
        if let Some(rest) = s.strip_prefix("/*") {
            match rest.find("*/") {
                Some(end) => { s = rest[end + 2..].trim_start(); continue; }
                None => break, // 注释未闭合，放弃剥离
            }
        }
        if s.starts_with("--") {
            match s.find('\n') {
                Some(nl) => { s = s[nl + 1..].trim_start(); continue; }
                None => break,
            }
        }
        break;
    }
    s
}

/// 整词扫描写/DDL 关键字——仅用于「无引擎级只读」的引擎(SQLServer/ClickHouse)在只读模式下兜底，
/// 防 WITH/EXPLAIN 前缀夹带 DML。只读连接上偶有误拦合法读属可接受(fail-closed)。
fn contains_write_keyword(sql: &str) -> bool {
    const KW: &[&str] = &["INSERT","UPDATE","DELETE","MERGE","DROP","CREATE","ALTER",
        "TRUNCATE","GRANT","REVOKE","REPLACE","CALL","EXEC","EXECUTE","INTO"];
    let up = strip_leading_comments(sql).to_uppercase();
    up.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|tok| KW.contains(&tok))
}

pub(crate) fn is_read_only_safe_stmt(sql: &str, kind: &ConnType) -> bool {
    if !is_query_stmt(sql) { return false; }
    let needs_app_guard = matches!(kind, ConnType::SqlServer | ConnType::ClickHouse | ConnType::Duckdb | ConnType::Oracle);
    !needs_app_guard || !contains_write_keyword(sql)
}

/// Decode one driver row at a time without imposing an application row or byte limit.
pub(crate) async fn collect_query_rows<S, R, F>(mut stream: S, mut decode: F)
    -> Result<(Vec<String>, Vec<Vec<Option<String>>>), String>
where
    S: futures::Stream<Item = Result<R, sqlx::Error>> + Unpin,
    R: sqlx::Row,
    F: FnMut(&R, usize) -> Option<String>,
{
    collect_query_rows_with_sink(&mut stream, &mut decode, None).await
}

pub(crate) async fn collect_query_rows_with_sink<S, R, F>(mut stream: S, mut decode: F, mut rows_sink: Option<&mut QueryRowSink>)
    -> Result<(Vec<String>, Vec<Vec<Option<String>>>), String>
where
    S: futures::Stream<Item = Result<R, sqlx::Error>> + Unpin,
    R: sqlx::Row,
    F: FnMut(&R, usize) -> Option<String>,
{
    use futures::TryStreamExt;
    use sqlx::Column;
    let mut columns = Vec::new();
    let mut rows = Vec::new();
    while let Some(row) = stream.try_next().await.map_err(|e| format!("读取查询结果失败: {e}"))? {
        if columns.is_empty() { columns = row.columns().iter().map(|c| c.name().to_string()).collect(); }
        let mut decoded = Vec::new();
        for i in 0..row.columns().len() {
            let cell = decode(&row, i);
            decoded.push(cell);
        }
        if let Some(sink) = rows_sink.as_deref_mut() { sink.push(decoded).await?; }
        else { rows.push(decoded); }
    }
    Ok((columns, rows))
}

// ── dispatch ──────────────────────────────────────────────────────────────────

pub(crate) async fn dispatch_query(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
    cancel_token: Option<&str>,
) -> Result<QueryResult, String> {
    strategy::execute(config, password, sql, cancel_token).await
}

async fn dispatch_schemas(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<Vec<String>, String> {
    strategy::schemas(config, password).await
}

async fn dispatch_tables(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<TableInfo>, String> {
    strategy::tables(config, password, schema).await
}

// ── URL builders ──────────────────────────────────────────────────────────────

pub fn sqlite_url(config: &ConnConfig) -> Result<String, String> {
    sqlite::url(config)
}

/// 建立 SQLite 连接，应用 busy_timeout / foreign_keys / query_only
#[cfg(test)]
async fn sqlite_open(config: &ConnConfig) -> Result<sqlx::sqlite::SqliteConnection, String> {
    sqlite::open(config).await
}

// ── MySQL ─────────────────────────────────────────────────────────────────────

/// Commands that MySQL does not support via the prepared-statement protocol.
/// These must be sent as raw text queries.
pub(crate) fn needs_text_protocol(sql: &str) -> bool {
    mysql::needs_text_protocol(sql)
}

/// Split a MySQL session-state script without splitting semicolons inside
/// strings or comments. This is intentionally limited to scripts containing
/// user variables / PREPARE; routine bodies use the single raw_sql path below.
#[cfg(test)]
fn split_mysql_session_script(sql: &str) -> Vec<String> {
    mysql::split_session_script(sql)
}

#[cfg(test)]
fn has_mysql_user_variable(sql: &str) -> bool {
    mysql::has_user_variable(sql)
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn streamed_query_rows_preserve_every_row_in_bounded_chunks() {
        use std::sync::{Arc, Mutex};

        let received = Arc::new(Mutex::new(Vec::<super::QueryRowsChunk>::new()));
        let sink = Arc::clone(&received);
        let channel = tauri::ipc::Channel::new(move |body| {
            let json = match body {
                tauri::ipc::InvokeResponseBody::Json(json) => json,
                tauri::ipc::InvokeResponseBody::Raw(_) => unreachable!(),
            };
            let chunk: super::QueryRowsChunk = serde_json::from_str(&json)?;
            super::ack_query_rows(chunk.stream_id.clone(), chunk.sequence);
            sink.lock().unwrap().push(chunk);
            Ok(())
        });
        let rows = (0..600).map(|index| vec![Some(index.to_string())]).collect::<Vec<_>>();
        let mut sink = super::QueryRowSink::new(channel);
        for row in rows { sink.push(row).await.unwrap(); }
        sink.finish().await.unwrap();
        let chunks = received.lock().unwrap();
        assert_eq!(chunks.iter().map(|chunk| chunk.rows.len()).collect::<Vec<_>>(), [256, 256, 88]);
        assert_eq!(chunks.iter().map(|chunk| chunk.done).collect::<Vec<_>>(), [false, false, true]);
        let values = chunks.iter().flat_map(|chunk| &chunk.rows)
            .map(|row| row[0].as_deref().unwrap().parse::<usize>().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(values, (0..600).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn result_stream_waits_for_consumer_ack_before_sending_the_next_chunk() {
        let (sent, mut received) = tokio::sync::mpsc::unbounded_channel();
        let channel = tauri::ipc::Channel::new(move |body| {
            let json = match body {
                tauri::ipc::InvokeResponseBody::Json(json) => json,
                tauri::ipc::InvokeResponseBody::Raw(_) => unreachable!(),
            };
            sent.send(serde_json::from_str::<serde_json::Value>(&json).unwrap()).unwrap();
            Ok(())
        });
        let mut sink = super::QueryRowSink::new(channel);
        let stream_id = sink.stream.id.clone();
        let producer = tokio::spawn(async move {
            for index in 0..257 {
                sink.push(vec![Some(index.to_string())]).await.unwrap();
            }
            sink.finish().await.unwrap();
        });

        let first = received.recv().await.unwrap();
        assert_eq!(first["rows"].as_array().unwrap().len(), 256);
        assert!(!producer.is_finished());
        assert!(tokio::time::timeout(std::time::Duration::from_millis(25), received.recv()).await.is_err());

        super::ack_query_rows(stream_id, first["sequence"].as_u64().unwrap());
        let final_chunk = received.recv().await.unwrap();
        assert_eq!(final_chunk["rows"].as_array().unwrap().len(), 1);
        assert_eq!(final_chunk["done"], true);
        producer.await.unwrap();
    }

    fn trigger_context() -> super::MysqlStatementContext {
        serde_json::from_value(serde_json::json!({
            "sqlMode": "ANSI_QUOTES,NO_BACKSLASH_ESCAPES",
            "characterSetClient": "utf8mb4",
            "collationConnection": "utf8mb4_unicode_ci"
        })).unwrap()
    }

    #[test]
    fn mysql_trigger_context_rejects_other_engines_and_non_trigger_statements() {
        use crate::models::ConnType;
        let context = trigger_context();
        let trigger = "CREATE TRIGGER audit BEFORE INSERT ON items FOR EACH ROW SET @seen = 1";
        for kind in [ConnType::Mysql, ConnType::Mariadb, ConnType::Tidb, ConnType::OceanBase] {
            assert!(super::validate_mysql_statement_context(&kind, trigger, &context).is_ok());
        }
        assert!(super::validate_mysql_statement_context(&ConnType::Postgres, trigger, &context).is_err());
        for sql in ["SELECT 'CREATE TRIGGER'", "CREATE TABLE trigger_data(id int)", "DROP TRIGGER audit", "CREATE DEFINER = 'TRIGGER'@'localhost' VIEW v AS SELECT 1", "SET @x = 1; CREATE TRIGGER audit"] {
            assert!(super::validate_mysql_statement_context(&ConnType::Mysql, sql, &context).is_err(), "accepted {sql}");
        }
        assert!(!super::is_read_only_safe_stmt(trigger, &ConnType::Mysql));
    }

    #[test]
    fn mysql_trigger_context_preserves_definer_body_and_user_variables() {
        let context = trigger_context();
        let sql = "/* 原定义 */ CREATE\nDEFINER = `operator`@`localhost`\nTRIGGER `audit` BEFORE INSERT ON `items` FOR EACH ROW BEGIN SET @seen = CONCAT('a;b', NEW.id); SET NEW.value = @seen; END";
        assert!(super::validate_mysql_statement_context(&crate::models::ConnType::Mysql, sql, &context).is_ok());
        assert_eq!(super::mysql_admin_statements(sql, true), vec![sql.to_string()]);
        for definer in ["CURRENT_USER", "CURRENT_USER()", "'user'@'host'", "user@localhost"] {
            let sql = format!("CREATE DEFINER={definer} TRIGGER audit BEFORE INSERT ON items FOR EACH ROW SET @x=1");
            assert!(super::validate_mysql_statement_context(&crate::models::ConnType::Mysql, &sql, &context).is_ok(), "rejected {definer}");
        }
    }

    #[test]
    fn mysql_trigger_context_encodes_original_charset_without_replacement() {
        use crate::models::ConnType;
        let mut context = trigger_context();
        let ascii = "CREATE TRIGGER audit BEFORE INSERT ON items FOR EACH ROW SET @seen='ASCII'";
        let bmp = "CREATE TRIGGER audit BEFORE INSERT ON items FOR EACH ROW SET @seen='中文é'";
        let supplementary = "CREATE TRIGGER audit BEFORE INSERT ON items FOR EACH ROW SET @seen='😀'";
        for charset in ["ascii", "unsupported_charset"] {
            context.character_set_client = charset.into();
            assert!(super::validate_mysql_statement_context(&ConnType::Mysql, ascii, &context).is_ok(), "ASCII rejected for {charset}");
            let error = super::validate_mysql_statement_context(&ConnType::Mysql, bmp, &context).unwrap_err();
            assert!(error.contains("字符集"), "{error}");
        }
        for (charset, text, expected) in [("latin1", "é", vec![0xe9]), ("gbk", "中文", vec![0xd6,0xd0,0xce,0xc4])] {
            context.character_set_client = charset.into();
            let sql = format!("CREATE TRIGGER audit BEFORE INSERT ON items FOR EACH ROW BEGIN SET @seen='{text}'; SET @second=1; END;");
            assert!(super::validate_mysql_statement_context(&ConnType::Mysql, &sql, &context).is_ok());
            let encoded = super::encode_mysql_statement(&sql, &context).unwrap();
            assert!(encoded.windows(expected.len()).any(|part| part == expected));
            assert_eq!(encoded.iter().filter(|&&byte| byte == b';').count(), 3);
            let encoding = if charset == "latin1" { encoding_rs::WINDOWS_1252 } else { encoding_rs::GBK };
            let (decoded, errors) = encoding.decode_without_bom_handling(&encoded);
            assert!(!errors); assert_eq!(decoded, sql);
            assert!(super::encode_mysql_statement(supplementary, &context).is_err());
        }
        for charset in ["utf8", "utf8mb3", "UTF8"] {
            context.character_set_client = charset.into();
            assert!(super::validate_mysql_statement_context(&ConnType::Mysql, bmp, &context).is_ok(), "BMP rejected for {charset}");
            let error = super::validate_mysql_statement_context(&ConnType::Mysql, supplementary, &context).unwrap_err();
            assert!(error.contains("utf8mb4"), "{error}");
        }
        context.character_set_client = "UTF8MB4".into();
        assert!(super::validate_mysql_statement_context(&ConnType::Mysql, supplementary, &context).is_ok());
    }

    #[test]
    fn mysql_trigger_context_common_charset_aliases_are_explicit_and_lossless() {
        let mut context = trigger_context();
        for (charset, text) in [
            ("big5","中文"), ("sjis","日本語"), ("cp932","日本語"), ("ujis","日本語"),
            ("euckr","한국어"), ("cp1250","český"), ("cp1251","русский"),
            ("cp1256","عربي"), ("cp1257","ąčę"), ("latin2","český"),
            ("latin7","ąčę"), ("koi8r","русский"), ("koi8u","українська"),
        ] {
            context.character_set_client = charset.into();
            assert!(super::encode_mysql_statement(text, &context).is_ok(), "{charset}");
            assert!(super::encode_mysql_statement("😀", &context).is_err(), "{charset}");
        }
        context.character_set_client = "latin5".into();
        assert_eq!(super::encode_mysql_statement("ĞİŞğış\u{0080}", &context).unwrap(), vec![0xd0,0xdd,0xde,0xf0,0xfd,0xfe,0x80]);
        assert!(super::encode_mysql_statement("Ð", &context).is_err());
        // EUC-JP-MS has MySQL-specific extensions; do not substitute standard EUC-JP.
        context.character_set_client = "eucjpms".into();
        assert_eq!(super::encode_mysql_statement("ASCII", &context).unwrap(), b"ASCII");
        assert!(super::encode_mysql_statement("日本語", &context).is_err());
    }

    #[test]
    fn mysql_trigger_context_binds_sql_mode_and_validates_charset_names() {
        let mut context = trigger_context();
        context.sql_mode = "ANSI_QUOTES,'quoted'\\mode".into();
        let settings = super::mysql_context_settings(&context);
        assert_eq!(settings[0], ("SET SESSION sql_mode = ?", "ANSI_QUOTES,'quoted'\\mode"));
        assert_eq!(settings[1], ("SET SESSION character_set_client = ?", "utf8mb4"));
        assert_eq!(settings[2], ("SET SESSION collation_connection = ?", "utf8mb4_unicode_ci"));
        let trigger = "CREATE TRIGGER audit BEFORE INSERT ON items FOR EACH ROW SET @seen=1";
        assert!(super::validate_mysql_statement_context(&crate::models::ConnType::Mysql, trigger, &context).is_ok());
        for invalid in ["", "utf8mb4'; DROP TABLE t; --", "utf8 mb4", "utf8mb4\n", "字符集"] {
            context.character_set_client = invalid.into();
            assert!(super::validate_mysql_statement_context(&crate::models::ConnType::Mysql, trigger, &context).is_err());
        }
        context.character_set_client = "utf8mb4".into();
        context.collation_connection = "utf8mb4_unicode_ci; SET @x=1".into();
        assert!(super::validate_mysql_statement_context(&crate::models::ConnType::Mysql, trigger, &context).is_err());
    }

    #[tokio::test]
    async fn mysql_trigger_context_encoded_wire_preserves_bytes_and_reads_all_results() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use sqlx::Connection;
        async fn write_packet(socket: &mut tokio::net::TcpStream, sequence: u8, payload: &[u8]) {
            let length = payload.len() as u32;
            socket.write_all(&[length as u8, (length >> 8) as u8, (length >> 16) as u8, sequence]).await.unwrap();
            socket.write_all(payload).await.unwrap();
        }
        async fn read_packet(socket: &mut tokio::net::TcpStream) -> Vec<u8> {
            let mut header = [0;4]; socket.read_exact(&mut header).await.unwrap();
            let length = header[0] as usize | (header[1] as usize) << 8 | (header[2] as usize) << 16;
            let mut payload = vec![0;length]; socket.read_exact(&mut payload).await.unwrap(); payload
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut context = trigger_context(); context.character_set_client = "gbk".into();
        let sql = "CREATE TRIGGER audit BEFORE INSERT ON items FOR EACH ROW BEGIN SET @seen='中文'; SET @value='a;b'; END;";
        let encoded = super::encode_mysql_statement(sql, &context).unwrap();
        let expected = encoded.clone();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            // Disposable protocol peer: no saved database, credentials, or service.
            let caps: u32 = 1 | 512 | 8192 | 32768 | 65536 | 131072;
            let mut handshake = b"\x0a8.0.36\x00\x01\x00\x00\x00abcdefgh\x00".to_vec();
            handshake.extend_from_slice(&(caps as u16).to_le_bytes());
            handshake.push(45); handshake.extend_from_slice(&2u16.to_le_bytes());
            handshake.extend_from_slice(&((caps >> 16) as u16).to_le_bytes());
            handshake.push(0); handshake.extend_from_slice(&[0;10]);
            handshake.extend_from_slice(b"ijklmnopqrst\x00");
            write_packet(&mut socket, 0, &handshake).await;
            read_packet(&mut socket).await;
            write_packet(&mut socket, 2, &[0,0,0,2,0,0,0]).await;
            // SQLx's existing initialization still uses ordinary COM_QUERY.
            let initialization = read_packet(&mut socket).await;
            assert_eq!(initialization[0],3); assert!(initialization[1..].starts_with(b"SET "));
            write_packet(&mut socket, 1, &[0,0,0,2,0,0,0]).await;
            let received = read_packet(&mut socket).await;
            assert_eq!(received[0],3); assert_eq!(&received[1..], expected);
            // MORE_RESULTS forces the driver to consume a second OK before returning.
            write_packet(&mut socket, 1, &[0,1,0,10,0,0,0]).await;
            write_packet(&mut socket, 2, &[0,2,0,2,0,0,0]).await;
            let second = read_packet(&mut socket).await;
            assert_eq!(&second[1..], b"invalid trigger");
            write_packet(&mut socket, 1, b"\xff\x28\x04#42000trigger definition rejected").await;
        });
        let options = sqlx::mysql::MySqlConnectOptions::new().host("127.0.0.1").port(port)
            .username("disposable").ssl_mode(sqlx::mysql::MySqlSslMode::Disabled);
        let mut conn = sqlx::mysql::MySqlConnection::connect_with(&options).await.unwrap();
        let result = conn.execute_raw_encoded(&encoded).await.unwrap();
        assert_eq!(result.rows_affected(),3);
        let error = conn.execute_raw_encoded(b"invalid trigger").await.unwrap_err();
        assert!(error.to_string().contains("trigger definition rejected"));
        server.await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires explicitly disposable DBTERM_TEST_PG_PORT and DBTERM_TEST_PG_DATA_DIR"]
    async fn postgres_ddl_batch_executes_and_rolls_back_as_one_request() {
        use sqlx::Connection;
        let port: u16 = std::env::var("DBTERM_TEST_PG_PORT").unwrap().parse().unwrap();
        let expected = std::path::PathBuf::from(std::env::var("DBTERM_TEST_PG_DATA_DIR").unwrap()).canonicalize().unwrap();
        assert!(expected.parent().unwrap().file_name().unwrap().to_string_lossy().starts_with("dbterm-isolated-databases-"));
        let options = sqlx::postgres::PgConnectOptions::new().host("127.0.0.1").port(port).username("postgres").database("postgres").ssl_mode(sqlx::postgres::PgSslMode::Disable);
        let mut admin = sqlx::PgConnection::connect_with(&options).await.unwrap();
        let actual: String = sqlx::query_scalar("SHOW data_directory").fetch_one(&mut admin).await.unwrap();
        assert_eq!(std::path::PathBuf::from(actual).canonicalize().unwrap(), expected);
        let schema = format!("ddl_batch_{}", uuid::Uuid::new_v4().simple());
        let mut config = pool_test_config();
        config.id = schema.clone(); config.conn_type = crate::models::ConnType::Postgres;
        config.host = Some("127.0.0.1".into()); config.port = Some(port);
        config.username = Some("postgres".into()); config.database = Some("postgres".into());
        sqlx::raw_sql(&format!("CREATE SCHEMA {schema}; CREATE TABLE {schema}.sample(old_name text DEFAULT 'old'); INSERT INTO {schema}.sample VALUES ('existing');")).execute(&mut admin).await.unwrap();
        let batch = format!("ALTER TABLE {schema}.sample ALTER COLUMN old_name TYPE varchar(128); ALTER TABLE {schema}.sample ALTER COLUMN old_name SET NOT NULL; ALTER TABLE {schema}.sample ALTER COLUMN old_name SET DEFAULT 'next'; ALTER TABLE {schema}.sample RENAME COLUMN old_name TO new_name;");
        let success = super::dispatch_query(&config, None, &batch, None).await;
        let column: Option<(String, String, String)> = sqlx::query_as("SELECT column_name::text,data_type::text,is_nullable::text FROM information_schema.columns WHERE table_schema=$1 AND table_name='sample'").bind(&schema).fetch_optional(&mut admin).await.unwrap();
        let failed = super::dispatch_query(&config, None, &format!("ALTER TABLE {schema}.sample ADD COLUMN must_rollback integer; ALTER TABLE {schema}.sample ALTER COLUMN nonexistent SET NOT NULL;"), None).await;
        let leftovers: i64 = sqlx::query_scalar("SELECT count(*) FROM information_schema.columns WHERE table_schema=$1 AND column_name='must_rollback'").bind(&schema).fetch_one(&mut admin).await.unwrap();
        let default_value = if success.is_ok() { Some(sqlx::query_scalar::<_,String>(&format!("INSERT INTO {schema}.sample DEFAULT VALUES RETURNING new_name")).fetch_one(&mut admin).await.unwrap()) } else { None };
        let existing: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {schema}.sample")).fetch_one(&mut admin).await.unwrap();
        super::invalidate_pg_pool(&config.id);
        sqlx::query(&format!("DROP SCHEMA {schema} CASCADE")).execute(&mut admin).await.unwrap();
        assert!(success.is_ok(), "multi-DDL production dispatch failed: {success:?}");
        assert_eq!(column, Some(("new_name".into(), "character varying".into(), "NO".into())));
        assert!(failed.is_err()); assert_eq!(leftovers, 0, "failed batch left partially committed DDL");
        assert_eq!(default_value.as_deref(), Some("next")); assert_eq!(existing, 2);
    }

    #[tokio::test]
    async fn idle_pool_cache_reaps_mysql_pg_but_preserves_recent_entries_and_clones() {
        let mut config=pool_test_config();
        config.id=format!("idle-native-{}",uuid::Uuid::new_v4().simple());
        let mysql=super::mysql_pool(&config,None).await.unwrap();
        config.conn_type=crate::models::ConnType::Postgres;
        let pg=super::pg_pool(&config,None).await.unwrap();
        let now=std::time::Instant::now();
        super::reap_idle_query_pools(now);
        assert!(super::mysql_pool_reg().lock().unwrap().contains_key(&config.id));
        assert!(super::pg_pool_reg().lock().unwrap().contains_key(&config.id));
        super::mysql_pool_reg().lock().unwrap().get_mut(&config.id).unwrap().last_used=now-std::time::Duration::from_secs(301);
        super::pg_pool_reg().lock().unwrap().get_mut(&config.id).unwrap().last_used=now-std::time::Duration::from_secs(301);
        super::reap_idle_query_pools(now);
        assert!(!super::mysql_pool_reg().lock().unwrap().contains_key(&config.id));
        assert!(!super::pg_pool_reg().lock().unwrap().contains_key(&config.id));
        assert!(!mysql.is_closed()); assert!(!pg.is_closed());
        mysql.close().await; pg.close().await;
    }
    #[tokio::test]
    async fn pool_callback_owner_survives_cache_drop_and_active_checkout() {
        let owner=std::sync::Arc::new(());
        let weak=std::sync::Arc::downgrade(&owner);
        let captured=owner.clone();
        let pool=sqlx::sqlite::SqlitePoolOptions::new().max_connections(1)
            .after_connect(move |_,_| {
                let _owner=&captured;
                Box::pin(async { Ok(()) })
            }).connect("sqlite::memory:").await.unwrap();
        let returned=pool.clone();
        let mut checkout=returned.acquire().await.unwrap();
        drop(owner); drop(pool);
        assert!(weak.upgrade().is_some(),"returned pool clone must retain closure owner");
        drop(returned);
        assert!(weak.upgrade().is_some(),"checkout must retain pool options owner");
        let value:i64=sqlx::query_scalar("SELECT 11").fetch_one(&mut *checkout).await.unwrap();
        assert_eq!(value,11);
        drop(checkout);
        tokio::time::timeout(std::time::Duration::from_secs(2),async {
            while weak.upgrade().is_some() { tokio::task::yield_now().await; }
        }).await.expect("unused closed pool must release owner");
    }
    #[tokio::test]
    async fn idle_pool_cache_reaps_registry_without_closing_active_sqlite_handles() {
        let temp=std::env::temp_dir().join(format!("dbterm-pool-idle-{}.db",uuid::Uuid::new_v4().simple()));
        std::fs::File::create(&temp).unwrap();
        let mut config=pool_test_config();
        config.id=format!("idle-test-{}",uuid::Uuid::new_v4().simple());
        config.conn_type=crate::models::ConnType::Sqlite;
        config.file_path=Some(temp.to_string_lossy().into_owned());
        let pool=super::sqlite_browse_pool(&config).await.unwrap();
        let mut active=pool.acquire().await.unwrap();
        super::sqlite_pool_reg().lock().unwrap().get_mut(&config.id).unwrap().last_used=
            std::time::Instant::now()-std::time::Duration::from_secs(301);
        super::reap_idle_query_pools(std::time::Instant::now());
        assert!(!super::sqlite_pool_reg().lock().unwrap().contains_key(&config.id));
        assert!(!pool.is_closed(),"eviction must drop cache ownership, never close borrowed pool");
        let value:i64=sqlx::query_scalar("SELECT 7").fetch_one(&mut *active).await.unwrap();
        assert_eq!(value,7);
        drop(active); pool.close().await;
        std::fs::remove_file(temp).unwrap();
    }
    #[test]
    fn selected_query_target_preserves_physical_database_for_schema_engines() {
        use crate::models::ConnType;
        for kind in [ConnType::Postgres, ConnType::KingBase, ConnType::OpenGauss, ConnType::Oracle] {
            let mut config = pool_test_config();
            config.conn_type = kind;
            config.extra_json = Some(serde_json::json!({"pgSearchPath":"saved","initSql":"SELECT 1"}).to_string());
            let schema = super::apply_selected_query_target(&mut config, Some("a\"b; SELECT 1")).unwrap();
            assert_eq!(config.database.as_deref(), Some("db-a"));
            assert_eq!(schema.as_deref(), Some("a\"b; SELECT 1"));
            let extra: serde_json::Value = serde_json::from_str(config.extra_json.as_deref().unwrap()).unwrap();
            assert_eq!(extra["pgSearchPath"], "saved");
            assert_eq!(extra["initSql"], "SELECT 1");
            if config.conn_type != ConnType::Oracle {
                assert_eq!(super::selected_pg_search_path(&config).unwrap().as_deref(), Some("\"a\"\"b; SELECT 1\""));
            }
        }
    }

    #[test]
    fn selected_query_target_routes_database_engines_and_preserves_file_engines() {
        use crate::models::ConnType;
        for kind in [ConnType::Mysql, ConnType::Mariadb, ConnType::Tidb, ConnType::OceanBase, ConnType::ClickHouse, ConnType::SqlServer] {
            let mut config = pool_test_config(); config.conn_type = kind;
            assert_eq!(super::apply_selected_query_target(&mut config, Some("db-b")).unwrap(), None);
            assert_eq!(config.database.as_deref(), Some("db-b"));
        }
        for kind in [ConnType::Sqlite, ConnType::Duckdb] {
            let mut config = pool_test_config(); config.conn_type = kind;
            config.file_path = Some("/tmp/original.db".into());
            let before = serde_json::to_value(&config).unwrap();
            if config.conn_type == ConnType::Sqlite { super::apply_selected_query_target(&mut config, Some("main")).unwrap(); }
            if config.conn_type == ConnType::Sqlite { assert!(super::apply_selected_query_target(&mut config, Some("attached")).is_err()); }
            else { assert_eq!(super::apply_selected_query_target(&mut config, Some("attached")).unwrap().as_deref(), Some("attached")); }
            if config.conn_type == ConnType::Sqlite { assert_eq!(serde_json::to_value(&config).unwrap(), before); }
            else {
                assert_eq!(config.database.as_deref(), Some("db-a"));
                assert_eq!(config.file_path.as_deref(), Some("/tmp/original.db"));
                assert!(config.extra_json.as_deref().unwrap().contains("attached"));
            }
        }
    }

    #[test]
    fn selected_query_target_no_selection_is_unchanged_and_schemas_isolate_pool_identity() {
        let mut config = pool_test_config(); config.conn_type = crate::models::ConnType::Postgres;
        let before = serde_json::to_value(&config).unwrap();
        for selection in [None, Some("")] {
            assert_eq!(super::apply_selected_query_target(&mut config, selection).unwrap(), None);
            assert_eq!(serde_json::to_value(&config).unwrap(), before);
        }
        let mut other = config.clone();
        super::apply_selected_query_target(&mut config, Some("schema-a")).unwrap();
        super::apply_selected_query_target(&mut other, Some("schema-b")).unwrap();
        assert_ne!(super::pool_identity(&config,None,"").unwrap(),super::pool_identity(&other,None,"").unwrap());
        assert!(super::apply_selected_query_target(&mut config, Some("invalid\nowner")).is_err());
        super::apply_selected_query_target(&mut config, None).unwrap();
        assert_eq!(super::selected_pg_search_path(&config).unwrap(), None);
    }
    #[test]
    fn database_switch_sql_preserves_identifier_bytes() {
        assert_eq!(super::mysql_use_database_sql("a`b"), format!("USE {}", super::q_mysql("a`b")));
        assert_ne!(super::mysql_use_database_sql("a`b"), super::mysql_use_database_sql("ab"));
    }
    #[tokio::test]
    #[ignore = "requires isolated MySQL at DBTERM_TEST_MYSQL_PORT"]
    async fn real_mysql_cancelled_query_does_not_reuse_its_interrupted_connection() {
        let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT").unwrap().parse().unwrap();
        let config: crate::models::ConnConfig = serde_json::from_value(serde_json::json!({
            "id":format!("cancel{}",uuid::Uuid::new_v4().simple()), "name":"isolated cancel", "type":"mysql",
            "host":"127.0.0.1", "port":port, "username":"root", "useSsl":false, "createdAt":0, "updatedAt":0
        })).unwrap();
        let token = format!("cancelLive{}",uuid::Uuid::new_v4().simple());
        let pool = super::mysql_pool(&config,None).await.unwrap();
        // Occupy the other nine slots so the running request and probe use
        // the sole remaining pool session, not a different healthy idle one.
        let mut held = Vec::new();
        for _ in 0..9 { held.push(pool.acquire().await.unwrap()); }
        let mut before = pool.acquire().await.unwrap();
        let old_id:u64=sqlx::query_scalar("SELECT CONNECTION_ID()").fetch_one(&mut *before).await.unwrap();
        drop(before);
        let runner_config=config.clone(); let runner_token=token.clone();
        let task=tokio::spawn(async move { super::mysql_query(&runner_config,None,"SELECT SLEEP(2)",Some(&runner_token)).await });
        tokio::time::timeout(std::time::Duration::from_secs(3),async {
            loop {
                if super::abort_reg().lock().unwrap().contains_key(&token) { break; }
                tokio::task::yield_now().await;
            }
        }).await.unwrap();
        assert!(!super::cancel_abort_for(&token,"another-database"));
        assert!(super::cancel_abort_for(&token,&config.id));
        assert!(tokio::time::timeout(std::time::Duration::from_secs(3),task).await.unwrap().unwrap().is_err());
        let mut after=pool.acquire().await.unwrap();
        let new_id:u64=sqlx::query_scalar("SELECT CONNECTION_ID()").fetch_one(&mut *after).await.unwrap();
        assert_ne!(old_id,new_id,"cancelled query session must not return to pool");
        assert!(!super::cancel_abort_for(&token,&config.id));
        drop(after); drop(held); pool.close().await; super::invalidate_mysql_pool(&config.id);
    }
    #[tokio::test]
    async fn interrupted_query_lease_never_returns_its_session_to_pool() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        let mut lease = super::QueryLease::new(pool.acquire().await.unwrap());
        sqlx::query("CREATE TEMP TABLE request_marker(id INTEGER)").execute(&mut *lease).await.unwrap();
        drop(lease);
        let mut next = pool.acquire().await.unwrap();
        assert!(sqlx::query("SELECT * FROM request_marker").fetch_all(&mut *next).await.is_err(), "interrupted session must close rather than reenter the pool");
    }

    #[tokio::test]
    async fn completed_query_lease_preserves_healthy_pool_reuse() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        let mut lease = super::QueryLease::new(pool.acquire().await.unwrap());
        sqlx::query("CREATE TEMP TABLE healthy_marker(id INTEGER)").execute(&mut *lease).await.unwrap();
        lease.mark_complete();
        drop(lease);
        let mut next = pool.acquire().await.unwrap();
        assert!(sqlx::query("SELECT * FROM healthy_marker").fetch_all(&mut *next).await.is_ok());
    }
    #[tokio::test]
    async fn cancel_registration_duplicate_must_not_cancel_existing_query() {
        let token = format!("cancelDuplicate{}", uuid::Uuid::new_v4().simple());
        let (_guard, mut original) = super::abort_register_for(&token, "owner").unwrap();
        assert!(super::abort_register_for(&token, "owner").is_err());
        assert!(matches!(original.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Empty)), "registering a duplicate must not close the original query's cancel channel");
    }

    #[tokio::test]
    async fn cancellation_is_owner_scoped_and_token_stays_reserved_until_request_exit() {
        let token = format!("cancelOwner{}", uuid::Uuid::new_v4().simple());
        let (guard, mut receiver) = super::abort_register_for(&token, "databaseA").unwrap();
        assert!(!super::cancel_abort_for(&token, "databaseB"));
        assert!(matches!(receiver.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Empty)));
        assert!(super::cancel_abort_for(&token, "databaseA"));
        assert!(receiver.await.is_ok());
        assert!(!super::cancel_abort_for(&token, "databaseA"));
        assert!(super::abort_register_for(&token, "databaseA").is_err());
        drop(guard);
        assert!(super::abort_register_for(&token, "databaseA").is_ok());
    }

    #[tokio::test]
    async fn cancellation_guard_unregisters_when_request_future_is_dropped() {
        let token = format!("cancelDrop{}", uuid::Uuid::new_v4().simple());
        let request = async {
            let (_guard, _receiver) = super::abort_register_for(&token, "databaseA").unwrap();
            std::future::pending::<()>().await;
        };
        assert!(tokio::time::timeout(std::time::Duration::from_millis(1), request).await.is_err());
        assert!(!super::cancel_abort_for(&token, "databaseA"));
        assert!(super::abort_register_for(&token, "databaseA").is_ok());
    }

    #[test]
    fn old_cancellation_guard_cannot_remove_a_new_generation() {
        let token = format!("cancelGeneration{}", uuid::Uuid::new_v4().simple());
        let (guard, _receiver) = super::abort_register_for(&token, "databaseA").unwrap();
        let generation = uuid::Uuid::new_v4();
        let (sender, _new_receiver) = tokio::sync::oneshot::channel();
        super::abort_reg().lock().unwrap().insert(token.clone(), super::AbortEntry { owner: "databaseA".into(), generation, sender: Some(sender) });
        drop(guard);
        assert_eq!(super::abort_reg().lock().unwrap().get(&token).unwrap().generation, generation);
        super::abort_reg().lock().unwrap().remove(&token);
    }

    #[tokio::test]
    #[ignore = "requires explicitly selected disposable DBTERM_TEST_MYSQL_URL"]
    async fn real_mysql_archive_object_preserves_raw_view_ddl_and_refuses_unsafe_routine() {
        use sqlx::{Connection,Row};
        let url=std::env::var("DBTERM_TEST_MYSQL_URL").unwrap();
        let mut conn=sqlx::mysql::MySqlConnection::connect(&url).await.unwrap();
        let database=format!("dbterm_archive_{}",uuid::Uuid::new_v4().simple());
        sqlx::Executor::execute(&mut conn,format!("CREATE DATABASE `{database}`").as_str()).await.unwrap();
        let result:Result<(),String>=async {
            sqlx::Executor::execute(&mut conn,"SET SESSION sql_mode='NO_BACKSLASH_ESCAPES'").await.map_err(|e|e.to_string())?;
            let ddl=format!("CREATE VIEW `{database}`.literal_mode AS SELECT 'a\\b' AS value");
            sqlx::Executor::execute(&mut conn,ddl.as_str()).await.map_err(|e|e.to_string())?;
            let row=sqlx::query(&format!("SHOW CREATE VIEW `{database}`.literal_mode")).fetch_one(&mut conn).await.map_err(|e|e.to_string())?;
            let raw:String=row.try_get(1).map_err(|e|e.to_string())?;
            let archived=super::mysql_archive_object_sql(&mut conn,&database,"literal_mode","view").await?;
            if !archived.contains(&raw) || !archived.contains(&hex::encode("NO_BACKSLASH_ESCAPES")) { return Err("raw DDL or source sql_mode changed".into()); }
            if !archived.contains("SET SQL_MODE=@DBTERM_OBJECT_OLD_SQL_MODE") { return Err("session restoration missing".into()); }
            if !super::mysql_archive_object_sql(&mut conn,&database,"unread_routine","procedure").await.unwrap_err().contains("排序规则") { return Err("unsafe routine archive was not refused".into()); }
            Ok(())
        }.await;
        sqlx::Executor::execute(&mut conn,format!("DROP DATABASE `{database}`").as_str()).await.unwrap();
        result.unwrap();
    }
    use super::{
        apply_sqlserver_row_limit,
        has_limit_clause,
        has_mysql_user_variable,
        is_query_stmt,
        needs_text_protocol,
        split_mysql_session_script,
        supports_auto_row_limit,
    };

    #[test]
    fn inline_edit_safety_rejects_nontransactional_tables_and_views() {
        assert!(super::validate_mysql_inline_edit(Some("InnoDB"), "BASE TABLE").is_ok());
        for engine in [Some("MyISAM"), Some("MEMORY"), None] {
            assert!(super::validate_mysql_inline_edit(engine, "BASE TABLE").is_err());
        }
        assert!(super::validate_mysql_inline_edit(Some("InnoDB"), "VIEW").is_err());
    }

    #[test]
    fn rollback_failure_never_claims_inline_edit_was_rolled_back() {
        let message = super::update_rollback_error("更新失败", Err("connection lost"));
        assert!(message.contains("回滚未确认"));
        assert!(!message.contains("已回滚"));
        assert!(super::update_rollback_error("更新失败", Ok::<(), &str>(())).contains("已回滚"));
    }

    #[tokio::test]
    async fn sqlite_inline_edit_multiple_matches_rolls_back_rows_and_trigger_writes() {
        use sqlx::{Connection, Executor};
        let path = std::env::temp_dir().join(format!("dbterm-inline-{}.sqlite", uuid::Uuid::new_v4()));
        std::fs::File::create(&path).unwrap();
        let url = format!("sqlite://{}", path.display());
        let mut conn = sqlx::SqliteConnection::connect(&url).await.unwrap();
        conn.execute("CREATE TABLE data (id INTEGER, value TEXT); CREATE TABLE audit (value TEXT); CREATE TRIGGER changed AFTER UPDATE ON data BEGIN INSERT INTO audit VALUES (new.value); END; INSERT INTO data VALUES (1,'a'),(1,'b')").await.unwrap();
        let error = super::sqlite_update_cell(&url, "data", "value", Some("changed".into()), &["id".into()], &[Some("1".into())]).await.unwrap_err();
        assert!(error.contains("已回滚"));
        let rows: Vec<String> = sqlx::query_scalar("SELECT value FROM data ORDER BY value").fetch_all(&mut conn).await.unwrap();
        assert_eq!(rows, vec!["a", "b"]);
        let audit: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit").fetch_one(&mut conn).await.unwrap();
        assert_eq!(audit, 0);
        conn.close().await.unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn sqlite_bulk_edit_later_failure_rolls_back_earlier_primary_key_change() {
        use sqlx::{Connection, Executor};
        let path = std::env::temp_dir().join(format!("dbterm-bulk-edit-{}.sqlite", uuid::Uuid::new_v4()));
        std::fs::File::create(&path).unwrap();
        let url = format!("sqlite://{}", path.display());
        let mut conn = sqlx::SqliteConnection::connect(&url).await.unwrap();
        conn.execute("CREATE TABLE data (id INTEGER PRIMARY KEY, value TEXT CHECK(value <> 'bad')); INSERT INTO data VALUES (1,'a'),(2,'b')").await.unwrap();
        let changes = vec![
            super::CellRowUpdate { columns: vec!["id".into(), "value".into()], values: vec![Some("3".into()), Some("changed".into())], pk_columns: vec!["id".into()], pk_values: vec![Some("1".into())], expected_values: Some(vec![Some("1".into()),Some("a".into())]) },
            super::CellRowUpdate { columns: vec!["value".into()], values: vec![Some("bad".into())], pk_columns: vec!["id".into()], pk_values: vec![Some("2".into())], expected_values: Some(vec![Some("b".into())]) },
        ];
        assert!(super::sqlite_update_cells(&url, "data", &changes).await.unwrap_err().contains("已回滚"));
        let rows: Vec<(i64, String)> = sqlx::query_as("SELECT id,value FROM data ORDER BY id").fetch_all(&mut conn).await.unwrap();
        assert_eq!(rows, vec![(1, "a".into()), (2, "b".into())]);
        super::sqlite_update_cells(&url, "data", &changes[..1]).await.unwrap();
        let row: (i64, String) = sqlx::query_as("SELECT id,value FROM data WHERE id=3").fetch_one(&mut conn).await.unwrap();
        assert_eq!(row, (3, "changed".into()));
        conn.close().await.unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn bulk_edit_pg_placeholders_preserve_nulls_and_primary_key_binding_order() {
        let change = super::CellRowUpdate { columns: vec!["id".into(), "value".into()], values: vec![Some("3".into()), None], pk_columns: vec!["id".into(), "scope".into()], pk_values: vec![Some("1".into()), None], expected_values: None };
        let (sql, _) = super::cell_update_sql("t", &change, false, Some(&["bigint".into(), "text".into()]));
        assert_eq!(sql, "UPDATE t SET \"id\" = CAST($1 AS bigint), \"value\" = NULL WHERE \"id\"::text = $2 AND \"scope\" IS NULL");
    }

    #[tokio::test]
    #[ignore = "requires isolated MySQL at DBTERM_TEST_MYSQL_URL"]
    async fn real_mysql_inline_edit_rejects_unsafe_tables_and_rolls_back_warnings() {
        use sqlx::{Connection, Executor};
        let url = std::env::var("DBTERM_TEST_MYSQL_URL").unwrap();
        let mut conn = sqlx::mysql::MySqlConnection::connect(&url).await.unwrap();
        let db = format!("dbterm_update_{}", uuid::Uuid::new_v4().simple());
        conn.execute(format!("CREATE DATABASE `{db}`").as_str()).await.unwrap();
        conn.execute(format!("USE `{db}`").as_str()).await.unwrap();
        conn.execute("CREATE TABLE data (id INT, value VARCHAR(8)) ENGINE=InnoDB; INSERT INTO data VALUES (1,'a'),(1,'b'); CREATE TABLE legacy (id INT) ENGINE=MyISAM; CREATE TABLE audit (value VARCHAR(8)) ENGINE=InnoDB").await.unwrap();
        let mut tx = conn.begin().await.unwrap();
        assert!(super::mysql_require_atomic_table(&mut tx, "", "data").await.is_ok());
        assert!(super::mysql_require_atomic_table(&mut tx, &db, "legacy").await.unwrap_err().contains("InnoDB"));
        tx.rollback().await.unwrap();
        conn.execute("CREATE TRIGGER changes AFTER UPDATE ON data FOR EACH ROW INSERT INTO audit VALUES (new.value)").await.unwrap();
        let mut tx = conn.begin().await.unwrap();
        assert!(super::mysql_require_atomic_table(&mut tx, &db, "data").await.is_ok());
        tx.rollback().await.unwrap();
        conn.execute("DROP TRIGGER changes").await.unwrap();
        let mut config = pool_test_config();
        let parsed: sqlx::mysql::MySqlConnectOptions = url.parse().unwrap();
        config.host = Some(parsed.get_host().to_string());
        config.port = Some(parsed.get_port());
        config.username = Some(parsed.get_username().to_string());
        config.database = Some(db.clone());
        let password = std::env::var("DBTERM_TEST_MYSQL_PASSWORD").ok();
        let password = password.as_deref();
        let restricted_name = format!("dbt_{}", &uuid::Uuid::new_v4().simple().to_string()[..20]);
        conn.execute(format!("CREATE USER '{restricted_name}'@'%' IDENTIFIED BY 'isolated-test-only'").as_str()).await.unwrap();
        conn.execute(format!("GRANT SELECT, UPDATE ON `{db}`.* TO '{restricted_name}'@'%'").as_str()).await.unwrap();
        let mut restricted = config.clone();
        restricted.username = Some(restricted_name.clone());
        let error = super::mysql_update_cell(&restricted, Some("isolated-test-only"), &db, "data", "value", Some("unsafe".into()), &["id".into()], &[Some("1".into())]).await.unwrap_err();
        assert!(error.contains("实际影响 2 行"), "{error}");
        conn.execute(format!("DROP USER '{restricted_name}'@'%'").as_str()).await.unwrap();
        let error = super::mysql_update_cell(&config, password, &db, "data", "value", Some("changed".into()), &["id".into()], &[Some("1".into())]).await.unwrap_err();
        assert!(error.contains("实际影响 2 行"), "{error}");
        let unchanged: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM data WHERE value IN ('a','b')").fetch_one(&mut conn).await.unwrap();
        assert_eq!(unchanged, 2);
        conn.execute("INSERT INTO data VALUES (2,'c')").await.unwrap();
        let error = super::mysql_update_cell(&config, password, &db, "data", "value", Some("too-long-for-column".into()), &["id".into()], &[Some("2".into())]).await.unwrap_err();
        assert!(error.contains("已回滚"), "{error}");
        let unchanged: String = sqlx::query_scalar("SELECT value FROM data WHERE id=2").fetch_one(&mut conn).await.unwrap();
        assert_eq!(unchanged, "c");
        super::mysql_update_cell(&config, password, &db, "data", "value", Some("ok".into()), &["id".into()], &[Some("2".into())]).await.unwrap();
        let updated: String = sqlx::query_scalar("SELECT value FROM data WHERE id=2").fetch_one(&mut conn).await.unwrap();
        assert_eq!(updated, "ok");
        conn.execute("ALTER TABLE data ADD COLUMN amount DECIMAL(3,1) NOT NULL DEFAULT 1.0").await.unwrap();
        let error = super::mysql_update_cell(&config, password, &db, "data", "amount", Some("1.25".into()), &["id".into()], &[Some("2".into())]).await.unwrap_err();
        assert!(error.contains("警告") && error.contains("已回滚"), "{error}");
        let amount: String = sqlx::query_scalar("SELECT CAST(amount AS CHAR) FROM data WHERE id=2").fetch_one(&mut conn).await.unwrap();
        assert_eq!(amount, "1.0");
        let bulk = vec![
            super::CellRowUpdate { columns: vec!["id".into(), "value".into()], values: vec![Some("3".into()), Some("bulk".into())], pk_columns: vec!["id".into()], pk_values: vec![Some("2".into())], expected_values: Some(vec![Some("2".into()),Some("ok".into())]) },
            super::CellRowUpdate { columns: vec!["value".into()], values: vec![Some("missing".into())], pk_columns: vec!["id".into()], pk_values: vec![Some("999".into())], expected_values: Some(vec![None]) },
        ];
        assert!(super::mysql_update_cells(&config, password, &db, "data", &bulk).await.unwrap_err().contains("已回滚"));
        let unchanged: String = sqlx::query_scalar("SELECT value FROM data WHERE id=2").fetch_one(&mut conn).await.unwrap();
        assert_eq!(unchanged, "ok");
        super::mysql_update_cells(&config, password, &db, "data", &bulk[..1]).await.unwrap();
        let changed: String = sqlx::query_scalar("SELECT value FROM data WHERE id=3").fetch_one(&mut conn).await.unwrap();
        assert_eq!(changed, "bulk");
        conn.execute(format!("DROP DATABASE `{db}`").as_str()).await.unwrap();
    }

    fn pool_test_config() -> crate::models::ConnConfig {
        serde_json::from_value(serde_json::json!({
            "id": "identity-test", "name": "test", "type": "mysql",
            "host": "server-a", "port": 3306, "username": "user",
            "database": "db-a", "useSsl": false, "createdAt": 0, "updatedAt": 0
        })).unwrap()
    }

    #[test]
    fn sql_tls_policy_preserves_explicit_disable_and_requires_legacy_ssl() {
        let mut config = pool_test_config();
        config.use_ssl = true;
        assert_eq!(super::resolve_sql_tls_mode(&config, "").unwrap(), "require");
        assert_eq!(super::resolve_sql_tls_mode(&config, "disabled").unwrap(), "disabled");
        assert!(super::resolve_sql_tls_mode(&config, "verify-ful").is_err());
        config.use_ssl = false;
        assert_eq!(super::resolve_sql_tls_mode(&config, "").unwrap(), "disabled");
        for mode in ["require", "verify-ca", "verify-full"] { assert_eq!(super::resolve_sql_tls_mode(&config, mode).unwrap(), mode); }
        config.extra_json = Some("{\"sslMode\":123}".into());
        assert!(super::resolve_sql_tls_mode(&config, "").is_err());
        config.extra_json = Some("{broken".into());
        assert!(super::resolve_sql_tls_mode(&config, "").is_err());
        config.extra_json = Some("{\"sslMode\":\"require\",\"connectTimeout\":\"bad\"}".into());
        assert!(super::resolve_sql_tls_mode(&config, "").is_err());
    }

    #[tokio::test]
    async fn unknown_sql_tls_modes_fail_before_network_and_pool_reuse() {
        let mut config = pool_test_config();
        config.host = Some("127.0.0.1".into()); config.port = Some(1);
        config.extra_json = Some(serde_json::json!({"sslMode":"typo-mode"}).to_string());
        let error = match super::mysql_connect(&config, None).await { Ok(_) => panic!("unexpected connection"), Err(e) => e };
        assert!(error.contains("TLS 模式"), "{error}");
        let error = match super::mysql_pool(&config, None).await { Ok(_) => panic!("unexpected pool"), Err(e) => e };
        assert!(error.contains("TLS 模式"), "{error}");
        config.conn_type = crate::models::ConnType::Postgres;
        let error = match super::pg_connect(&config, None).await { Ok(_) => panic!("unexpected connection"), Err(e) => e };
        assert!(error.contains("TLS 模式"), "{error}");
        let error = match super::pg_pool(&config, None).await { Ok(_) => panic!("unexpected pool"), Err(e) => e };
        assert!(error.contains("TLS 模式"), "{error}");
    }

    #[test]
    fn pool_identity_includes_full_config_and_credentials() {
        let base = pool_test_config();
        let identity = super::pool_identity(&base, Some("first"), "ssh-first").unwrap();
        assert_eq!(identity, super::pool_identity(&base.clone(), Some("first"), "ssh-first").unwrap());
        for field in ["host", "database", "username", "filePath", "extraJson", "readOnly", "useSsl", "port"] {
            let mut value = serde_json::to_value(&base).unwrap();
            value[field] = match field {
                "readOnly" | "useSsl" => serde_json::json!(true),
                "port" => serde_json::json!(3307),
                _ => serde_json::json!("changed"),
            };
            let changed = serde_json::from_value(value).unwrap();
            assert_ne!(identity, super::pool_identity(&changed, Some("first"), "ssh-first").unwrap(), "{field}");
        }
        assert_ne!(identity, super::pool_identity(&base, Some("other"), "ssh-first").unwrap());
        assert_ne!(identity, super::pool_identity(&base, Some("first"), "ssh-other").unwrap());
    }

    #[tokio::test]
    async fn read_only_init_sql_is_rejected_before_any_pool_reuse() {
        let mut config = pool_test_config();
        config.id = format!("readonly-test-{}", uuid::Uuid::new_v4());
        config.read_only = Some(true);
        config.extra_json = Some(serde_json::json!({"initSql": "SET TRANSACTION READ WRITE"}).to_string());
        let identity = super::pool_identity(&config, None, "").unwrap();
        let mysql = sqlx::mysql::MySqlPoolOptions::new().connect_lazy_with(sqlx::mysql::MySqlConnectOptions::new());
        super::mysql_pool_reg().lock().unwrap().insert(config.id.clone(), super::CachedMyPool { pool: mysql.clone(), identity, last_used: std::time::Instant::now(), _tunnel: None });
        assert!(super::mysql_pool(&config, None).await.err().unwrap().contains("初始化"));
        super::invalidate_mysql_pool(&config.id);
        mysql.close().await;
        config.conn_type = crate::models::ConnType::Postgres;
        let identity = super::pool_identity(&config, None, "").unwrap();
        let pg = sqlx::postgres::PgPoolOptions::new().connect_lazy_with(sqlx::postgres::PgConnectOptions::new());
        super::pg_pool_reg().lock().unwrap().insert(config.id.clone(), super::CachedPgPool { pool: pg.clone(), identity, last_used: std::time::Instant::now(), _tunnel: None });
        assert!(super::pg_pool(&config, None).await.err().unwrap().contains("初始化"));
        super::invalidate_pg_pool(&config.id);
        pg.close().await;
        assert!(super::validate_read_only_init_sql(&super::DbConnCfg::default(), true).is_ok());
    }

    #[tokio::test]
    async fn sqlite_pool_never_reuses_different_file_with_same_connection_id() {
        use sqlx::Connection;
        let directory = std::env::temp_dir().join(format!("dbterm-pool-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let mut config = pool_test_config();
        config.id = format!("sqlite-pool-test-{}", uuid::Uuid::new_v4());
        config.conn_type = crate::models::ConnType::Sqlite;
        let paths = [directory.join("a.db"), directory.join("b.db")];
        for (index, path) in paths.iter().enumerate() {
            let options = sqlx::sqlite::SqliteConnectOptions::new().filename(path).create_if_missing(true);
            let mut conn = sqlx::SqliteConnection::connect_with(&options).await.unwrap();
            sqlx::query("CREATE TABLE endpoint(value INTEGER)").execute(&mut conn).await.unwrap();
            sqlx::query("INSERT INTO endpoint VALUES (?)").bind(index as i64).execute(&mut conn).await.unwrap();
            conn.close().await.unwrap();
        }
        config.file_path = Some(paths[0].to_string_lossy().into_owned());
        let old_pool = super::sqlite_browse_pool(&config).await.unwrap();
        let mut changed = config.clone();
        changed.file_path = Some(paths[1].to_string_lossy().into_owned());
        for cfg in [&changed, &config, &changed] {
            let pool = super::sqlite_browse_pool(cfg).await.unwrap();
            let value: i64 = sqlx::query_scalar("SELECT value FROM endpoint").fetch_one(&pool).await.unwrap();
            assert_eq!(value, if cfg.file_path == config.file_path { 0 } else { 1 });
            pool.close().await;
        }
        old_pool.close().await;
        super::invalidate_sqlite_pool(&config.id);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn limit_detection_only_accepts_top_level_unquoted_clause() {
        for sql in ["SELECT 'LIMIT' FROM users", "SELECT * FROM users -- LIMIT 1", "SELECT * FROM users /* LIMIT 1 */", "SELECT * FROM (SELECT * FROM users LIMIT 1) nested", "SELECT \"LIMIT\" FROM users"] {
            assert!(!has_limit_clause(sql), "{sql}");
        }
        assert!(has_limit_clause("SELECT * FROM users LIMIT 100"));
        assert!(has_limit_clause("WITH x AS (SELECT 1 LIMIT 1) SELECT * FROM x LIMIT 2"));
    }

    #[test]
    fn automatic_limits_preserve_writes_and_survive_trailing_comments() {
        use crate::models::ConnType;
        for sql in ["UPDATE users SET id=2", "SHOW PROCESSLIST", "BEGIN"] {
            assert_eq!(super::apply_query_row_limit(sql, Some(200), &ConnType::Mysql), (sql.to_string(), false));
        }
        let (sql, limited) = super::apply_query_row_limit("SELECT * FROM users -- LIMIT 1", Some(200), &ConnType::Mysql);
        assert!(limited);
        assert!(sql.ends_with("\nLIMIT 200"));
        assert!(super::has_limit_clause(&sql));
        let original = "SELECT * FROM users FETCH FIRST 5 ROWS ONLY";
        assert_eq!(super::apply_query_row_limit(original, Some(200), &ConnType::Postgres), (original.to_string(), false));
    }

    #[test]
    fn automatic_limits_do_not_append_after_row_lock_clauses() {
        use crate::models::ConnType;
        for (sql, kind) in [
            ("SELECT * FROM jobs FOR UPDATE", ConnType::Mysql),
            ("SELECT * FROM jobs FOR NO KEY UPDATE", ConnType::Postgres),
            ("SELECT * FROM jobs LOCK IN SHARE MODE", ConnType::Mysql),
            ("SELECT * FROM jobs FOR SHARE", ConnType::Postgres),
        ] {
            assert_eq!(super::apply_query_row_limit(sql, Some(200), &kind), (sql.to_string(), false));
        }
    }

    #[test]
    fn sqlserver_limit_handles_multiline_select() {
        use crate::models::ConnType;
        let (sql, applied) = super::apply_query_row_limit("SELECT\nDISTINCT id FROM t", Some(100), &ConnType::SqlServer);
        assert!(applied);
        assert_eq!(sql, "SELECT\nDISTINCT TOP 100 id FROM t");
        let (sql, applied) = super::apply_query_row_limit("SELECT\tid FROM t", Some(20), &ConnType::SqlServer);
        assert!(applied);
        assert_eq!(sql, "SELECT TOP 20\tid FROM t");
    }

    #[test]
    fn sqlserver_cte_limit_targets_outer_select_and_preserves_sql() {
        use crate::models::ConnType;
        for (original, expected) in [
            ("WITH c AS (SELECT id FROM t) SELECT id FROM c",
             "WITH c AS (SELECT id FROM t) SELECT TOP 25 id FROM c"),
            ("WITH c AS (SELECT id FROM a UNION SELECT id FROM b), d(x) AS (SELECT id FROM c)\nSELECT\nDISTINCT x FROM d;  ",
             "WITH c AS (SELECT id FROM a UNION SELECT id FROM b), d(x) AS (SELECT id FROM c)\nSELECT\nDISTINCT TOP 25 x FROM d;  "),
            ("/* 查询 */ WITH [select] AS (SELECT 'UNION' AS x) SELECT ALL x FROM [select]",
             "/* 查询 */ WITH [select] AS (SELECT 'UNION' AS x) SELECT ALL TOP 25 x FROM [select]"),
            ("WITH c AS (SELECT id FROM t) -- 注释\nSELECT id FROM c",
             "WITH c AS (SELECT id FROM t) -- 注释\nSELECT TOP 25 id FROM c"),
        ] {
            assert_eq!(super::apply_query_row_limit(original, Some(25), &ConnType::SqlServer),
                (expected.to_string(), true), "{original}");
        }
    }

    #[test]
    fn sqlserver_limit_leaves_set_operations_and_cte_writes_unchanged() {
        use crate::models::ConnType;
        for sql in [
            "WITH c AS (SELECT id FROM t) SELECT id FROM c UNION SELECT id FROM u",
            "SELECT id FROM t UNION ALL SELECT id FROM u",
            "WITH c AS (SELECT id FROM t) DELETE FROM t WHERE id IN (SELECT id FROM c)",
            "WITH c AS (SELECT id FROM t) INSERT INTO archive SELECT id FROM c",
            "WITH c AS (SELECT id FROM t) SELECT id INTO archive FROM c",
            "WITH c AS (SELECT id FROM t) SELECT TOP 5 id FROM c",
            "WITH c AS (SELECT id FROM t) SELECT id FROM c; SELECT id FROM t",
        ] {
            assert_eq!(super::apply_query_row_limit(sql, Some(25), &ConnType::SqlServer),
                (sql.to_string(), false), "{sql}");
        }
    }

    #[test]
    fn rownum_identifier_only_suppresses_oracle_limit() {
        use crate::models::ConnType;
        assert!(super::apply_query_row_limit("SELECT rownum FROM t", Some(200), &ConnType::Postgres).1);
        assert!(!super::apply_query_row_limit("SELECT rownum FROM t", Some(200), &ConnType::Oracle).1);
        assert!(!super::is_read_only_safe_stmt("WITH x AS (SELECT 1) DELETE FROM t", &ConnType::Oracle));
    }

    #[test]
    fn read_only_guard_rejects_dml_hidden_behind_cte_or_explain() {
        use crate::models::ConnType;
        let sql = "WITH victim AS (SELECT id FROM dbo.t) DELETE FROM dbo.t WHERE id IN (SELECT id FROM victim)";
        assert!(super::is_query_stmt(sql));
        for kind in [ConnType::SqlServer, ConnType::ClickHouse, ConnType::Duckdb] {
            assert!(!super::is_read_only_safe_stmt(sql, &kind));
            assert!(super::is_read_only_safe_stmt("SELECT id FROM dbo.t", &kind));
        }
        assert!(!super::is_read_only_safe_stmt("DELETE FROM t", &ConnType::Postgres));
    }

    #[tokio::test]
    async fn sqlite_query_results_over_one_hundred_thousand_rows_are_returned() {
        use sqlx::{Connection, Executor};
        let mut conn = sqlx::SqliteConnection::connect(":memory:").await.unwrap();
        conn.execute("CREATE TABLE pending (id INTEGER); BEGIN; INSERT INTO pending VALUES (7)").await.unwrap();
        let sql = "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<100001) SELECT x FROM n";
        let (_, rows) = super::collect_query_rows(sqlx::query(sql).fetch(&mut conn), super::sqlite_cell).await.unwrap();
        assert_eq!(rows.len(), 100_001);
        assert_eq!(rows.last().and_then(|row| row.first()).and_then(Option::as_deref), Some("100001"));
        conn.execute("ROLLBACK").await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pending").fetch_one(&mut conn).await.unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn empty_sqlite_result_preserves_column_names() {
        use sqlx::Connection;
        let conn = sqlx::SqliteConnection::connect(":memory:").await.unwrap();
        let result = super::sqlite_query_conn(conn, "SELECT 1 AS value WHERE 0", None, "test").await.unwrap();
        assert_eq!(result.columns, vec!["value"]);
        assert!(result.rows.is_empty());
        assert!(result.is_select);
    }

    #[test]
    fn mysql_session_script_split_keeps_quoted_semicolons() {
        let sql = "SET @x := 'a;b'; PREPARE s FROM @x; EXECUTE s; DEALLOCATE PREPARE s;";
        assert_eq!(split_mysql_session_script(sql), vec![
            "SET @x := 'a;b'",
            "PREPARE s FROM @x",
            "EXECUTE s",
            "DEALLOCATE PREPARE s",
        ]);
    }

    #[test]
    fn mysql_session_script_split_ignores_comment_semicolons() {
        let sql = "SET @x := 1 /* ; */; -- ;\n EXECUTE s;";
        assert_eq!(split_mysql_session_script(sql), vec![
            "SET @x := 1 /* ; */",
            "-- ;\n EXECUTE s",
        ]);
    }

    #[test]
    fn mysql_user_prepared_statement_commands_use_text_protocol() {
        assert!(needs_text_protocol(r#"PREPARE stmt FROM "SELECT 1 LIMIT 1""#));
        assert!(needs_text_protocol("EXECUTE stmt"));
        assert!(needs_text_protocol("DEALLOCATE PREPARE stmt"));
        assert!(needs_text_protocol("DROP PREPARE stmt"));
        assert!(needs_text_protocol("/* app comment */ PREPARE stmt FROM 'SELECT 1'"));
        assert!(needs_text_protocol("SET @sql = 'SELECT 1'; PREPARE stmt FROM @sql; EXECUTE stmt; DEALLOCATE PREPARE stmt"));
        assert!(needs_text_protocol("DROP PROCEDURE IF EXISTS `db`.`p`"));
        assert!(needs_text_protocol("DROP FUNCTION IF EXISTS `db`.`f`"));
    }

    #[test]
    fn mysql_user_variables_ignore_strings_and_comments() {
        assert!(has_mysql_user_variable("SET @x := 1"));
        assert!(has_mysql_user_variable("SELECT @x"));
        assert!(!has_mysql_user_variable("SELECT 'a@b'"));
        assert!(!has_mysql_user_variable("-- @x\nSELECT 1"));
    }

    #[test]
    fn management_queries_are_query_results_but_not_auto_limited() {
        for sql in [
            "SHOW PROCESSLIST",
            "SHOW FULL PROCESSLIST",
            "DESC users",
            "DESCRIBE users",
            "EXPLAIN SELECT * FROM users",
            "PRAGMA table_info(users)",
        ] {
            assert!(is_query_stmt(sql), "{sql}");
            assert!(!supports_auto_row_limit(sql), "{sql}");
        }
    }

    #[test]
    fn select_queries_support_auto_row_limit_after_comments() {
        assert!(supports_auto_row_limit("SELECT * FROM users"));
        assert!(supports_auto_row_limit("/* app comment */ SELECT * FROM users"));
        assert!(supports_auto_row_limit("-- comment\nWITH x AS (SELECT 1) SELECT * FROM x"));
    }

    #[test]
    fn sqlserver_top_is_not_added_to_management_queries() {
        assert_eq!(apply_sqlserver_row_limit("SHOW PROCESSLIST", Some(200)), ("SHOW PROCESSLIST".to_string(), false));
        assert_eq!(apply_sqlserver_row_limit("EXPLAIN SELECT * FROM users", Some(200)), ("EXPLAIN SELECT * FROM users".to_string(), false));
        assert_eq!(apply_sqlserver_row_limit("SELECT * FROM users", Some(200)), ("SELECT TOP 200 * FROM users".to_string(), true));
    }

    #[test]
    fn test_tag_sql_basic() {
        use super::tag_sql;
        assert_eq!(tag_sql("SELECT 1"), "/* DBTerm */ SELECT 1");
        assert_eq!(tag_sql("UPDATE t SET a=1"), "/* DBTerm */ UPDATE t SET a=1");
        assert_eq!(tag_sql(""), "/* DBTerm */ ");
    }

    #[test]
    fn test_db_conn_cfg_default() {
        use super::DbConnCfg;
        let cfg = DbConnCfg::default();
        assert_eq!(cfg.connect_timeout, 0);
        assert_eq!(cfg.encoding, "");
        assert_eq!(cfg.ssl_mode, "");
        assert!(!cfg.ssh_tunnel);
        // sqlite_foreign_keys使用default_true，但Default::default()会得到false
        assert!(!cfg.sqlite_foreign_keys);
    }

    #[tokio::test]
    async fn malformed_db_options_never_fall_back_to_direct_or_writable(){
        use super::{ConnConfig,mysql_connect,pg_connect,sqlite_url};
        let make=|kind:&str,extra:serde_json::Value|serde_json::from_value::<ConnConfig>(serde_json::json!({"id":"malformed-fixture","name":"test","type":kind,"host":"127.0.0.1","port":1,"filePath":"/tmp/dbterm-never-open.sqlite","extraJson":extra.to_string(),"useSsl":false,"createdAt":0,"updatedAt":0})).unwrap();
        let mysql=make("mysql",serde_json::json!({"sshTunnel":true,"sshPort":"invalid"}));
        let error=mysql_connect(&mysql,None).await.err().expect("malformed MySQL config must reject");assert_eq!(error,"数据库连接配置格式错误，已拒绝连接；请检查连接设置");
        let pg=make("postgres",serde_json::json!({"sshTunnel":true,"encoding":42}));
        let error=pg_connect(&pg,None).await.err().expect("malformed PG config must reject");assert_eq!(error,"数据库连接配置格式错误，已拒绝连接；请检查连接设置");
        let sqlite=make("sqlite",serde_json::json!({"sqliteReadonly":true,"encoding":42}));
        assert!(sqlite_url(&sqlite).is_err(),"malformed config must not remove SQLite readonly");
    }

    #[test]
    fn query_tunnel_credential_lookup_is_fail_closed_and_auth_aware(){
        use super::DbConnCfg;
        let cfg=DbConnCfg{ssh_auth_type:"password".into(),..Default::default()};
        assert!(cfg.tunnel_password_with("fixture",|_|Err("fixture unavailable".into())).is_err());
        for auth in ["agent","none"]{let cfg=DbConnCfg{ssh_auth_type:auth.into(),..Default::default()};assert!(cfg.tunnel_password_with("fixture",|_|panic!("unused credential lookup")).unwrap().is_empty());}
        for auth in ["password","key","mfa"]{let cfg=DbConnCfg{ssh_auth_type:auth.into(),..Default::default()};let password=cfg.tunnel_password_with("fixture",|key|{assert_eq!(key,"fixture::ssh-tunnel");Ok(Some("fixture-saved".into()))}).unwrap();assert!(password=="fixture-saved");}
        let cfg=DbConnCfg{ssh_auth_type:"key".into(),..Default::default()};assert!(cfg.tunnel_password_with("fixture",|_|Ok(None)).unwrap().is_empty());
    }
    #[test]
    fn query_config_rejects_nonobjects_and_preserves_valid_options(){
        let mut config:super::ConnConfig=serde_json::from_value(serde_json::json!({"id":"parse-fixture","name":"test","type":"sqlite","useSsl":false,"createdAt":0,"updatedAt":0})).unwrap();
        for raw in ["{","[]","null","42","{\"sqliteReadonly\":\"yes\"}"]{config.extra_json=Some(raw.into());assert!(super::DbConnCfg::from_config(&config).is_err());}
        for raw in [None,Some(""),Some("  "),Some("{}")]{config.extra_json=raw.map(str::to_string);assert!(super::DbConnCfg::from_config(&config).is_ok());}
        config.extra_json=Some("{\"sshTunnel\":true,\"sshPort\":22,\"sqliteReadonly\":true}".into());let cfg=super::DbConnCfg::from_config(&config).unwrap();assert!(cfg.ssh_tunnel);assert_eq!(cfg.ssh_port,22);assert!(cfg.sqlite_readonly);
    }
    #[tokio::test]
    async fn malformed_pg_options_reject_before_direct_connection(){
        let config:super::ConnConfig=serde_json::from_value(serde_json::json!({"id":"pg-malformed-fixture","name":"test","type":"postgres","host":"127.0.0.1","port":1,"extraJson":"{\"sshTunnel\":true,\"encoding\":42}","useSsl":false,"createdAt":0,"updatedAt":0})).unwrap();
        let error=super::pg_connect(&config,None).await.err().unwrap();assert_eq!(error,"数据库连接配置格式错误，已拒绝连接；请检查连接设置");
    }
    #[test]
    fn malformed_sqlite_options_cannot_discard_readonly(){
        let config:super::ConnConfig=serde_json::from_value(serde_json::json!({"id":"sqlite-malformed-fixture","name":"test","type":"sqlite","filePath":"/tmp/dbterm-never-open.sqlite","extraJson":"{\"sqliteReadonly\":true,\"encoding\":42}","useSsl":false,"createdAt":0,"updatedAt":0})).unwrap();
        assert!(super::sqlite_url(&config).is_err(),"invalid option must not silently discard requested readonly");
    }

    #[test]
    fn test_db_conn_cfg_timeout_clamping() {
        use super::DbConnCfg;
        use std::time::Duration;

        let cfg1 = DbConnCfg { connect_timeout: 0, ..Default::default() };
        assert_eq!(cfg1.timeout(), Duration::from_secs(30)); // 默认30秒

        let cfg2 = DbConnCfg { connect_timeout: 1, ..Default::default() };
        assert_eq!(cfg2.timeout(), Duration::from_secs(3)); // 最小3秒

        let cfg3 = DbConnCfg { connect_timeout: 60, ..Default::default() };
        assert_eq!(cfg3.timeout(), Duration::from_secs(60)); // 正常值

        let cfg4 = DbConnCfg { connect_timeout: 500, ..Default::default() };
        assert_eq!(cfg4.timeout(), Duration::from_secs(300)); // 最大300秒
    }

    #[test]
    fn test_db_conn_cfg_tunnel_password() {
        use super::DbConnCfg;

        let cfg1 = DbConnCfg {
            ssh_password: "explicit-pass".to_string(),
            ..Default::default()
        };
        assert_eq!(cfg1.tunnel_password_with("test-conn",|_|panic!("legacy must bypass lookup")).unwrap(), "explicit-pass");

        // 空密码时应该尝试从keychain读取（这里会返回空，因为没有设置）
        let cfg2 = DbConnCfg::default();
        assert_eq!(cfg2.tunnel_password_with("fixture",|_|Ok(None)).unwrap(), "");
    }

    #[test]
    fn test_mysql_pwd_ext_empty_password() {
        use sqlx::mysql::MySqlConnectOptions;
        use super::MySqlPwdExt;

        // 空密码不应该调用password方法
        let opts = MySqlConnectOptions::new()
            .host("localhost")
            .username("root")
            .password_opt("");

        // 这里只是验证可以构造，实际密码处理在连接时
        assert_eq!(format!("{:?}", opts).contains("password"), true);
    }

    #[test]
    fn test_mysql_pwd_ext_non_empty_password() {
        use sqlx::mysql::MySqlConnectOptions;
        use super::MySqlPwdExt;

        let opts = MySqlConnectOptions::new()
            .host("localhost")
            .username("root")
            .password_opt("test123");

        assert_eq!(format!("{:?}", opts).contains("password"), true);
    }

    #[test]
    fn test_invalidate_mysql_pool() {
        use super::invalidate_mysql_pool;
        // 测试invalidate函数不会panic
        invalidate_mysql_pool("test-conn-id");
        // 多次调用应该安全
        invalidate_mysql_pool("test-conn-id");
        invalidate_mysql_pool("another-id");
    }

    #[test]
    fn test_invalidate_pg_pool() {
        use super::invalidate_pg_pool;
        invalidate_pg_pool("test-pg-id");
        invalidate_pg_pool("test-pg-id");
    }

    #[test]
    fn test_invalidate_sqlite_pool() {
        use super::invalidate_sqlite_pool;
        invalidate_sqlite_pool("test-sqlite-id");
        invalidate_sqlite_pool("test-sqlite-id");
    }

    #[test]
    fn test_validate_cancel_token_valid() {
        use super::validate_cancel_token;
        assert!(validate_cancel_token(Some("validtoken123")).is_ok());
        assert!(validate_cancel_token(Some("a")).is_ok()); // 单字符也可以
        assert!(validate_cancel_token(Some("ABC123def")).is_ok());
        assert!(validate_cancel_token(None).is_ok()); // None也是有效的
    }

    #[test]
    fn test_validate_cancel_token_invalid() {
        use super::validate_cancel_token;
        assert!(validate_cancel_token(Some("")).is_err());
        assert!(validate_cancel_token(Some("token-with-dash")).is_err()); // 只允许字母数字
        assert!(validate_cancel_token(Some("token.dot")).is_err());
        assert!(validate_cancel_token(Some("token with space")).is_err());
        assert!(validate_cancel_token(Some("token\nwith\nnewline")).is_err());
    }
}

#[cfg(test)]
fn mysql_admin_statements(sql: &str, trigger_context: bool) -> Vec<String> {
    mysql::admin_statements(sql, trigger_context)
}

/// 按列索引提取字符串，兼容 VARCHAR / binary-charset / BLOB 返回
// ── Postgres ──────────────────────────────────────────────────────────────────

// ── SQLite ────────────────────────────────────────────────────────────────────

#[cfg(test)]
pub(crate) async fn sqlite_query_conn(
    conn: sqlx::sqlite::SqliteConnection,
    sql: &str,
    cancel_token: Option<&str>,
    owner_id: &str,
) -> Result<QueryResult, String> {
    sqlite::query_conn(conn, sql, cancel_token, owner_id).await
}

pub(crate) fn pg_cell(row: &sqlx::postgres::PgRow, i: usize) -> Option<String> {
    postgres::cell(row, i)
}

pub(crate) fn sqlite_cell(row: &sqlx::sqlite::SqliteRow, i: usize) -> Option<String> {
    sqlite::cell(row, i)
}

// ── 表结构 ────────────────────────────────────────────────────────────────────

#[cfg(test)]
async fn sqlite_tables(pool: &sqlx::SqlitePool) -> Result<Vec<TableInfo>, String> {
    sqlite::tables(pool).await
}

#[cfg(test)]
async fn sqlite_tables_meta(pool: &sqlx::SqlitePool) -> Result<Vec<TableMetaInfo>, String> {
    sqlite::tables_meta(pool).await
}

#[cfg(test)]
async fn sqlite_columns(pool: &sqlx::SqlitePool, table: &str) -> Result<Vec<ColumnInfo>, String> {
    sqlite::columns(pool, table).await
}

#[cfg(test)]
async fn sqlite_ddl(url: &str, table: &str) -> Result<String, String> {
    sqlite::ddl(url, table).await
}

// ── Routines ──────────────────────────────────────────────────────────────────

// ── DDL ───────────────────────────────────────────────────────────────────────

// ── 表元数据 helpers ──────────────────────────────────────────────────────────

async fn duck_tables_meta(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<Vec<TableMetaInfo>, String> {
    duckdb::tables_meta(id, config, schema, duck_pool, registry).await
}

// ClickHouse 表元数据：取自 system.tables（行数 / 磁盘字节 / 引擎 / 注释 / 修改时间）。
// engine 以 View 结尾即视图（普通视图 / 物化视图），前端据 tableType 拆分「表 / 视图」。
async fn ch_tables_meta(config: &ConnConfig, password: Option<&str>, schema: &str)
    -> Result<Vec<TableMetaInfo>, String>
{
    clickhouse::tables_meta(config, password, schema).await
}

#[cfg(test)]
#[path = "sqlite_query_performance_tests.rs"]
mod sqlite_query_performance_tests;
