use super::*;
use crate::tracing_utils::Timer;
use tracing::{info, warn};

pub(crate) fn tls_mode(config: &ConnConfig, explicit: &str) -> Result<sqlx::postgres::PgSslMode, String> {
    use sqlx::postgres::PgSslMode;
    Ok(match super::resolve_sql_tls_mode(config, explicit)? {
        "require" => PgSslMode::Require,
        "verify-ca" => PgSslMode::VerifyCa,
        "verify-full" => PgSslMode::VerifyFull,
        _ => PgSslMode::Disable,
    })
}

pub(super) struct CachedPgPool {
    pub(super) pool: sqlx::postgres::PgPool,
    pub(super) identity: [u8; 32],
    pub(super) last_used: std::time::Instant,
    pub(super) _tunnel: Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
}

pub(super) fn pool_reg() -> &'static std::sync::Mutex<std::collections::HashMap<String, CachedPgPool>> {
    static POOLS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, CachedPgPool>>> = std::sync::OnceLock::new();
    POOLS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub(super) fn invalidate_pool(id: &str) {
    if let Ok(mut pools) = pool_reg().lock() { pools.remove(id); }
}

pub(super) fn reap_idle_pools(now: std::time::Instant) {
    pool_reg().lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        .retain(|_, cached| now.saturating_duration_since(cached.last_used) < super::QUERY_POOL_CACHE_IDLE);
}

#[instrument(skip(config, password), fields(conn_id = %config.id))]
pub(super) async fn pool(config: &ConnConfig, password: Option<&str>) -> Result<sqlx::postgres::PgPool, String> {
    super::start_query_pool_maintenance();
    let _timer = Timer::new("pg_pool");
    let cfg = DbConnCfg::from_config(config)?;
    super::validate_read_only_init_sql(&cfg, config.read_only == Some(true))?;
    let tls_mode = tls_mode(config, &cfg.ssl_mode)?;
    let tunnel_password = if cfg.ssh_tunnel { cfg.tunnel_password(&config.id)? } else { String::new() };
    let identity = super::pool_identity::identity(config, password, &tunnel_password)?;
    let build_lock = super::pool_build_lock(&config.id).await;
    let _build_guard = build_lock.lock().await;
    {
        let mut pools = pool_reg().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(cached) = pools.get_mut(&config.id) {
            if cached.identity == identity && !cached.pool.is_closed()
                && cached._tunnel.as_ref().map_or(true, |tunnel| tunnel.is_alive())
            {
                info!("Reusing existing PostgreSQL pool");
                cached.last_used = std::time::Instant::now();
                return Ok(cached.pool.clone());
            }
            warn!("PostgreSQL pool tunnel dead, rebuilding");
        }
    }
    invalidate_pool(&config.id);
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use crate::{db_tunnel::{DbTunnel, DbTunnelCfg}, tester::expand_home};
    let user = config.username.as_deref().unwrap_or("postgres");
    let db = config.database.as_deref().unwrap_or("postgres");
    let pwd = password.unwrap_or("");
    let tunnel: Option<std::sync::Arc<DbTunnel>>;
    let (host, port) = if cfg.ssh_tunnel {
        let tunnel_cfg = DbTunnelCfg { host: cfg.ssh_host.clone(), port: cfg.ssh_port,
            user: cfg.ssh_user.clone(), auth_type: cfg.ssh_auth_type.clone(),
            password: tunnel_password, key_path: cfg.ssh_key_path.clone() };
        let opened = DbTunnel::open_shared(&config.id, &tunnel_cfg,
            config.host.as_deref().unwrap_or("127.0.0.1"), config.port.unwrap_or(5432)).await?;
        let local_port = opened.local_port;
        tunnel = Some(opened);
        ("127.0.0.1".to_string(), local_port)
    } else {
        tunnel = None;
        (config.host.as_deref().unwrap_or("127.0.0.1").to_string(), config.port.unwrap_or(5432))
    };
    let mut opts = PgConnectOptions::new().host(&host).port(port).username(user).password(pwd).database(db);
    opts = opts.ssl_mode(tls_mode);
    if !cfg.ssl_ca.is_empty() { opts = opts.ssl_root_cert(expand_home(&cfg.ssl_ca)); }
    if !cfg.ssl_cert.is_empty() { opts = opts.ssl_client_cert(expand_home(&cfg.ssl_cert)); }
    if !cfg.ssl_key.is_empty() { opts = opts.ssl_client_key(expand_home(&cfg.ssl_key)); }
    let search_sql: Option<String> = if cfg.pg_search_path.is_empty() { None } else {
        let mut parts = Vec::new();
        for schema in cfg.pg_search_path.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if schema == "$user" { parts.push("\"$user\"".to_string()); }
            else if schema.len() <= 128 && schema.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
                parts.push(format!("\"{}\"", schema.replace('"', "\"\"")));
            } else { log::warn!("search_path 含非法 schema 名 '{schema}'，已跳过"); }
        }
        if parts.is_empty() { None } else { Some(format!("SET search_path TO {}", parts.join(", "))) }
    };
    let read_only = config.read_only == Some(true);
    let init_sql = cfg.init_sql.clone();
    let pool_tunnel = tunnel.clone();
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .idle_timeout(Some(super::QUERY_POOL_CACHE_IDLE))
        .acquire_timeout(cfg.timeout())
        .after_connect(move |conn, _meta| {
            let _keep_tunnel = &pool_tunnel;
            let (search_sql, init_sql) = (search_sql.clone(), init_sql.clone());
            Box::pin(async move {
                if read_only { sqlx::query("SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY").execute(&mut *conn).await?; }
                if let Some(sql) = &search_sql { let _ = sqlx::query(sql).execute(&mut *conn).await; }
                for stmt in init_sql.split(';').map(str::trim).filter(|s| !s.is_empty() && !s.starts_with("--")) {
                    sqlx::query(stmt).execute(&mut *conn).await?;
                }
                Ok(())
            })
        })
        .connect_lazy_with(opts);
    pool_reg().lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(config.id.clone(), CachedPgPool { pool: pool.clone(), identity,
            last_used: std::time::Instant::now(), _tunnel: tunnel });
    Ok(pool)
}

pub(super) fn selected_search_path(config: &ConnConfig) -> Result<Option<String>, String> {
    const SELECTED_QUERY_SCHEMA: &str = "__dbtermSelectedQuerySchema";
    let Some(raw) = config.extra_json.as_deref() else { return Ok(None); };
    let extra: serde_json::Value = serde_json::from_str(raw).map_err(|_| "连接扩展配置无效".to_string())?;
    let Some(value) = extra.get(SELECTED_QUERY_SCHEMA) else { return Ok(None); };
    let schema = value.as_str().ok_or_else(|| "查询 schema 配置无效".to_string())?;
    super::validate_ident(schema)?;
    Ok(Some(super::sql_ident::quote_double(schema)))
}

pub(super) async fn connect(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<(sqlx::postgres::PgConnection, Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>), String> {
    let _timer = Timer::new("pg_connect");
    use sqlx::{postgres::PgConnectOptions, ConnectOptions};
    use crate::db_tunnel::{DbTunnel, DbTunnelCfg};
    use crate::tester::expand_home;
    let cfg = DbConnCfg::from_config(config)?;
    super::validate_read_only_init_sql(&cfg, config.read_only == Some(true))?;
    let tls_mode = tls_mode(config, &cfg.ssl_mode)?;
    let user = config.username.as_deref().unwrap_or("postgres");
    let db = config.database.as_deref().unwrap_or("postgres");
    let pwd = password.unwrap_or("");
    let tunnel: Option<std::sync::Arc<DbTunnel>>;
    let (host, port) = if cfg.ssh_tunnel {
        let tunnel_cfg = DbTunnelCfg {
            host: cfg.ssh_host.clone(), port: cfg.ssh_port, user: cfg.ssh_user.clone(),
            auth_type: cfg.ssh_auth_type.clone(), password: cfg.tunnel_password(&config.id)?,
            key_path: cfg.ssh_key_path.clone(),
        };
        let opened = DbTunnel::open_shared(&config.id, &tunnel_cfg,
            config.host.as_deref().unwrap_or("127.0.0.1"), config.port.unwrap_or(5432)).await?;
        let local_port = opened.local_port;
        tunnel = Some(opened);
        ("127.0.0.1".to_string(), local_port)
    } else {
        tunnel = None;
        (config.host.as_deref().unwrap_or("127.0.0.1").to_string(), config.port.unwrap_or(5432))
    };
    let mut opts = PgConnectOptions::new().host(&host).port(port).username(user).password(pwd).database(db);
    opts = opts.ssl_mode(tls_mode);
    if !cfg.ssl_ca.is_empty() { opts = opts.ssl_root_cert(expand_home(&cfg.ssl_ca)); }
    if !cfg.ssl_cert.is_empty() { opts = opts.ssl_client_cert(expand_home(&cfg.ssl_cert)); }
    if !cfg.ssl_key.is_empty() { opts = opts.ssl_client_key(expand_home(&cfg.ssl_key)); }
    let mut conn = tokio::time::timeout(cfg.timeout(), opts.connect()).await
        .map_err(|_| "连接超时".to_string())?
        .map_err(|e| format!("连接失败: {e}"))?;
    let app_name = if cfg.pg_app_name.is_empty() { "DBTerm" } else { &cfg.pg_app_name };
    let _ = sqlx::query(&format!("SET application_name = '{}'", app_name.replace('\'', "''")))
        .execute(&mut conn).await;
    if config.read_only == Some(true) {
        sqlx::query("SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY")
            .execute(&mut conn).await
            .map_err(|e| format!("设置只读会话失败: {e}"))?;
    }
    if !cfg.pg_search_path.is_empty() {
        let mut safe_parts = Vec::new();
        for schema in cfg.pg_search_path.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if schema == "$user" { safe_parts.push("\"$user\"".to_string()); }
            else if schema.len() <= 128 && schema.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
                safe_parts.push(format!("\"{}\"", schema.replace('"', "\"\"")));
            } else { log::warn!("search_path 含非法 schema 名 '{schema}'，已跳过"); }
        }
        if !safe_parts.is_empty() {
            let _ = sqlx::query(&format!("SET search_path TO {}", safe_parts.join(", ")))
                .execute(&mut conn).await;
        }
    }
    for stmt in cfg.init_sql.split(';').map(str::trim)
        .filter(|stmt| !stmt.is_empty() && !stmt.starts_with("--"))
    {
        sqlx::query(stmt).execute(&mut conn).await
            .map_err(|e| format!("初始化 SQL 失败 [{stmt}]: {e}"))?;
    }
    Ok((conn, tunnel))
}

pub(super) async fn query(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
    cancel_token: Option<&str>,
) -> Result<QueryResult, String> {
    query_inner(config, password, sql, cancel_token, None).await
}

pub(super) async fn query_with_sink(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
    cancel_token: Option<&str>,
    rows_sink: &mut super::QueryRowSink,
) -> Result<QueryResult, String> {
    query_inner(config, password, sql, cancel_token, Some(rows_sink)).await
}

async fn query_inner(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
    cancel_token: Option<&str>,
    mut rows_sink: Option<&mut super::QueryRowSink>,
) -> Result<QueryResult, String> {
    use sqlx::Column;
    let tagged = super::tag_sql(sql);
    let pool = pool(config, password).await?;
    let mut conn = super::QueryLease::new(pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?);
    let start = Instant::now();

    let token = cancel_token.map(str::to_string);
    let registration = token.as_ref().map(|t| super::abort_register_for(t, &config.id)).transpose()?;
    let (_abort_guard, abort_rx) = registration.map_or((None, None), |(guard, rx)| (Some(guard), Some(rx)));
    let pg_cancel = conn.cancel_token();
    let run = async {
        if let Some(path) = selected_search_path(config)? {
            sqlx::query("SELECT set_config('search_path', $1, false)").bind(path)
                .execute(&mut *conn).await.map_err(|e| format!("选择查询 schema 失败: {e}"))?;
        }
        if super::is_query_stmt(sql) {
            let (mut columns, data) = super::collect_query_rows_with_sink(
                sqlx::query(&tagged).fetch(&mut *conn), cell, rows_sink.as_deref_mut(),
            ).await?;
            if columns.is_empty() {
                use sqlx::Executor;
                columns = (&mut *conn).describe(&tagged).await
                    .map(|d| d.columns().iter().map(|c| c.name().to_string()).collect())
                    .unwrap_or_default();
            }
            Ok(QueryResult { columns, rows: data, rows_affected: 0,
                execution_time_ms: start.elapsed().as_millis() as u64,
                truncated: false, is_select: true })
        } else {
            sqlx::Executor::execute(&mut *conn, tagged.as_str()).await
                .map(|res| QueryResult { columns: vec![], rows: vec![],
                    rows_affected: res.rows_affected(),
                    execution_time_ms: start.elapsed().as_millis() as u64,
                    truncated: false, is_select: false })
                .map_err(|e| format!("执行失败: {e}"))
        }
    };

    let result = if let Some(rx) = abort_rx {
        super::super::pg_cancel::run(run, rx, pg_cancel).await.0
    } else {
        run.await
    };

    if result.is_ok() { conn.mark_complete(); }
    result
}

pub(crate) fn cell(row: &sqlx::postgres::PgRow, i: usize) -> Option<String> {
    use sqlx::Row;
    if matches!(row.try_get::<Option<String>, _>(i), Ok(None)) { return None; }
    None
        .or_else(|| row.try_get::<bool, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<i16, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<i32, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<i64, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<f32, _>(i).ok().map(super::super::db_extra::fmt_f32))
        .or_else(|| row.try_get::<f64, _>(i).ok().map(super::super::db_extra::fmt_f64))
        .or_else(|| row.try_get::<chrono::NaiveDate, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<chrono::NaiveDateTime, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<chrono::NaiveTime, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<chrono::DateTime<chrono::Utc>, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<String, _>(i).ok())
        .or_else(|| row.try_get::<Vec<u8>, _>(i).ok().map(|b| format!("0x{}", hex::encode(b))))
        .or(Some("(bin)".to_string()))
}

pub(super) async fn schemas(config: &ConnConfig, password: Option<&str>) -> Result<Vec<String>, String> {
    use sqlx::Row;
    let pool = pool(config, password).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?;
    let rows = sqlx::query(
        "SELECT schema_name FROM information_schema.schemata \
         WHERE schema_name NOT LIKE 'pg_%' \
           AND schema_name != 'information_schema' \
         ORDER BY schema_name",
    )
    .fetch_all(&mut *conn).await
    .map_err(|e| format!("获取 schema 列表失败: {e}"))?;
    Ok(rows.iter().filter_map(|r| r.try_get::<String, _>(0).ok()).collect())
}

pub(super) async fn tables(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<TableInfo>, String> {
    use sqlx::Row;
    let pool = pool(config, password).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?;
    let rows = sqlx::query(
        "SELECT table_name, table_type \
         FROM information_schema.tables \
         WHERE table_schema = $1 \
         ORDER BY table_name",
    )
    .bind(schema)
    .fetch_all(&mut *conn).await
    .map_err(|e| format!("获取表列表失败: {e}"))?;
    Ok(rows.iter().filter_map(|r| {
        let name = r.try_get::<String, _>(0).ok()?;
        let kind = r.try_get::<String, _>(1).unwrap_or_default();
        Some(TableInfo { name, is_view: kind == "VIEW" })
    }).collect())
}

pub(super) async fn columns(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<Vec<ColumnInfo>, String> {
    use sqlx::Row;
    let pool = pool(config, password).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?;
    let rows = sqlx::query(
        "SELECT c.column_name, c.data_type, c.is_nullable, c.column_default, \
                COALESCE(( \
                  SELECT 'PRI' FROM information_schema.table_constraints tc \
                  JOIN information_schema.key_column_usage kcu \
                    ON tc.constraint_name = kcu.constraint_name AND tc.table_schema = kcu.table_schema \
                  WHERE tc.constraint_type = 'PRIMARY KEY' \
                    AND tc.table_schema = c.table_schema AND tc.table_name = c.table_name \
                    AND kcu.column_name = c.column_name \
                  LIMIT 1), '') AS col_key \
         FROM information_schema.columns c \
         WHERE c.table_schema = $1 AND c.table_name = $2 \
         ORDER BY c.ordinal_position",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(&mut *conn).await
    .map_err(|e| format!("获取列信息失败: {e}"))?;
    Ok(rows.iter().filter_map(|r| Some(ColumnInfo {
        name: r.try_get::<String, _>(0).ok()?,
        data_type: r.try_get::<String, _>(1).unwrap_or_default(),
        nullable: r.try_get::<String, _>(2).map(|v| v == "YES").unwrap_or(false),
        key: r.try_get::<String, _>(4).unwrap_or_default(),
        default_value: r.try_get::<Option<String>, _>(3).ok().flatten(),
    })).collect())
}

pub(super) async fn schema_columns(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
    use sqlx::Row;
    let pool = pool(config, password).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?;
    let rows = sqlx::query(
        "SELECT table_name, column_name FROM information_schema.columns \
         WHERE table_schema = $1 ORDER BY table_name, ordinal_position",
    ).bind(schema).fetch_all(&mut *conn).await
     .map_err(|e| format!("获取列信息失败: {e}"))?;
    let mut map = std::collections::HashMap::new();
    for row in &rows {
        if let (Ok(table), Ok(column)) = (row.try_get::<String, _>(0), row.try_get::<String, _>(1)) {
            map.entry(table).or_insert_with(Vec::new).push(column);
        }
    }
    Ok(map)
}

pub(super) async fn routines(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<RoutineInfo>, String> {
    use sqlx::Row;
    let pool = pool(config, password).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?;
    let rows = sqlx::query(
        "SELECT p.proname, \
                CASE p.prokind WHEN 'p' THEN 'PROCEDURE' ELSE 'FUNCTION' END \
         FROM pg_proc p \
         JOIN pg_namespace n ON n.oid = p.pronamespace \
         WHERE n.nspname = $1 AND p.prokind IN ('f','p') \
         ORDER BY 2, 1",
    ).bind(schema).fetch_all(&mut *conn).await
     .map_err(|e| format!("获取例程失败: {e}"))?;
    Ok(rows.iter().filter_map(|r| Some(RoutineInfo {
        name: r.try_get::<String, _>(0).ok()?,
        routine_type: r.try_get::<String, _>(1).unwrap_or_default(),
    })).collect())
}

pub(super) async fn routine_ddl(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    name: &str,
) -> Result<String, String> {
    use sqlx::Row;
    let pool = pool(config, password).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?;
    let schema = if schema.is_empty() { "public" } else { schema };
    let row = sqlx::query(
        "SELECT pg_get_functiondef(p.oid) FROM pg_proc p \
         JOIN pg_namespace n ON n.oid = p.pronamespace \
         WHERE n.nspname = $1 AND p.proname = $2 ORDER BY p.oid LIMIT 1",
    ).bind(schema).bind(name).fetch_optional(&mut *conn).await
     .map_err(|e| format!("获取定义失败: {e}"))?;
    match row {
        Some(row) => Ok(row.try_get::<String, _>(0).unwrap_or_default()),
        None => Err(format!("未找到函数/存储过程 {name} 的定义")),
    }
}

pub(super) async fn tables_meta(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<TableMetaInfo>, String> {
    use sqlx::Row;
    let pool = pool(config, password).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?;
    let rows = sqlx::query(
        "SELECT t.table_name, \
         COALESCE((SELECT obj_description(c.oid) \
           FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace \
           WHERE c.relname=t.table_name AND n.nspname=t.table_schema LIMIT 1), '') as comment, \
         COALESCE((SELECT s.n_live_tup FROM pg_stat_user_tables s \
           WHERE s.relname=t.table_name AND s.schemaname=t.table_schema LIMIT 1), 0)::bigint, \
         0::bigint, 0::bigint, NULL::bigint, '' as engine, '' as charset, \
         NULL::text, NULL::text, t.table_type \
         FROM information_schema.tables t WHERE t.table_schema=$1 ORDER BY t.table_name",
    ).bind(schema).fetch_all(&mut *conn).await
     .map_err(|e| format!("获取表元数据失败: {e}"))?;

    Ok(rows.iter().filter_map(|r| {
        let name = r.try_get::<String, _>(0).ok()?;
        let comment = r.try_get::<String, _>(1).unwrap_or_default();
        let row_count = r.try_get::<i64, _>(2).unwrap_or(0);
        let data_length = r.try_get::<i64, _>(3).unwrap_or(0);
        let index_length = r.try_get::<i64, _>(4).unwrap_or(0);
        let auto_increment: Option<i64> = r.try_get::<Option<i64>, _>(5).ok().flatten();
        let engine = r.try_get::<String, _>(6).unwrap_or_default();
        let charset = r.try_get::<String, _>(7).unwrap_or_default();
        let updated_at: Option<String> = r.try_get::<Option<String>, _>(8).ok().flatten();
        let created_at: Option<String> = r.try_get::<Option<String>, _>(9).ok().flatten();
        let table_type = r.try_get::<String, _>(10).unwrap_or_else(|_| "BASE TABLE".to_string());
        Some(TableMetaInfo { name, comment, row_count, data_length, index_length,
            auto_increment, engine, charset, updated_at, created_at, table_type })
    }).collect())
}

pub(super) async fn table_ddl(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<String, String> {
    use sqlx::Row;
    let (mut conn, _tunnel) = connect(config, password).await?;

    if let Ok(Some(row)) = sqlx::query(
        "SELECT c.relkind::text, pg_get_viewdef(c.oid, true) \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('v','m')",
    ).bind(schema).bind(table).fetch_optional(&mut conn).await {
        let kind: String = row.try_get::<String, _>(0).unwrap_or_default();
        let def: String = row.try_get::<String, _>(1).unwrap_or_default();
        let head = if kind == "m" { "CREATE MATERIALIZED VIEW" } else { "CREATE OR REPLACE VIEW" };
        return Ok(format!("{head} \"{schema}\".\"{table}\" AS\n{}", def.trim()));
    }

    let col_rows = sqlx::query(
        "SELECT column_name, \
          CASE \
            WHEN data_type = 'character varying' \
              THEN 'varchar(' || COALESCE(character_maximum_length::text, '') || ')' \
            WHEN data_type = 'character' \
              THEN 'char(' || COALESCE(character_maximum_length::text, '') || ')' \
            WHEN data_type = 'numeric' AND numeric_precision IS NOT NULL \
              THEN 'numeric(' || numeric_precision || ',' || COALESCE(numeric_scale::text,'0') || ')' \
            ELSE data_type \
          END, \
          is_nullable, column_default \
         FROM information_schema.columns \
         WHERE table_schema = $1 AND table_name = $2 \
         ORDER BY ordinal_position",
    ).bind(schema).bind(table).fetch_all(&mut conn).await
     .map_err(|e| format!("获取列信息失败: {e}"))?;

    if col_rows.is_empty() {
        return Err(format!("表 {schema}.{table} 不存在"));
    }

    let cols: Vec<String> = col_rows.iter().filter_map(|r| {
        let name = r.try_get::<String, _>(0).ok()?;
        let typ = r.try_get::<String, _>(1).unwrap_or_default();
        let notnull = r.try_get::<String, _>(2).map(|v| v == "NO").unwrap_or(false);
        let def = r.try_get::<Option<String>, _>(3).ok().flatten();
        let mut s = format!("  {name} {typ}");
        if notnull { s.push_str(" NOT NULL"); }
        if let Some(def) = def { s.push_str(&format!(" DEFAULT {def}")); }
        Some(s)
    }).collect();

    let pk_rows = sqlx::query(
        "SELECT kcu.column_name \
         FROM information_schema.table_constraints tc \
         JOIN information_schema.key_column_usage kcu \
           ON tc.constraint_name = kcu.constraint_name \
           AND tc.table_schema   = kcu.table_schema \
         WHERE tc.constraint_type = 'PRIMARY KEY' \
           AND tc.table_schema = $1 AND tc.table_name = $2 \
         ORDER BY kcu.ordinal_position",
    ).bind(schema).bind(table).fetch_all(&mut conn).await.unwrap_or_default();
    let pks: Vec<String> = pk_rows.iter()
        .filter_map(|r| r.try_get::<String, _>(0).ok())
        .map(|c| format!("\"{c}\""))
        .collect();

    let mut parts = cols;
    if !pks.is_empty() {
        parts.push(format!("  PRIMARY KEY ({})", pks.join(", ")));
    }

    let con_rows = sqlx::query(
        "SELECT pg_get_constraintdef(c.oid) \
         FROM pg_constraint c \
         JOIN pg_class t ON t.oid = c.conrelid \
         JOIN pg_namespace n ON n.oid = t.relnamespace \
         WHERE n.nspname = $1 AND t.relname = $2 AND c.contype IN ('f','u','c') \
         ORDER BY c.contype DESC, c.conname",
    ).bind(schema).bind(table).fetch_all(&mut conn).await.unwrap_or_default();
    for r in &con_rows {
        if let Ok(def) = r.try_get::<String, _>(0) {
            parts.push(format!("  {def}"));
        }
    }

    let mut out = format!("CREATE TABLE \"{schema}\".\"{table}\" (\n{}\n);", parts.join(",\n"));
    let idx_rows = sqlx::query(
        "SELECT indexdef FROM pg_indexes \
         WHERE schemaname = $1 AND tablename = $2 \
           AND indexname NOT IN ( \
             SELECT c.conname FROM pg_constraint c \
             JOIN pg_class t ON t.oid = c.conrelid \
             JOIN pg_namespace n ON n.oid = t.relnamespace \
             WHERE n.nspname = $1 AND t.relname = $2 AND c.contype IN ('p','u')) \
         ORDER BY indexname",
    ).bind(schema).bind(table).fetch_all(&mut conn).await.unwrap_or_default();
    for r in &idx_rows {
        if let Ok(def) = r.try_get::<String, _>(0) {
            out.push_str(&format!("\n{def};"));
        }
    }

    if let Ok(Some(r)) = sqlx::query(
        "SELECT obj_description(c.oid, 'pg_class') \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relname = $2",
    ).bind(schema).bind(table).fetch_optional(&mut conn).await {
        if let Ok(Some(comment)) = r.try_get::<Option<String>, _>(0) {
            if !comment.is_empty() {
                out.push_str(&format!("\nCOMMENT ON TABLE \"{schema}\".\"{table}\" IS '{}';", comment.replace('\'', "''")));
            }
        }
    }
    Ok(out)
}

pub(super) async fn update_cells(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    changes: &[CellRowUpdate],
) -> Result<(), String> {
    use sqlx::Connection;
    let (mut conn, _tunnel) = connect(config, password).await?;
    let mut tx = conn.begin().await.map_err(|e| e.to_string())?;
    let result: Result<(), String> = async {
        let schema = if schema.is_empty() { "public" } else { schema };
        let target = format!("{}.{}", super::sql_ident::quote_double(schema), super::sql_ident::quote_double(table));
        let mut column_type_cache = std::collections::HashMap::<String, String>::new();
        for change in changes {
            let expected = super::validate_update_baseline(change)?;
            let predicates = change.pk_columns.iter().enumerate()
                .map(|(i, name)| format!("{}::text IS NOT DISTINCT FROM ${}", super::sql_ident::quote_double(name), i + 1))
                .collect::<Vec<_>>().join(" AND ");
            let lookup = format!(
                "SELECT {} FROM {target} WHERE {predicates} LIMIT 2 FOR UPDATE",
                change.columns.iter().chain(&change.pk_columns).map(|name| super::sql_ident::quote_double(name)).collect::<Vec<_>>().join(",")
            );
            let mut query = sqlx::query(&lookup);
            for value in &change.pk_values { query = query.bind(value.as_deref()); }
            let rows = query.fetch_all(&mut *tx).await.map_err(|e| e.to_string())?;
            if rows.len() != 1 { return Err(super::update_count_err(rows.len() as u64)); }
            for (i, value) in expected.iter().chain(&change.pk_values).enumerate() {
                use sqlx::{Column, Row, TypeInfo, ValueRef};
                let typ = rows[0].columns()[i].type_info().name();
                if !matches!(typ, "BOOL" | "INT2" | "INT4" | "INT8" | "FLOAT4" | "FLOAT8" | "TEXT" | "VARCHAR" | "BPCHAR" | "DATE" | "TIME" | "TIMESTAMP" | "TIMESTAMPTZ") {
                    return Err("字段类型无法恢复精确编辑基线，请使用显式 SQL".into());
                }
                let raw = rows[0].try_get_raw(i).map_err(|e| e.to_string())?;
                if value.is_none() != raw.is_null() || cell(&rows[0], i) != *value {
                    return Err(super::update_conflict());
                }
            }
            let mut types = Vec::new();
            for column in &change.columns {
                if !column_type_cache.contains_key(column) {
                    let (kind, udt): (String, String) = sqlx::query_as(
                        "SELECT data_type, udt_name FROM information_schema.columns WHERE table_schema=$1 AND table_name=$2 AND column_name=$3"
                    ).bind(schema).bind(table).bind(column).fetch_one(&mut *tx).await.map_err(|e| e.to_string())?;
                    let kind = if matches!(kind.as_str(), "ARRAY" | "USER-DEFINED") { super::sql_ident::quote_double(&udt) } else {
                        if !kind.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '(' | ')' | ',')) {
                            return Err("列类型暂不支持批量修改".into());
                        }
                        kind
                    };
                    column_type_cache.insert(column.clone(), kind);
                }
                types.push(column_type_cache.get(column).unwrap().clone());
            }
            let (sql, _) = cell_update_sql(&target, change, &types);
            let mut query = sqlx::query(&sql);
            for value in change.values.iter().chain(&change.pk_values).flatten() { query = query.bind(value); }
            let count = query.execute(&mut *tx).await.map_err(|e| e.to_string())?.rows_affected();
            if count != 1 { return Err(super::update_count_err(count)); }
        }
        Ok(())
    }.await;
    if let Err(error) = result { return Err(super::update_rollback_error(&error, tx.rollback().await)); }
    tx.commit().await.map_err(|e| format!("提交未得到成功确认: {e}；请核查数据库，勿重复写入"))
}

pub(super) fn cell_update_sql(
    target: &str,
    change: &CellRowUpdate,
    pg_types: &[String],
) -> (String, String) {
    let mut index = 0;
    let mut placeholder = || {
        index += 1;
        format!("${index}")
    };
    let set: Vec<String> = change.columns.iter().zip(&change.values).enumerate().map(|(i, (column, value))| {
        let value = if value.is_some() {
            format!("CAST({} AS {})", placeholder(), pg_types[i])
        } else { "NULL".into() };
        format!("{} = {value}", super::sql_ident::quote_double(column))
    }).collect();
    let predicates: Vec<String> = change.pk_columns.iter().zip(&change.pk_values).map(|(column, value)| {
        if value.is_some() { format!("{}::text = {}", super::sql_ident::quote_double(column), placeholder()) }
        else { format!("{} IS NULL", super::sql_ident::quote_double(column)) }
    }).collect();
    let predicate = predicates.join(" AND ");
    (format!("UPDATE {target} SET {} WHERE {predicate}", set.join(", ")), predicate)
}
