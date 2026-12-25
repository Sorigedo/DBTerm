use super::*;
use crate::tracing_utils::Timer;
use tracing::{info, warn};

pub(super) struct CachedSqlitePool {
    pub(super) pool: sqlx::SqlitePool,
    pub(super) identity: [u8; 32],
    pub(super) last_used: std::time::Instant,
}

pub(super) fn pool_reg() -> &'static std::sync::Mutex<std::collections::HashMap<String, CachedSqlitePool>> {
    static POOLS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, CachedSqlitePool>>> = std::sync::OnceLock::new();
    POOLS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub(super) fn invalidate_pool(id: &str) {
    if let Ok(mut pools) = pool_reg().lock() { pools.remove(id); }
}

pub(super) fn reap_idle_pools(now: std::time::Instant) {
    pool_reg().lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        .retain(|_, cached| now.saturating_duration_since(cached.last_used) < super::QUERY_POOL_CACHE_IDLE);
}

#[instrument(skip(config), fields(conn_id = %config.id))]
pub(super) async fn browse_pool(config: &ConnConfig) -> Result<sqlx::SqlitePool, String> {
    super::start_query_pool_maintenance();
    let _timer = Timer::new("sqlite_browse_pool");
    let identity = super::pool_identity::identity(config, None, "")?;
    let build_lock = super::pool_build_lock(&config.id).await;
    let _build_guard = build_lock.lock().await;
    {
        let mut pools = pool_reg().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(cached) = pools.get_mut(&config.id) {
            if cached.identity == identity && !cached.pool.is_closed() {
                info!("Reusing existing SQLite pool");
                cached.last_used = std::time::Instant::now();
                return Ok(cached.pool.clone());
            }
            warn!("SQLite pool closed, rebuilding");
        }
    }
    invalidate_pool(&config.id);
    use sqlx::{sqlite::{SqliteConnectOptions, SqlitePoolOptions}, ConnectOptions};
    use std::str::FromStr;
    let cfg = DbConnCfg::from_config(config)?;
    let url = url(config)?;
    let busy_ms = if cfg.sqlite_busy_timeout == 0 { 5000 } else { cfg.sqlite_busy_timeout };
    let opts = SqliteConnectOptions::from_str(&url)
        .map_err(|e| format!("SQLite URL 解析失败: {e}"))?
        .read_only(true)
        .busy_timeout(Duration::from_millis(busy_ms as u64))
        .foreign_keys(false)
        .log_statements(log::LevelFilter::Off);
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .idle_timeout(Some(super::QUERY_POOL_CACHE_IDLE))
        .connect_lazy_with(opts);
    pool_reg().lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(config.id.clone(), CachedSqlitePool { pool: pool.clone(), identity,
            last_used: std::time::Instant::now() });
    Ok(pool)
}

pub(super) fn url(config: &ConnConfig) -> Result<String, String> {
    let path = config.file_path.as_deref().filter(|s| !s.is_empty())
        .ok_or_else(|| "SQLite 文件路径不能为空".to_string())?;
    if path.contains('?') || path.contains('#') || path.contains('\0') {
        return Err("SQLite 文件路径包含非法字符（?/#/\\0）".to_string());
    }
    let p = std::path::Path::new(path);
    if !p.is_absolute() { return Err("SQLite 文件路径必须是绝对路径".to_string()); }
    let cfg = DbConnCfg::from_config(config)?;
    let readonly = cfg.sqlite_readonly || config.read_only.unwrap_or(false);
    if cfg.sqlite_immutable { Ok(format!("sqlite://{}?immutable=1", path)) }
    else if readonly { Ok(format!("sqlite://{}?mode=ro", path)) }
    else { Ok(format!("sqlite://{path}")) }
}

pub(super) async fn open(config: &ConnConfig) -> Result<sqlx::sqlite::SqliteConnection, String> {
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions};
    use std::str::FromStr;
    let url = url(config)?;
    let cfg = DbConnCfg::from_config(config)?;
    let busy_ms = if cfg.sqlite_busy_timeout == 0 { 5000 } else { cfg.sqlite_busy_timeout };
    let opts = SqliteConnectOptions::from_str(&url)
        .map_err(|e| format!("SQLite URL 解析失败: {e}"))?
        .busy_timeout(std::time::Duration::from_millis(busy_ms as u64))
        .foreign_keys(cfg.sqlite_foreign_keys)
        .log_statements(log::LevelFilter::Off);
    let mut conn = opts.connect().await.map_err(|e| format!("SQLite 连接失败: {e}"))?;
    if cfg.sqlite_readonly || config.read_only.unwrap_or(false) || cfg.sqlite_immutable {
        sqlx::query("PRAGMA query_only=ON").execute(&mut conn).await
            .map_err(|e| format!("设置 query_only 失败: {e}"))?;
    }
    Ok(conn)
}

pub(super) async fn list_objects(config: &ConnConfig) -> Result<super::SqliteExtraObjects, String> {
    use sqlx::{sqlite::SqliteConnection, Connection, Row};
    let url = url(config)?;
    let mut conn = SqliteConnection::connect(&url).await
        .map_err(|e| format!("打开数据库失败: {e}"))?;
    let rows = sqlx::query(
        "SELECT type, name, tbl_name FROM sqlite_master \
         WHERE type IN ('index','trigger') AND name NOT LIKE 'sqlite_%' \
         ORDER BY type, tbl_name, name",
    ).fetch_all(&mut conn).await.map_err(|e| format!("查询对象列表失败: {e}"))?;
    let mut indexes = vec![];
    let mut triggers = vec![];
    for row in &rows {
        let kind: String = row.try_get(0).unwrap_or_default();
        let name: String = row.try_get(1).unwrap_or_default();
        let tbl_name: String = row.try_get(2).unwrap_or_default();
        let object = super::SqliteExtraObject { name, tbl_name };
        match kind.as_str() {
            "index" => indexes.push(object),
            "trigger" => triggers.push(object),
            _ => {}
        }
    }
    Ok(super::SqliteExtraObjects { indexes, triggers })
}

pub(super) async fn table_flags(config: &ConnConfig, table: &str) -> Result<super::SqliteTableFlags, String> {
    use sqlx::{sqlite::SqliteConnection, Connection, Row};
    let url = url(config)?;
    let mut conn = SqliteConnection::connect(&url).await
        .map_err(|e| format!("打开数据库失败: {e}"))?;
    let tl_sql = format!("PRAGMA table_list(\"{}\")", table.replace('"', "\"\""));
    if let Ok(rows) = sqlx::query(&tl_sql).fetch_all(&mut conn).await {
        for row in &rows {
            let name: String = row.try_get("name").unwrap_or_default();
            if name == table {
                let wr: i64 = row.try_get("wr").unwrap_or(0);
                let strict: i64 = row.try_get("strict").unwrap_or(0);
                return Ok(super::SqliteTableFlags { is_strict: strict != 0, is_without_rowid: wr != 0 });
            }
        }
    }
    let create_sql: String = sqlx::query(
        "SELECT sql FROM sqlite_master WHERE type='table' AND name=? COLLATE NOCASE",
    ).bind(table).fetch_optional(&mut conn).await
        .map_err(|e| format!("查询失败: {e}"))?
        .and_then(|row| row.try_get::<String, _>(0).ok())
        .unwrap_or_default();
    let is_without_rowid = create_sql.to_ascii_uppercase().contains("WITHOUT ROWID");
    Ok(super::SqliteTableFlags { is_strict: false, is_without_rowid })
}

pub(super) async fn query_conn(
    conn: sqlx::sqlite::SqliteConnection,
    sql: &str,
    cancel_token: Option<&str>,
    owner_id: &str,
) -> Result<QueryResult, String> {
    query_conn_inner(conn, sql, cancel_token, owner_id, None).await
}

pub(super) async fn query_conn_with_sink(
    conn: sqlx::sqlite::SqliteConnection,
    sql: &str,
    cancel_token: Option<&str>,
    owner_id: &str,
    rows_sink: &mut super::QueryRowSink,
) -> Result<QueryResult, String> {
    query_conn_inner(conn, sql, cancel_token, owner_id, Some(rows_sink)).await
}

async fn query_conn_inner(
    mut conn: sqlx::sqlite::SqliteConnection,
    sql: &str,
    cancel_token: Option<&str>,
    owner_id: &str,
    mut rows_sink: Option<&mut super::QueryRowSink>,
) -> Result<QueryResult, String> {
    let start = Instant::now();
    let token = cancel_token.map(str::to_string);
    let registration = token.as_ref().map(|t| super::abort_register_for(t, owner_id)).transpose()?;
    let (_abort_guard, abort_rx) = registration.map_or((None, None), |(guard, rx)| (Some(guard), Some(rx)));

    let run = async {
        if super::is_query_stmt(sql) {
            let (mut columns, data) = super::collect_query_rows_with_sink(
                sqlx::query(sql).fetch(&mut conn), cell, rows_sink.as_deref_mut(),
            ).await?;
            if columns.is_empty() {
                use sqlx::{Executor, Column};
                columns = (&mut conn).describe(sql).await
                    .map(|d| d.columns().iter().map(|c| c.name().to_string()).collect())
                    .unwrap_or_default();
            }
            Ok(QueryResult { columns, rows: data, rows_affected: 0,
                execution_time_ms: start.elapsed().as_millis() as u64,
                truncated: false, is_select: true })
        } else {
            let res = sqlx::query(sql).execute(&mut conn).await
                .map_err(|e| format!("执行失败: {e}"))?;
            Ok(QueryResult { columns: vec![], rows: vec![],
                rows_affected: res.rows_affected(),
                execution_time_ms: start.elapsed().as_millis() as u64,
                truncated: false, is_select: false })
        }
    };

    let result = if let Some(rx) = abort_rx {
        tokio::pin!(run);
        tokio::select! {
            r = &mut run => r,
            _ = rx => Err("已停止等待执行；写入是否生效尚未确认，请核查数据库，勿自动重试".to_string()),
        }
    } else {
        run.await
    };

    result
}

pub(crate) fn cell(row: &sqlx::sqlite::SqliteRow, i: usize) -> Option<String> {
    use sqlx::Row;
    if matches!(row.try_get::<Option<String>, _>(i), Ok(None)) { return None; }
    None
        .or_else(|| row.try_get::<i64, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<f64, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<String, _>(i).ok())
        .or_else(|| row.try_get::<Vec<u8>, _>(i).ok().map(|b| format!("0x{}", hex::encode(b))))
        .or(Some("(bin)".to_string()))
}

pub(super) async fn columns(pool: &sqlx::SqlitePool, table: &str) -> Result<Vec<ColumnInfo>, String> {
    use sqlx::Row;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取 SQLite 连接失败: {e}"))?;
    let escaped = table.replace('"', "\"\"");
    let sql = format!(r#"PRAGMA table_xinfo("{escaped}")"#);
    let rows = sqlx::query(&sql).fetch_all(&mut *conn).await.unwrap_or_else(|_| Vec::new());
    let rows = if rows.is_empty() {
        let sql2 = format!(r#"PRAGMA table_info("{escaped}")"#);
        sqlx::query(&sql2).fetch_all(&mut *conn).await.unwrap_or_default()
    } else { rows };
    Ok(rows.iter().filter_map(|r| {
        let name = r.try_get::<String, _>("name").ok()?;
        let hidden: i64 = r.try_get("hidden").unwrap_or(0);
        if hidden == 3 { return None; }
        let pk = r.try_get::<i64, _>("pk").unwrap_or(0) > 0;
        let key = if pk { "PRI".to_string() }
            else if hidden == 1 { "VIRT".to_string() }
            else if hidden == 2 { "GEN".to_string() }
            else { String::new() };
        Some(ColumnInfo {
            name,
            data_type: r.try_get::<String, _>("type").unwrap_or_default(),
            nullable: r.try_get::<i64, _>("notnull").map(|v| v == 0).unwrap_or(true),
            key,
            default_value: r.try_get::<Option<String>, _>("dflt_value").ok().flatten(),
        })
    }).collect())
}

pub(super) async fn schema_columns(
    config: &ConnConfig,
) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
    use sqlx::Row;
    let pool = browse_pool(config).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取 SQLite 连接失败: {e}"))?;
    let rows = sqlx::query(
        "SELECT m.name AS t, p.name AS c \
         FROM sqlite_master m JOIN pragma_table_info(m.name) p \
         WHERE m.type = 'table' ORDER BY m.name, p.cid",
    ).fetch_all(&mut *conn).await
     .map_err(|e| format!("获取列信息失败: {e}"))?;
    let mut map = std::collections::HashMap::new();
    for row in &rows {
        if let (Ok(table), Ok(column)) = (row.try_get::<String, _>(0), row.try_get::<String, _>(1)) {
            map.entry(table).or_insert_with(Vec::new).push(column);
        }
    }
    Ok(map)
}

pub(super) async fn tables(pool: &sqlx::SqlitePool) -> Result<Vec<TableInfo>, String> {
    use sqlx::Row;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取 SQLite 连接失败: {e}"))?;
    let rows = sqlx::query(
        "SELECT name, type FROM sqlite_master \
         WHERE type IN ('table','view') \
         ORDER BY name",
    )
    .fetch_all(&mut *conn).await
    .map_err(|e| format!("获取表列表失败: {e}"))?;
    Ok(rows.iter().filter_map(|r| {
        let name = r.try_get::<String, _>(0).ok()?;
        let kind = r.try_get::<String, _>(1).unwrap_or_default();
        Some(TableInfo { name, is_view: kind == "view" })
    }).collect())
}

pub(super) async fn tables_for_schema(
    config: &ConnConfig,
    schema: &str,
    attaches: &[(String, String)],
) -> Result<Option<Vec<TableInfo>>, String> {
    if schema.is_empty() || schema == "main" { return Ok(None); }
    let Some((_, path)) = attaches.iter().find(|(alias, _)| alias == schema) else {
        return Err(format!("找不到附加库 '{schema}'"));
    };
    let mut conn = open(config).await?;
    let attach_sql = format!("ATTACH DATABASE '{}' AS \"{}\"",
        path.replace('\'', "''"), schema.replace('"', "\"\""));
    sqlx::query(&attach_sql).execute(&mut conn).await
        .map_err(|e| format!("ATTACH {schema} 失败: {e}"))?;
    use sqlx::Row;
    let rows = sqlx::query(
        &format!("SELECT name, type FROM \"{schema}\".sqlite_master \
                  WHERE type IN ('table','view') ORDER BY name"),
    ).fetch_all(&mut conn).await
        .map_err(|e| format!("获取 {schema} 表列表失败: {e}"))?;
    Ok(Some(rows.iter().filter_map(|row| {
        let name = row.try_get::<String, _>(0).ok()?;
        let kind = row.try_get::<String, _>(1).unwrap_or_default();
        Some(TableInfo { name, is_view: kind == "view" })
    }).collect()))
}

pub(super) async fn ddl(url: &str, table: &str) -> Result<String, String> {
    use sqlx::{sqlite::SqliteConnection, Connection, Row};
    let mut conn = SqliteConnection::connect(url).await
        .map_err(|e| format!("打开数据库失败: {e}"))?;
    let sql = format!(
        "SELECT sql FROM sqlite_master \
         WHERE name = '{}' AND type IN ('table','view')",
        table.replace('\'', "''")
    );
    let row = sqlx::query(&sql).fetch_optional(&mut conn).await
        .map_err(|e| format!("获取 DDL 失败: {e}"))?
        .ok_or_else(|| format!("表 {table} 不存在"))?;
    row.try_get::<String, _>(0).map_err(|e| format!("解析 DDL 失败: {e}"))
}

pub(super) async fn tables_meta(pool: &sqlx::SqlitePool) -> Result<Vec<TableMetaInfo>, String> {
    use sqlx::Row;
    use std::collections::HashMap;
    let tables = tables(pool).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取 SQLite 连接失败: {e}"))?;

    let mut size_by_name: HashMap<String, i64> = HashMap::new();
    if let Ok(rows) = sqlx::query("SELECT name, SUM(pgsize) AS sz FROM dbstat GROUP BY name")
        .fetch_all(&mut *conn).await
    {
        for r in rows {
            if let (Ok(n), Ok(sz)) = (r.try_get::<String, _>(0), r.try_get::<i64, _>(1)) {
                size_by_name.insert(n, sz);
            }
        }
    }
    let mut idx_of_table: HashMap<String, Vec<String>> = HashMap::new();
    if let Ok(rows) = sqlx::query("SELECT name, tbl_name FROM sqlite_master WHERE type='index'")
        .fetch_all(&mut *conn).await
    {
        for r in rows {
            if let (Ok(idx), Ok(tbl)) = (r.try_get::<String, _>(0), r.try_get::<String, _>(1)) {
                idx_of_table.entry(tbl).or_default().push(idx);
            }
        }
    }

    let mut out = Vec::with_capacity(tables.len());
    for t in tables {
        let data_length = *size_by_name.get(&t.name).unwrap_or(&0);
        let index_length: i64 = idx_of_table.get(&t.name)
            .map(|ids| ids.iter().map(|i| size_by_name.get(i).copied().unwrap_or(0)).sum())
            .unwrap_or(0);
        let row_count = if t.is_view { 0 } else {
            let q = format!("SELECT COUNT(*) FROM \"{}\"", t.name.replace('"', "\"\""));
            sqlx::query(&q).fetch_one(&mut *conn).await.ok()
                .and_then(|r| r.try_get::<i64, _>(0).ok()).unwrap_or(0)
        };
        out.push(TableMetaInfo {
            name: t.name,
            comment: String::new(),
            row_count, data_length, index_length, auto_increment: None,
            engine: "SQLite".to_string(), charset: "UTF-8".to_string(),
            updated_at: None, created_at: None,
            table_type: if t.is_view { "VIEW".to_string() } else { "BASE TABLE".to_string() },
        });
    }
    Ok(out)
}

pub(super) async fn update_cells(
    url: &str,
    table: &str,
    changes: &[CellRowUpdate],
) -> Result<(), String> {
    use sqlx::Connection;
    let mut conn = sqlx::sqlite::SqliteConnection::connect(url).await.map_err(|e| e.to_string())?;
    let mut tx = conn.begin().await.map_err(|e| e.to_string())?;
    let result: Result<(), String> = async {
        for change in changes {
            let expected = super::validate_update_baseline(change)?;
            let predicates = change.pk_columns.iter()
                .map(|name| format!("{} IS ?", super::sql_ident::quote_double(name)))
                .collect::<Vec<_>>().join(" AND ");
            let lookup = format!(
                "SELECT {} FROM {} WHERE {predicates} LIMIT 2",
                change.columns.iter().chain(&change.pk_columns).map(|name| super::sql_ident::quote_double(name)).collect::<Vec<_>>().join(","),
                super::sql_ident::quote_double(table)
            );
            let mut query = sqlx::query(&lookup);
            for value in &change.pk_values { query = query.bind(value.as_deref()); }
            let rows = query.fetch_all(&mut *tx).await.map_err(|e| e.to_string())?;
            if rows.len() != 1 { return Err(super::update_count_err(rows.len() as u64)); }
            for (i, value) in expected.iter().chain(&change.pk_values).enumerate() {
                use sqlx::{Row, TypeInfo, ValueRef};
                let raw = rows[0].try_get_raw(i).map_err(|e| e.to_string())?;
                if !matches!(raw.type_info().name(), "NULL" | "INTEGER" | "REAL" | "TEXT") {
                    return Err("字段类型无法恢复精确编辑基线，请使用显式 SQL".into());
                }
                if value.is_none() != raw.is_null() || cell(&rows[0], i) != *value {
                    return Err(super::update_conflict());
                }
            }
            let (sql, _) = cell_update_sql(&super::sql_ident::quote_double(table), change);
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

pub(super) fn cell_update_sql(target: &str, change: &CellRowUpdate) -> (String, String) {
    let placeholder = || "?".to_string();
    let set: Vec<String> = change.columns.iter().zip(&change.values).map(|(column, value)| {
        let value = if value.is_some() { placeholder() } else { "NULL".into() };
        format!("{} = {value}", super::sql_ident::quote_double(column))
    }).collect();
    let predicates: Vec<String> = change.pk_columns.iter().zip(&change.pk_values).map(|(column, value)| {
        if value.is_some() { format!("{} = {}", super::sql_ident::quote_double(column), placeholder()) }
        else { format!("{} IS NULL", super::sql_ident::quote_double(column)) }
    }).collect();
    let predicate = predicates.join(" AND ");
    (format!("UPDATE {target} SET {} WHERE {predicate}", set.join(", ")), predicate)
}

#[cfg(test)]
pub(super) async fn update_cell(
    url: &str,
    table: &str,
    column: &str,
    new_value: Option<String>,
    pk_columns: &[String],
    pk_values: &[Option<String>],
) -> Result<(), String> {
    use sqlx::{sqlite::SqliteConnection, Connection};
    let mut conn = SqliteConnection::connect(url).await
        .map_err(|e| format!("连接失败: {e}"))?;
    let mut tx = conn.begin().await.map_err(|e| format!("开启事务失败: {e}"))?;

    let set_part = if new_value.is_some() { format!("{} = ?", super::sql_ident::quote_double(column)) } else { format!("{} = NULL", super::sql_ident::quote_double(column)) };
    let where_parts: Vec<String> = pk_columns.iter().zip(pk_values)
        .map(|(c, v)| if v.is_some() { format!("{} = ?", super::sql_ident::quote_double(c)) } else { format!("{} IS NULL", super::sql_ident::quote_double(c)) })
        .collect();
    let sql = format!("UPDATE {} SET {set_part} WHERE {}", super::sql_ident::quote_double(table), where_parts.join(" AND "));

    let mut q = sqlx::query(&sql);
    if let Some(v) = &new_value { q = q.bind(v); }
    for v in pk_values.iter().flatten() { q = q.bind(v); }
    let res = match q.execute(&mut *tx).await {
        Ok(res) => res,
        Err(e) => return Err(super::update_rollback_error(&format!("更新失败: {e}"), tx.rollback().await)),
    };

    let n = res.rows_affected();
    if n != 1 {
        return Err(super::update_rollback_error(&super::update_count_err(n), tx.rollback().await));
    }
    tx.commit().await.map_err(|e| format!("提交未得到成功确认: {e}；请核查数据库，勿重复写入"))
}
