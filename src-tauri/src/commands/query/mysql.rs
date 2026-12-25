use super::*;
use crate::tracing_utils::Timer;
use tracing::{info, warn};

pub(crate) trait MySqlPwdExt {
    fn password_opt(self, password: &str) -> Self;
}

impl MySqlPwdExt for sqlx::mysql::MySqlConnectOptions {
    fn password_opt(self, password: &str) -> Self {
        if password.is_empty() { self } else { self.password(password) }
    }
}

pub(crate) fn tls_mode(config: &ConnConfig, explicit: &str) -> Result<sqlx::mysql::MySqlSslMode, String> {
    use sqlx::mysql::MySqlSslMode;
    Ok(match super::resolve_sql_tls_mode(config, explicit)? {
        "require" => MySqlSslMode::Required,
        "verify-ca" => MySqlSslMode::VerifyCa,
        "verify-full" => MySqlSslMode::VerifyIdentity,
        _ => MySqlSslMode::Disabled,
    })
}

pub(super) fn quote_ident(value: &str) -> String {
    format!("`{}`", value.replace('`', "``"))
}

pub(super) fn use_database_sql(database: &str) -> String {
    format!("USE {}", quote_ident(database))
}

pub(super) fn validate_inline_edit(engine: Option<&str>, kind: &str) -> Result<(), String> {
    if kind != "BASE TABLE" || !engine.is_some_and(|value| value.eq_ignore_ascii_case("InnoDB")) {
        return Err("安全写入仅支持 InnoDB 普通表，当前对象无法保证事务回滚，已拒绝写入".into());
    }
    Ok(())
}

async fn lock_table_metadata(
    conn: &mut sqlx::mysql::MySqlConnection,
    schema: &str,
    table: &str,
) -> Result<String, String> {
    let schema = if schema.is_empty() {
        sqlx::query_scalar::<_, Option<String>>("SELECT DATABASE()")
            .fetch_one(&mut *conn).await.map_err(|e| format!("读取当前数据库失败: {e}"))?
            .ok_or_else(|| "未选定数据库，已拒绝写入".to_string())?
    } else { schema.to_string() };
    let target = format!("{}.{}", quote_ident(&schema), quote_ident(table));
    // 只有已转义的标识符，无绑定值，直接执行以省去一次预处理往返。
    sqlx::Executor::execute(&mut *conn, format!("SELECT * FROM {target} LIMIT 0").as_str()).await.map_err(|e| format!("取得表元数据锁失败，已拒绝写入: {e}"))?;
    Ok(schema)
}

pub(super) async fn require_atomic_table(
    conn: &mut sqlx::mysql::MySqlConnection,
    schema: &str,
    table: &str,
) -> Result<(), String> {
    let schema = lock_table_metadata(conn, schema, table).await?;
    let (engine, kind): (Option<String>, String) = sqlx::query_as(
        "SELECT CAST(ENGINE AS CHAR), CAST(TABLE_TYPE AS CHAR) FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?")
        .bind(&schema).bind(table).fetch_one(&mut *conn).await
        .map_err(|e| format!("核验表引擎失败，已拒绝写入: {e}"))?;
    validate_inline_edit(engine.as_deref(), &kind)?;
    Ok(())
}

pub(super) struct CachedMyPool {
    pub(super) pool: sqlx::mysql::MySqlPool,
    pub(super) identity: [u8; 32],
    pub(super) last_used: std::time::Instant,
    pub(super) _tunnel: Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
}

pub(super) fn pool_reg() -> &'static std::sync::Mutex<std::collections::HashMap<String, CachedMyPool>> {
    static POOLS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, CachedMyPool>>> = std::sync::OnceLock::new();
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
pub(super) async fn pool(config: &ConnConfig, password: Option<&str>) -> Result<sqlx::mysql::MySqlPool, String> {
    super::start_query_pool_maintenance();
    let _timer = Timer::new("mysql_pool");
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
                info!("Reusing existing MySQL pool");
                cached.last_used = std::time::Instant::now();
                return Ok(cached.pool.clone());
            }
            warn!("MySQL pool tunnel dead, rebuilding");
        }
    }
    invalidate_pool(&config.id);
    use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions};
    use crate::{db_tunnel::{DbTunnel, DbTunnelCfg}, tester::expand_home};
    let user = config.username.as_deref().unwrap_or("root");
    let db = config.database.as_deref().unwrap_or("");
    let pwd = password.unwrap_or("");
    let tunnel: Option<std::sync::Arc<DbTunnel>>;
    let (host, port) = if cfg.ssh_tunnel {
        let tunnel_cfg = DbTunnelCfg { host: cfg.ssh_host.clone(), port: cfg.ssh_port,
            user: cfg.ssh_user.clone(), auth_type: cfg.ssh_auth_type.clone(),
            password: tunnel_password, key_path: cfg.ssh_key_path.clone() };
        let opened = DbTunnel::open_shared(&config.id, &tunnel_cfg,
            config.host.as_deref().unwrap_or("127.0.0.1"), config.port.unwrap_or(3306)).await?;
        let local_port = opened.local_port;
        tunnel = Some(opened);
        ("127.0.0.1".to_string(), local_port)
    } else {
        tunnel = None;
        (config.host.as_deref().unwrap_or("127.0.0.1").to_string(), config.port.unwrap_or(3306))
    };
    let mut opts = MySqlConnectOptions::new().host(&host).port(port).username(user).password_opt(pwd);
    if !db.is_empty() { opts = opts.database(db); }
    opts = opts.ssl_mode(tls_mode);
    if !cfg.ssl_ca.is_empty() { opts = opts.ssl_ca(expand_home(&cfg.ssl_ca)); }
    if !cfg.ssl_cert.is_empty() { opts = opts.ssl_client_cert(expand_home(&cfg.ssl_cert)); }
    if !cfg.ssl_key.is_empty() { opts = opts.ssl_client_key(expand_home(&cfg.ssl_key)); }
    let encoding = cfg.encoding.clone();
    let init_sql = cfg.init_sql.clone();
    let read_only = config.read_only == Some(true);
    let pool_tunnel = tunnel.clone();
    let pool = MySqlPoolOptions::new()
        .max_connections(10)
        .idle_timeout(Some(super::QUERY_POOL_CACHE_IDLE))
        .acquire_timeout(cfg.timeout())
        .after_connect(move |conn, _meta| {
            let _keep_tunnel = &pool_tunnel;
            let (encoding, init_sql) = (encoding.clone(), init_sql.clone());
            Box::pin(async move {
                if matches!(encoding.as_str(), "GBK" | "GB2312") { sqlx::query("SET NAMES gbk").execute(&mut *conn).await?; }
                else if encoding == "Latin-1" { sqlx::query("SET NAMES latin1").execute(&mut *conn).await?; }
                for stmt in init_sql.split(';').map(str::trim).filter(|s| !s.is_empty() && !s.starts_with("--")) {
                    sqlx::query(stmt).execute(&mut *conn).await?;
                }
                if read_only { sqlx::query("SET SESSION TRANSACTION READ ONLY").execute(&mut *conn).await?; }
                Ok(())
            })
        })
        .connect_lazy_with(opts);
    pool_reg().lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(config.id.clone(), CachedMyPool { pool: pool.clone(), identity,
            last_used: std::time::Instant::now(), _tunnel: tunnel });
    Ok(pool)
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MysqlStatementContext {
    pub(super) sql_mode: String,
    pub(super) character_set_client: String,
    pub(super) collation_connection: String,
}

pub(super) fn context_settings(context: &MysqlStatementContext) -> [(&'static str, &str); 3] {
    [
        ("SET SESSION sql_mode = ?", &context.sql_mode),
        ("SET SESSION character_set_client = ?", &context.character_set_client),
        ("SET SESSION collation_connection = ?", &context.collation_connection),
    ]
}

pub(super) fn context_validate_only(
    context: Option<&MysqlStatementContext>,
) -> Result<QueryResult, String> {
    if context.is_none() {
        return Err("触发器编码预检必须提供完整会话上下文".into());
    }
    Ok(QueryResult {
        columns: vec![],
        rows: vec![],
        rows_affected: 0,
        execution_time_ms: 0,
        truncated: false,
        is_select: false,
    })
}

pub(super) fn header_token<'a>(sql: &mut &'a str, no_backslash_escapes: bool) -> Option<&'a str> {
    loop {
        *sql = sql.trim_start();
        if sql.starts_with("/*!") || sql.starts_with("/*M!") { return None; }
        if sql.starts_with("/*") { *sql = &sql[sql.find("*/")? + 2..]; }
        else if sql.starts_with("--") || sql.starts_with('#') { *sql = &sql[sql.find('\n')? + 1..]; }
        else { break; }
    }
    let bytes = sql.as_bytes();
    let first = *bytes.first()?;
    let mut end = 1;
    if matches!(first, b'\'' | b'"' | b'`') {
        loop {
            let current = *bytes.get(end)?;
            end += 1;
            if current == b'\\' && first != b'`' && !no_backslash_escapes { end += 1; }
            else if current == first {
                if bytes.get(end) == Some(&first) { end += 1; } else { break; }
            }
        }
    } else {
        while bytes.get(end).is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
            && (first.is_ascii_alphanumeric() || matches!(first, b'_' | b'$')) { end += 1; }
    }
    let token = sql.get(..end)?;
    *sql = &sql[end..];
    Some(token)
}

pub(super) fn encode_statement(sql: &str, context: &MysqlStatementContext) -> Result<Vec<u8>, String> {
    let charset = context.character_set_client.to_ascii_lowercase();
    let cannot_encode = || format!("触发器 SQL 含原客户端字符集 {} 无法无损表示的字符；尚未执行，请调整文字或在 SQL 编辑器中明确转换字符集", context.character_set_client);
    match charset.as_str() {
        "utf8mb4" | "binary" => return Ok(sql.as_bytes().to_vec()),
        "utf8" | "utf8mb3" => {
            if sql.chars().any(|ch| ch as u32 > 0xffff) {
                return Err("触发器 SQL 包含当前字符集无法表示的字符，需要 utf8mb4；尚未执行".into());
            }
            return Ok(sql.as_bytes().to_vec());
        }
        "ascii" => return if sql.is_ascii() { Ok(sql.as_bytes().to_vec()) } else { Err(cannot_encode()) },
        "latin5" => return sql.chars().map(|ch| match ch {
            'Ğ' => Ok(0xd0), 'İ' => Ok(0xdd), 'Ş' => Ok(0xde),
            'ğ' => Ok(0xf0), 'ı' => Ok(0xfd), 'ş' => Ok(0xfe),
            'Ð' | 'Ý' | 'Þ' | 'ð' | 'ý' | 'þ' => Err(cannot_encode()),
            ch if ch as u32 <= 0xff => Ok(ch as u8),
            _ => Err(cannot_encode()),
        }).collect(),
        _ => {}
    }
    let encoding = match charset.as_str() {
        "latin1" => Some(encoding_rs::WINDOWS_1252), "gbk" => Some(encoding_rs::GBK),
        "gb18030" => Some(encoding_rs::GB18030), "big5" => Some(encoding_rs::BIG5),
        "sjis" | "cp932" => Some(encoding_rs::SHIFT_JIS), "ujis" => Some(encoding_rs::EUC_JP),
        "euckr" => Some(encoding_rs::EUC_KR), "cp1250" => Some(encoding_rs::WINDOWS_1250),
        "cp1251" => Some(encoding_rs::WINDOWS_1251), "cp1256" => Some(encoding_rs::WINDOWS_1256),
        "cp1257" => Some(encoding_rs::WINDOWS_1257), "latin2" => Some(encoding_rs::ISO_8859_2),
        "latin7" => Some(encoding_rs::ISO_8859_13), "koi8r" => Some(encoding_rs::KOI8_R),
        "koi8u" => Some(encoding_rs::KOI8_U),
        "ucs2" | "utf16" | "utf16le" | "utf32" => return Err(format!("字符集 {} 不能用作 MySQL 客户端字符集；尚未执行", context.character_set_client)),
        _ => None,
    };
    let Some(encoding) = encoding else {
        return if sql.is_ascii() { Ok(sql.as_bytes().to_vec()) }
            else { Err(format!("暂不支持原客户端字符集 {} 的非 ASCII 编码；尚未执行", context.character_set_client)) };
    };
    let (encoded, _, errors) = encoding.encode(sql);
    let (decoded, decode_errors) = encoding.decode_without_bom_handling(&encoded);
    if errors || decode_errors || decoded != sql { return Err(cannot_encode()); }
    Ok(encoded.into_owned())
}

pub(super) fn validate_statement_context(kind: &ConnType, sql: &str, context: &MysqlStatementContext) -> Result<(), String> {
    if !matches!(kind, ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase) {
        return Err("触发器会话上下文仅支持 MySQL 兼容数据库".into());
    }
    for name in [&context.character_set_client, &context.collation_connection] {
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err("触发器字符集或排序规则名称无效".into());
        }
    }
    encode_statement(sql, context)?;
    let no_backslash = context.sql_mode.split(',').any(|mode| mode.trim().eq_ignore_ascii_case("NO_BACKSLASH_ESCAPES"));
    let mut remaining = sql;
    let mut next = || header_token(&mut remaining, no_backslash);
    let valid = (|| {
        if !next()?.eq_ignore_ascii_case("CREATE") { return None; }
        let mut token = next()?;
        if token.eq_ignore_ascii_case("DEFINER") {
            if next()? != "=" { return None; }
            let account = next()?;
            token = next()?;
            if account.eq_ignore_ascii_case("CURRENT_USER") && token == "(" {
                if next()? != ")" { return None; }
                token = next()?;
            } else if token == "@" { let _host = next()?; token = next()?; }
        }
        token.eq_ignore_ascii_case("TRIGGER").then_some(())
    })().is_some();
    if !valid { return Err("会话上下文仅可用于 CREATE TRIGGER 语句".into()); }
    Ok(())
}

pub(super) fn needs_text_protocol(sql: &str) -> bool {
    let upper = super::strip_leading_comments(sql).to_uppercase();
    let is_routine_ddl = (upper.starts_with("CREATE") || upper.starts_with("DROP") || upper.starts_with("ALTER"))
        && (upper.contains(" FUNCTION") || upper.contains(" PROCEDURE")
            || upper.contains(" TRIGGER") || upper.contains(" EVENT"));
    let is_call = upper.starts_with("CALL ") || (upper.starts_with("SET @") && upper.contains("CALL "));
    let is_user_prepared_stmt = has_user_prepared_stmt_command(sql);
    is_routine_ddl
        || is_call
        || is_user_prepared_stmt
        || has_user_variable(sql)
        || upper.starts_with("CHECK TABLE")
        || upper.starts_with("ANALYZE TABLE")
        || upper.starts_with("OPTIMIZE TABLE")
        || upper.starts_with("REPAIR TABLE")
        || upper.starts_with("FLUSH")
        || upper.starts_with("USE ")
}

pub(super) fn has_user_prepared_stmt_command(sql: &str) -> bool {
    sql.split(';').any(|stmt| {
        let upper = super::strip_leading_comments(stmt).to_uppercase();
        upper.starts_with("PREPARE ")
            || upper.starts_with("EXECUTE ")
            || upper.starts_with("DEALLOCATE PREPARE ")
            || upper.starts_with("DROP PREPARE ")
    })
}

pub(super) fn split_session_script(sql: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut start = 0usize;
    let bytes = sql.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    let mut line_comment = false;
    let mut block_comment = false;
    while i < bytes.len() {
        let ch = bytes[i];
        if line_comment {
            if ch == b'\n' { line_comment = false; }
            i += 1;
            continue;
        }
        if block_comment {
            if ch == b'*' && bytes.get(i + 1) == Some(&b'/') {
                block_comment = false;
                i += 2;
            } else { i += 1; }
            continue;
        }
        if let Some(q) = quote {
            if ch == b'\\' { i = (i + 2).min(bytes.len()); continue; }
            if ch == q {
                if bytes.get(i + 1) == Some(&q) { i += 2; continue; }
                quote = None;
            }
            i += 1;
            continue;
        }
        if ch == b'-' && bytes.get(i + 1) == Some(&b'-') { line_comment = true; i += 2; continue; }
        if ch == b'#' { line_comment = true; i += 1; continue; }
        if ch == b'/' && bytes.get(i + 1) == Some(&b'*') { block_comment = true; i += 2; continue; }
        if matches!(ch, b'\'' | b'"' | b'`') { quote = Some(ch); i += 1; continue; }
        if ch == b';' {
            let part = sql[start..i].trim();
            if !part.is_empty() { statements.push(part.to_string()); }
            start = i + 1;
        }
        i += 1;
    }
    let tail = sql[start..].trim();
    if !tail.is_empty() { statements.push(tail.to_string()); }
    statements
}

pub(super) fn has_user_variable(sql: &str) -> bool {
    let mut chars = sql.char_indices().peekable();
    let mut quote: Option<char> = None;
    let mut line_comment = false;
    let mut block_comment = false;
    while let Some((i, ch)) = chars.next() {
        let next = chars.peek().map(|(_, c)| *c);
        if line_comment { if ch == '\n' { line_comment = false; } continue; }
        if block_comment {
            if ch == '*' && next == Some('/') { block_comment = false; let _ = chars.next(); }
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' { let _ = chars.next(); continue; }
            if ch == q && next == Some(q) { let _ = chars.next(); continue; }
            if ch == q { quote = None; }
            continue;
        }
        if ch == '-' && next == Some('-') { line_comment = true; let _ = chars.next(); continue; }
        if ch == '#' { line_comment = true; continue; }
        if ch == '/' && next == Some('*') { block_comment = true; let _ = chars.next(); continue; }
        if matches!(ch, '\'' | '"' | '`') { quote = Some(ch); continue; }
        if ch == '@' {
            let prev = sql[..i].chars().next_back().unwrap_or(' ');
            if prev.is_ascii_alphanumeric() || prev == '_' { continue; }
            let after = &sql[i + ch.len_utf8()..];
            if after.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') { return true; }
        }
    }
    false
}

pub(super) fn admin_statements(sql: &str, trigger_context: bool) -> Vec<String> {
    if trigger_context { return vec![sql.to_string()]; }
    let script_head = super::strip_leading_comments(sql).trim_start().to_uppercase();
    let routine_statement = (script_head.starts_with("CREATE ")
        || script_head.starts_with("DROP ")
        || script_head.starts_with("ALTER "))
        && (script_head.contains(" FUNCTION") || script_head.contains(" PROCEDURE")
            || script_head.contains(" TRIGGER") || script_head.contains(" EVENT"));
    if !routine_statement && (has_user_variable(sql) || has_user_prepared_stmt_command(sql)) {
        split_session_script(sql)
    } else { vec![sql.to_string()] }
}

pub(super) async fn archive_object_sql(
    conn: &mut sqlx::mysql::MySqlConnection,
    schema: &str,
    name: &str,
    kind: &str,
) -> Result<String, String> {
    use sqlx::Row;
    if matches!(kind, "function" | "procedure") {
        return Err("例程归档暂不支持可靠重放创建时数据库排序规则，已停止导出；源定义未修改".into());
    }
    if kind != "view" { return Err("归档对象类型无效".into()); }
    let target = if schema.is_empty() { quote_ident(name) }
        else { format!("{}.{}", quote_ident(schema), quote_ident(name)) };
    let row = sqlx::query(&format!("SHOW CREATE VIEW {target}"))
        .fetch_one(&mut *conn).await.map_err(|e| format!("读取归档对象失败: {e}"))?;
    let ddl: String = row.try_get(1).map_err(|e| format!("读取归档定义失败: {e}"))?;
    if ddl.trim().is_empty() { return Err("归档对象定义为空".into()); }
    let mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode").fetch_one(&mut *conn).await.map_err(|e| e.to_string())?;
    let charset: String = row.try_get(2).map_err(|e| format!("读取对象字符集失败: {e}"))?;
    let collation: String = row.try_get(3).map_err(|e| format!("读取对象排序规则失败: {e}"))?;
    if charset != "utf8mb4" || !collation.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("对象创建字符集不是 utf8mb4 或排序规则无法安全导出，已停止；未修改源定义".into());
    }
    let (prefix, suffix) = ("", ";\n");
    Ok(format!("SET @DBTERM_OBJECT_OLD_SQL_MODE=@@SESSION.sql_mode;\nSET @DBTERM_OBJECT_OLD_CHARSET=@@SESSION.character_set_client;\nSET @DBTERM_OBJECT_OLD_COLLATION=@@SESSION.collation_connection;\nSET SQL_MODE=CONVERT(X'{}' USING utf8mb4);\nSET character_set_client=utf8mb4;\nSET collation_connection={collation};\n{prefix}{ddl}{suffix}SET SQL_MODE=@DBTERM_OBJECT_OLD_SQL_MODE;\nSET character_set_client=@DBTERM_OBJECT_OLD_CHARSET;\nSET collation_connection=@DBTERM_OBJECT_OLD_COLLATION;\n", hex::encode(mode.as_bytes())))
}

pub(super) async fn connect(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<(sqlx::mysql::MySqlConnection, Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>), String> {
    let _timer = Timer::new("mysql_connect");
    use sqlx::{mysql::MySqlConnectOptions, ConnectOptions};
    use crate::db_tunnel::{DbTunnel, DbTunnelCfg};
    use crate::tester::expand_home;
    let cfg = DbConnCfg::from_config(config)?;
    super::validate_read_only_init_sql(&cfg, config.read_only == Some(true))?;
    let tls_mode = tls_mode(config, &cfg.ssl_mode)?;
    let user = config.username.as_deref().unwrap_or("root");
    let db = config.database.as_deref().unwrap_or("");
    let pwd = password.unwrap_or("");
    let tunnel: Option<std::sync::Arc<DbTunnel>>;
    let (host, port) = if cfg.ssh_tunnel {
        let tunnel_cfg = DbTunnelCfg {
            host: cfg.ssh_host.clone(), port: cfg.ssh_port, user: cfg.ssh_user.clone(),
            auth_type: cfg.ssh_auth_type.clone(), password: cfg.tunnel_password(&config.id)?,
            key_path: cfg.ssh_key_path.clone(),
        };
        let opened = DbTunnel::open_shared(&config.id, &tunnel_cfg,
            config.host.as_deref().unwrap_or("127.0.0.1"), config.port.unwrap_or(3306)).await?;
        let local_port = opened.local_port;
        tunnel = Some(opened);
        ("127.0.0.1".to_string(), local_port)
    } else {
        tunnel = None;
        (config.host.as_deref().unwrap_or("127.0.0.1").to_string(), config.port.unwrap_or(3306))
    };
    let mut opts = MySqlConnectOptions::new().host(&host).port(port).username(user).password_opt(pwd);
    if !db.is_empty() { opts = opts.database(db); }
    opts = opts.ssl_mode(tls_mode);
    if !cfg.ssl_ca.is_empty() { opts = opts.ssl_ca(expand_home(&cfg.ssl_ca)); }
    if !cfg.ssl_cert.is_empty() { opts = opts.ssl_client_cert(expand_home(&cfg.ssl_cert)); }
    if !cfg.ssl_key.is_empty() { opts = opts.ssl_client_key(expand_home(&cfg.ssl_key)); }
    let mut conn = tokio::time::timeout(cfg.timeout(), opts.connect()).await
        .map_err(|_| "连接超时".to_string())?
        .map_err(|e| format!("连接失败: {e}"))?;
    if matches!(cfg.encoding.as_str(), "GBK" | "GB2312") {
        sqlx::query("SET NAMES gbk").execute(&mut conn).await
            .map_err(|e| format!("设置连接字符集失败: {e}"))?;
    } else if cfg.encoding == "Latin-1" {
        sqlx::query("SET NAMES latin1").execute(&mut conn).await
            .map_err(|e| format!("设置连接字符集失败: {e}"))?;
    }
    for stmt in cfg.init_sql.split(';').map(str::trim)
        .filter(|stmt| !stmt.is_empty() && !stmt.starts_with("--"))
    {
        sqlx::query(stmt).execute(&mut conn).await
            .map_err(|e| format!("初始化 SQL 失败 [{stmt}]: {e}"))?;
    }
    if config.read_only == Some(true) {
        sqlx::query("SET SESSION TRANSACTION READ ONLY").execute(&mut conn).await
            .map_err(|e| format!("设置只读会话失败: {e}"))?;
    }
    Ok((conn, tunnel))
}

pub(super) fn admin_query(
    mut conn: sqlx::mysql::MySqlConnection,
    _tunnel: Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
    tagged_sql: String,
    database: Option<String>,
    cancel_token: Option<String>,
    owner_id: String,
    start: Instant,
    context: Option<MysqlStatementContext>,
    mut rows_sink: Option<&mut super::QueryRowSink>,
) -> futures::future::BoxFuture<'_, Result<QueryResult, String>> {
    Box::pin(async move {
        use sqlx::{Column, Executor, Row};
        if let Some(db) = database.as_deref().filter(|s| !s.is_empty()) {
            (&mut conn).execute(sqlx::raw_sql(&use_database_sql(db)))
                .await.map_err(|e| format!("切换数据库失败: {e}"))?;
        }
        let registration = cancel_token.as_ref().map(|t| super::abort_register_for(t, &owner_id)).transpose()?;
        let (_abort_guard, abort_rx) = registration.map_or((None, None), |(guard, rx)| (Some(guard), Some(rx)));
        let run = async {
            if let Some(context) = context.as_ref() {
                for (setting, value) in context_settings(context) {
                    sqlx::query(setting).bind(value).execute(&mut conn).await
                        .map_err(|e| format!("设置触发器会话上下文失败: {e}"))?;
                }
            }
            let statements = admin_statements(&tagged_sql, context.is_some());
            let mut columns = Vec::new();
            let mut data = Vec::new();
            let mut affected = 0u64;
            let mut saw_result = false;
            let mut streamed_rows = 0u64;
            for statement in statements {
                let head = super::strip_leading_comments(&statement).trim_start().to_uppercase();
                let returns_rows = super::is_query_stmt(&statement)
                    || head.starts_with("EXECUTE ") || head.starts_with("CALL ");
                if returns_rows {
                    let mut stream = (&mut conn).fetch(sqlx::raw_sql(&statement));
                    use futures::TryStreamExt;
                    while let Some(row) = stream.try_next().await.map_err(|e| format!("执行失败: {e}"))? {
                        if columns.is_empty() { columns = row.columns().iter().map(|c| c.name().to_string()).collect(); }
                        let mut decoded = Vec::new();
                        for i in 0..row.columns().len() {
                            let cell = super::mysql_cell(&row, i);
                            decoded.push(cell);
                        }
                        if let Some(sink) = rows_sink.as_deref_mut() {
                            sink.push(decoded).await?;
                            streamed_rows = streamed_rows.saturating_add(1);
                        } else {
                            data.push(decoded);
                        }
                        saw_result = true;
                    }
                    drop(stream);
                    if columns.is_empty() {
                        columns = (&mut conn).describe(&statement).await
                            .map(|d| d.columns().iter().map(|c| c.name().to_string()).collect())
                            .unwrap_or_default();
                    }
                    saw_result |= !columns.is_empty();
                } else {
                    let result = if let Some(context) = context.as_ref() {
                        let encoded = encode_statement(&statement, context)?;
                        conn.execute_raw_encoded(&encoded).await
                    } else { (&mut conn).execute(sqlx::raw_sql(&statement)).await }
                    .map_err(|e| format!("执行失败: {e}"))?;
                    affected = affected.saturating_add(result.rows_affected());
                }
            }
            let row_count = if rows_sink.is_some() { streamed_rows } else { data.len() as u64 };
            Ok(QueryResult { columns, rows: data,
                rows_affected: if saw_result { row_count } else { affected },
                execution_time_ms: start.elapsed().as_millis() as u64,
                truncated: false, is_select: saw_result })
        };
        if let Some(rx) = abort_rx {
            tokio::pin!(run);
            tokio::select! {
                r = &mut run => r,
                _ = rx => Err("已停止等待执行；写入是否生效尚未确认，请核查数据库，勿自动重试".to_string()),
            }
        } else { run.await }
    })
}

pub(super) async fn execute_context_request(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
    cancel_token: Option<String>,
    context: Option<MysqlStatementContext>,
    validate_only: Option<bool>,
    rows_sink: Option<&mut super::QueryRowSink>,
) -> Result<QueryResult, String> {
    if validate_only == Some(true) {
        return context_validate_only(context.as_ref());
    }
    let context = context.ok_or_else(|| "触发器编码预检必须提供完整会话上下文".to_string())?;
    let pool = pool(config, password).await?;
    let conn = pool
        .acquire()
        .await
        .map_err(|e| format!("获取连接失败: {e}"))?
        .detach();
    admin_query(
        conn,
        None,
        super::tag_sql(sql),
        config.database.clone(),
        cancel_token,
        config.id.clone(),
        std::time::Instant::now(),
        Some(context),
        rows_sink,
    )
    .await
}

pub(super) async fn query(config: &ConnConfig, password: Option<&str>, sql: &str, cancel_token: Option<&str>) -> Result<QueryResult, String> {
    query_inner(config, password, sql, cancel_token, None).await
}

pub(super) async fn query_with_sink(config: &ConnConfig, password: Option<&str>, sql: &str, cancel_token: Option<&str>, rows_sink: &mut super::QueryRowSink) -> Result<QueryResult, String> {
    query_inner(config, password, sql, cancel_token, Some(rows_sink)).await
}

async fn query_inner(config: &ConnConfig, password: Option<&str>, sql: &str, cancel_token: Option<&str>, mut rows_sink: Option<&mut super::QueryRowSink>) -> Result<QueryResult, String> {
    use sqlx::Column;
    let tagged = super::tag_sql(sql);
    let pool = pool(config, password).await?;

    if needs_text_protocol(sql) {
        let conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?.detach();
        let start = Instant::now();
        return admin_query(conn, None, tagged, config.database.clone(), cancel_token.map(str::to_string), config.id.clone(), start, None, rows_sink).await;
    }

    let mut conn = super::QueryLease::new(pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?);
    if let Some(db) = config.database.as_deref().filter(|s| !s.is_empty()) {
        use sqlx::Executor;
        (&mut *conn).execute(sqlx::raw_sql(&use_database_sql(db)))
            .await.map_err(|e| format!("切换数据库失败: {e}"))?;
    }
    let start = Instant::now();

    let token = cancel_token.map(str::to_string);
    let registration = token.as_ref().map(|t| super::abort_register_for(t, &config.id)).transpose()?;
    let (_abort_guard, abort_rx) = registration.map_or((None, None), |(guard, rx)| (Some(guard), Some(rx)));
    let run = async {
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
            sqlx::query(&tagged).execute(&mut *conn).await
                .map(|res| QueryResult { columns: vec![], rows: vec![],
                    rows_affected: res.rows_affected(),
                    execution_time_ms: start.elapsed().as_millis() as u64,
                    truncated: false, is_select: false })
                .map_err(|e| format!("执行失败: {e}"))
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

    if result.is_ok() { conn.mark_complete(); }
    result
}

pub(crate) fn cell(row: &sqlx::mysql::MySqlRow, i: usize) -> Option<String> {
    use sqlx::{Column, Decode, Row, TypeInfo, ValueRef};
    let Ok(raw) = row.try_get_raw(i) else { return Some("(bin)".into()); };
    if raw.is_null() {
        // SQLx 将二进制协议的零日期也标为 NULL，但它仍有一个长度为 0 的日期包。
        let kind = row.column(i).type_info().name();
        if matches!(kind, "DATE" | "DATETIME" | "TIMESTAMP")
            && matches!(<&[u8] as Decode<sqlx::MySql>>::decode(raw), Ok([0]))
        {
            return Some(if kind == "DATE" { "0000-00-00" } else { "0000-00-00 00:00:00" }.into());
        }
        return None;
    }
    None
        .or_else(|| row.try_get::<i8,  _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<i16, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<i32, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<i64, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<u8,  _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<u16, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<u32, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<u64, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<f32, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<f64, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<chrono::NaiveDate, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<chrono::NaiveDateTime, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<chrono::NaiveTime, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<sqlx::mysql::types::MySqlTime, _>(i).ok().map(|v| v.to_string()))
        .or_else(|| row.try_get::<String, _>(i).ok())
        .or_else(|| row.try_get::<Vec<u8>, _>(i).ok().and_then(|b| String::from_utf8(b).ok()))
        .or_else(|| row.try_get_unchecked::<String, _>(i).ok())
        .or_else(|| row.try_get_unchecked::<Vec<u8>, _>(i).ok().and_then(|b| String::from_utf8(b).ok()))
        .or_else(|| row.try_get_unchecked::<Vec<u8>, _>(i).ok().map(|b| format!("0x{}", hex::encode(b))))
        .or(Some("(bin)".to_string()))
}

pub(super) fn str_col(row: &sqlx::mysql::MySqlRow, i: usize) -> Option<String> {
    use sqlx::Row;
    row.try_get::<String, _>(i).ok()
        .or_else(|| row.try_get::<Vec<u8>, _>(i).ok()
            .and_then(|b| String::from_utf8(b).ok()))
}

pub(super) fn str0(row: &sqlx::mysql::MySqlRow) -> Option<String> {
    use sqlx::Row;
    row.try_get::<String, _>("Database").ok()
        .or_else(|| str_col(row, 0))
}

pub(super) async fn schemas(config: &ConnConfig, password: Option<&str>) -> Result<Vec<String>, String> {
    let pool = pool(config, password).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?;
    let mut diag: Vec<String> = Vec::new();

    match sqlx::query("SHOW DATABASES").fetch_all(&mut *conn).await {
        Ok(rows) => {
            let names: Vec<String> = rows.iter().filter_map(str0).collect();
            if !names.is_empty() { return Ok(names); }
            diag.push(format!("SHOW DATABASES: 返回 {} 行但解析为空（列类型可能异常）", rows.len()));
        }
        Err(e) => diag.push(format!("SHOW DATABASES 失败: {e}")),
    }
    match sqlx::query(
        "SELECT schema_name FROM information_schema.schemata ORDER BY schema_name",
    ).fetch_all(&mut *conn).await {
        Ok(rows) => {
            let names: Vec<String> = rows.iter().filter_map(str0).collect();
            if !names.is_empty() { return Ok(names); }
            diag.push(format!("information_schema.schemata: {} 行解析为空", rows.len()));
        }
        Err(e) => diag.push(format!("information_schema.schemata 失败: {e}")),
    }
    match sqlx::query(
        "SELECT DISTINCT table_schema FROM information_schema.tables ORDER BY table_schema",
    ).fetch_all(&mut *conn).await {
        Ok(rows) => {
            let names: Vec<String> = rows.iter().filter_map(str0).collect();
            if !names.is_empty() { return Ok(names); }
            diag.push(format!("information_schema.tables: {} 行解析为空", rows.len()));
        }
        Err(e) => diag.push(format!("information_schema.tables 失败: {e}")),
    }
    match sqlx::query("SELECT DATABASE()").fetch_one(&mut *conn).await {
        Ok(row) => {
            use sqlx::Row;
            match row.try_get::<Option<String>, _>(0) {
                Ok(Some(db)) if !db.is_empty() => return Ok(vec![db]),
                Ok(v) => diag.push(format!("SELECT DATABASE(): {:?}", v)),
                Err(e) => diag.push(format!("SELECT DATABASE() 解析失败: {e}")),
            }
        }
        Err(e) => diag.push(format!("SELECT DATABASE() 执行失败: {e}")),
    }
    if let Some(db) = config.database.as_deref() {
        if !db.is_empty() { return Ok(vec![db.to_string()]); }
    }
    Err(format!("无法获取数据库列表，诊断：\n{}", diag.join("\n")))
}

pub(super) async fn tables(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<TableInfo>, String> {
    let pool = pool(config, password).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?;
    let sql = format!("SHOW FULL TABLES FROM `{}`", schema.replace('`', "``"));
    let rows = sqlx::query(&sql).fetch_all(&mut *conn).await
        .map_err(|e| format!("获取表列表失败: {e}"))?;
    Ok(rows.iter().filter_map(|r| {
        let name = str_col(r, 0)?;
        let kind = str_col(r, 1).unwrap_or_default();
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
        "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, COLUMN_DEFAULT \
         FROM information_schema.COLUMNS \
         WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
         ORDER BY ORDINAL_POSITION",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(&mut *conn).await
    .map_err(|e| format!("获取列信息失败: {e}"))?;
    let getstr = |r: &sqlx::mysql::MySqlRow, i: usize| -> Option<String> {
        r.try_get::<String, _>(i).ok()
            .or_else(|| r.try_get_unchecked::<String, _>(i).ok())
            .or_else(|| r.try_get::<Vec<u8>, _>(i).ok().map(|b| String::from_utf8_lossy(&b).into_owned()))
            .or_else(|| r.try_get_unchecked::<Vec<u8>, _>(i).ok().map(|b| String::from_utf8_lossy(&b).into_owned()))
    };
    Ok(rows.iter().filter_map(|r| Some(ColumnInfo {
        name: getstr(r, 0)?,
        data_type: getstr(r, 1).unwrap_or_default(),
        nullable: getstr(r, 2).map(|v| v == "YES").unwrap_or(false),
        key: getstr(r, 3).unwrap_or_default(),
        default_value: getstr(r, 4),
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
        "SELECT TABLE_NAME, COLUMN_NAME FROM information_schema.COLUMNS \
         WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME, ORDINAL_POSITION",
    ).bind(schema).fetch_all(&mut *conn).await
     .map_err(|e| format!("获取列信息失败: {e}"))?;
    let getstr = |row: &sqlx::mysql::MySqlRow, i: usize| -> Option<String> {
        row.try_get::<String, _>(i).ok()
            .or_else(|| row.try_get_unchecked::<String, _>(i).ok())
            .or_else(|| row.try_get::<Vec<u8>, _>(i).ok().map(|b| String::from_utf8_lossy(&b).into_owned()))
    };
    let mut map = std::collections::HashMap::new();
    for row in &rows {
        if let (Some(table), Some(column)) = (getstr(row, 0), getstr(row, 1)) {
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
    let pool = pool(config, password).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?;
    sqlx::query("SET SESSION information_schema_stats_expiry = 0").execute(&mut *conn).await.ok();
    let rows = sqlx::query(
        "SELECT ROUTINE_NAME, ROUTINE_TYPE \
         FROM information_schema.ROUTINES \
         WHERE ROUTINE_SCHEMA = ? \
         ORDER BY ROUTINE_TYPE, ROUTINE_NAME",
    ).bind(schema).fetch_all(&mut *conn).await
     .map_err(|e| format!("获取例程失败: {e}"))?;
    Ok(rows.iter().filter_map(|r| Some(RoutineInfo {
        name: str_col(r, 0)?,
        routine_type: str_col(r, 1).unwrap_or_default(),
    })).collect())
}

pub(super) async fn routine_ddl(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    name: &str,
    kind: &str,
) -> Result<String, String> {
    use sqlx::Row;
    let pool = pool(config, password).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?;
    let keyword = if kind.eq_ignore_ascii_case("function") { "FUNCTION" } else { "PROCEDURE" };
    let selected_schema = if !schema.is_empty() {
        Some(schema)
    } else {
        config.database.as_deref().filter(|s| !s.is_empty())
    };
    let routine_ref = if let Some(db) = selected_schema {
        format!("{}.{}", quote_ident(db), quote_ident(name))
    } else {
        quote_ident(name)
    };
    let qualified_sql = format!("SHOW CREATE {keyword} {routine_ref}");
    let row = match sqlx::query(&qualified_sql).fetch_one(&mut *conn).await {
        Ok(row) => row,
        Err(_) if selected_schema.is_some() => {
            let db = selected_schema.expect("checked above");
            sqlx::query(&use_database_sql(db))
                .execute(&mut *conn).await
                .map_err(|e| format!("获取定义失败: {e}"))?;
            sqlx::query(&format!("SHOW CREATE {keyword} {}", quote_ident(name)))
                .fetch_one(&mut *conn).await
                .map_err(|e| format!("获取定义失败: {e}"))?
        }
        Err(e) => return Err(format!("获取定义失败: {e}")),
    };
    let ddl: String = row.try_get::<String, _>(2)
        .or_else(|_| row.try_get::<String, _>("Create Procedure"))
        .or_else(|_| row.try_get::<String, _>("Create Function"))
        .unwrap_or_default();
    if ddl.is_empty() { return Err(format!("未找到 {keyword} {name} 的定义")); }
    Ok(ddl)
}

pub(super) async fn table_ddl(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<String, String> {
    use sqlx::Row;
    let (mut conn, _tunnel) = connect(config, password).await?;
    let sql = format!(
        "SHOW CREATE TABLE `{}`.`{}`",
        schema.replace('`', "``"),
        table.replace('`', "``"),
    );
    let row = sqlx::query(&sql).fetch_one(&mut conn).await
        .map_err(|e| format!("获取 DDL 失败: {e}"))?;
    row.try_get::<String, _>(1).map_err(|e| format!("解析 DDL 失败: {e}"))
}

fn u64_col(row: &sqlx::mysql::MySqlRow, i: usize) -> u64 {
    use sqlx::Row;
    row.try_get::<u64, _>(i).ok()
        .or_else(|| row.try_get::<i64, _>(i).ok().map(|v| v as u64))
        .or_else(|| str_col(row, i).and_then(|s| s.parse().ok()))
        .unwrap_or(0)
}

fn opt_u64_col(row: &sqlx::mysql::MySqlRow, i: usize) -> Option<u64> {
    use sqlx::Row;
    row.try_get::<Option<u64>, _>(i).ok().flatten()
        .or_else(|| row.try_get::<Option<i64>, _>(i).ok().flatten().map(|v| v as u64))
        .or_else(|| str_col(row, i).and_then(|s| s.parse().ok()))
}

pub(super) async fn tables_meta(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<TableMetaInfo>, String> {
    use std::collections::HashMap;
    let pool = pool(config, password).await?;
    let mut conn = pool.acquire().await.map_err(|e| format!("获取连接失败: {e}"))?;
    sqlx::query("SET SESSION information_schema_stats_expiry = 0").execute(&mut *conn).await.ok();

    let show_rows = sqlx::query(&format!("SHOW FULL TABLES FROM `{}`", schema.replace('`', "``")))
        .fetch_all(&mut *conn).await
        .map_err(|e| format!("获取表清单失败: {e}"))?;
    let listing: Vec<(String, String)> = show_rows.iter().filter_map(|r| {
        let name = str_col(r, 0)?;
        let table_type = str_col(r, 1).unwrap_or_else(|| "BASE TABLE".to_string());
        Some((name, table_type))
    }).collect();

    let meta_rows = sqlx::query(
        "SELECT TABLE_NAME, COALESCE(TABLE_COMMENT,''), \
         COALESCE(TABLE_ROWS,0), COALESCE(DATA_LENGTH,0), COALESCE(INDEX_LENGTH,0), \
         AUTO_INCREMENT, COALESCE(ENGINE,''), COALESCE(TABLE_COLLATION,''), \
         DATE_FORMAT(UPDATE_TIME,'%Y-%m-%d %H:%i:%S'), \
         DATE_FORMAT(CREATE_TIME,'%Y-%m-%d %H:%i:%S') \
         FROM information_schema.TABLES WHERE TABLE_SCHEMA = ?",
    ).bind(schema).fetch_all(&mut *conn).await.unwrap_or_default();
    let mut meta: HashMap<String, TableMetaInfo> = HashMap::new();
    for r in &meta_rows {
        if let Some(name) = str_col(r, 0) {
            meta.insert(name.clone(), TableMetaInfo {
                name,
                comment: str_col(r, 1).unwrap_or_default(),
                row_count: u64_col(r, 2) as i64,
                data_length: u64_col(r, 3) as i64,
                index_length: u64_col(r, 4) as i64,
                auto_increment: opt_u64_col(r, 5).map(|v| v as i64),
                engine: str_col(r, 6).unwrap_or_default(),
                charset: str_col(r, 7).unwrap_or_default(),
                updated_at: str_col(r, 8),
                created_at: str_col(r, 9),
                table_type: String::new(),
            });
        }
    }

    Ok(listing.into_iter().map(|(name, table_type)| {
        let mut meta = meta.remove(&name).unwrap_or(TableMetaInfo {
            name: name.clone(), comment: String::new(), row_count: 0, data_length: 0, index_length: 0,
            auto_increment: None, engine: String::new(), charset: String::new(),
            updated_at: None, created_at: None, table_type: String::new(),
        });
        meta.table_type = table_type;
        meta
    }).collect())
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
        let database = lock_table_metadata(&mut tx, schema, table).await?;
        let target = if schema.is_empty() { quote_ident(table) }
            else { format!("{}.{}", quote_ident(schema), quote_ident(table)) };
        // 同一事务已持有元数据锁，按本批涉及的列一次读取类型和生成列标记。
        let columns: std::collections::BTreeSet<_> = changes.iter()
            .flat_map(|change| change.columns.iter().chain(&change.pk_columns)).collect();
        let mut metadata = sqlx::QueryBuilder::<sqlx::MySql>::new(
            "SELECT CAST(t.ENGINE AS CHAR), CAST(t.TABLE_TYPE AS CHAR), CAST(c.COLUMN_NAME AS CHAR), \
                    CAST(c.DATA_TYPE AS CHAR), CAST(c.EXTRA AS CHAR) \
             FROM information_schema.TABLES t JOIN information_schema.COLUMNS c \
               ON c.TABLE_SCHEMA=t.TABLE_SCHEMA AND c.TABLE_NAME=t.TABLE_NAME \
             WHERE t.TABLE_SCHEMA=");
        metadata.push_bind(&database).push(" AND t.TABLE_NAME=").push_bind(table);
        if !columns.is_empty() && columns.len() <= 4096 {
            metadata.push(" AND c.COLUMN_NAME IN (");
            let mut names = metadata.separated(",");
            for column in columns { names.push_bind(column); }
            metadata.push(")");
        }
        let fields = metadata.build_query_as::<(Option<String>, String, String, String, String)>()
            .fetch_all(&mut *tx).await.map_err(|e| format!("核验表引擎及列类型失败，已拒绝写入: {e}"))?;
        if fields.is_empty() { return Err("无法读取表或列信息，已拒绝写入".into()); }
        let mut column_meta = std::collections::HashMap::with_capacity(fields.len());
        for (engine, table_type, name, kind, extra) in fields {
            validate_inline_edit(engine.as_deref(), &table_type)?;
            column_meta.insert(name, (kind, extra));
        }
        for change in changes {
            let expected = super::validate_update_baseline(change)?;
            let (sql, predicate) = cell_update_sql(&target, change);
            let lookup_sql = format!(
                "SELECT {} FROM {target} WHERE {predicate} LIMIT 2 FOR UPDATE",
                change.columns.iter().chain(&change.pk_columns).map(|c| quote_ident(c)).collect::<Vec<_>>().join(",")
            );
            let mut lookup = sqlx::query(&lookup_sql);
            for value in change.pk_values.iter().flatten() { lookup = lookup.bind(value); }
            let rows = lookup.fetch_all(&mut *tx).await.map_err(|e| e.to_string())?;
            if rows.len() != 1 { return Err(super::update_count_err(rows.len() as u64)); }
            use sqlx::{Column, Row, TypeInfo};
            for (i, value) in expected.iter().chain(&change.pk_values).enumerate() {
                if value.is_none() {
                    use sqlx::Decode;
                    let raw = rows[0].try_get_raw(i).map_err(|e| e.to_string())?;
                    if !matches!(<&[u8] as Decode<sqlx::MySql>>::decode(raw), Err(e) if e.is::<sqlx::error::UnexpectedNullError>()) {
                        return Err(super::update_conflict());
                    }
                }
                let typ = rows[0].columns()[i].type_info().name().to_ascii_uppercase();
                if typ.contains("FLOAT") || typ.contains("DOUBLE") || typ == "BIT" {
                    return Err("该字段显示值不能恢复精确并发基线，已拒绝覆盖；请使用显式 SQL".into());
                }
                if cell(&rows[0], i) != *value { return Err(super::update_conflict()); }
            }
            for column in change.columns.iter().chain(&change.pk_columns) {
                // 列名大小写与元数据不一致时，沿用服务器的列名比较规则。
                if !column_meta.contains_key(column) {
                    let info = sqlx::query_as::<_, (String, String)>(
                        "SELECT CAST(DATA_TYPE AS CHAR), CAST(EXTRA AS CHAR) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND COLUMN_NAME=?"
                    ).bind(&database).bind(table).bind(column).fetch_one(&mut *tx).await.map_err(|e| e.to_string())?;
                    column_meta.insert(column.clone(), info);
                }
                let (kind, extra) = &column_meta[column];
                if matches!(kind.as_str(), "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" | "bit") {
                    return Err("该字段显示值不能恢复精确并发基线，已拒绝覆盖；请使用显式 SQL".into());
                }
                if matches!(kind.as_str(), "enum" | "set") || extra.contains("GENERATED") && !extra.contains("DEFAULT_GENERATED") {
                    return Err("枚举、集合或生成列无法从结果显示恢复精确编辑基线，已拒绝更新".into());
                }
            }
            let mut query = sqlx::query(&sql);
            for value in change.values.iter().chain(&change.pk_values).flatten() { query = query.bind(value); }
            let count = query.execute(&mut *tx).await.map_err(|e| e.to_string())?.rows_affected();
            let warnings = sqlx::Executor::fetch_one(&mut *tx, "SHOW COUNT(*) WARNINGS").await.map_err(|e| e.to_string())?;
            let warnings: u64 = sqlx::Row::try_get(&warnings, 0).map_err(|e| e.to_string())?;
            if warnings != 0 { return Err("更新产生服务端警告，拒绝提交".into()); }
            if count != 1 { return Err(super::update_count_err(count)); }
        }
        Ok(())
    }.await;
    if let Err(error) = result { return Err(super::update_rollback_error(&error, tx.rollback().await)); }
    tx.commit().await.map_err(|e| format!("提交未得到成功确认: {e}；请核查数据库，勿重复写入"))
}

pub(super) fn cell_update_sql(target: &str, change: &CellRowUpdate) -> (String, String) {
    let quote = |name: &str| quote_ident(name);
    let placeholder = || "?".to_string();
    let set: Vec<String> = change.columns.iter().zip(&change.values).map(|(column, value)| {
        let value = if value.is_some() { placeholder() } else { "NULL".into() };
        format!("{} = {value}", quote(column))
    }).collect();
    let predicates: Vec<String> = change.pk_columns.iter().zip(&change.pk_values).map(|(column, value)| {
        if value.is_some() { format!("{} = {}", quote(column), placeholder()) }
        else { format!("{} IS NULL", quote(column)) }
    }).collect();
    let predicate = predicates.join(" AND ");
    (format!("UPDATE {target} SET {} WHERE {predicate}", set.join(", ")), predicate)
}

#[cfg(test)]
pub(super) async fn update_cell(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    column: &str,
    new_value: Option<String>,
    pk_columns: &[String],
    pk_values: &[Option<String>],
) -> Result<(), String> {
    use sqlx::Connection;
    let (mut conn, _tunnel) = connect(config, password).await?;
    let mut tx = conn.begin().await.map_err(|e| format!("开启事务失败: {e}"))?;
    super::mysql_require_atomic_table(&mut tx, schema, table).await?;

    let target = if schema.is_empty() { quote_ident(table) } else { format!("{}.{}", quote_ident(schema), quote_ident(table)) };
    let set_part = if new_value.is_some() { format!("{} = ?", quote_ident(column)) } else { format!("{} = NULL", quote_ident(column)) };
    let where_parts: Vec<String> = pk_columns.iter().zip(pk_values)
        .map(|(c, v)| if v.is_some() { format!("{} = ?", quote_ident(c)) } else { format!("{} IS NULL", quote_ident(c)) })
        .collect();
    let sql = format!("UPDATE {target} SET {set_part} WHERE {}", where_parts.join(" AND "));
    let lookup_sql = format!("SELECT 1 FROM {target} WHERE {} LIMIT 2 FOR UPDATE", where_parts.join(" AND "));
    let mut lookup = sqlx::query(&lookup_sql);
    for v in pk_values.iter().flatten() { lookup = lookup.bind(v); }
    let matches = lookup.fetch_all(&mut *tx).await.map_err(|e| format!("锁定目标行失败: {e}"))?.len() as u64;
    if matches != 1 {
        return Err(super::update_rollback_error(&super::update_count_err(matches), tx.rollback().await));
    }

    let mut q = sqlx::query(&sql);
    if let Some(v) = &new_value { q = q.bind(v); }
    for v in pk_values.iter().flatten() { q = q.bind(v); }
    let res = match q.execute(&mut *tx).await {
        Ok(res) => res,
        Err(e) => return Err(super::update_rollback_error(&format!("更新失败: {e}"), tx.rollback().await)),
    };
    let warnings = match sqlx::Executor::fetch_one(&mut *tx, "SHOW COUNT(*) WARNINGS").await
        .and_then(|row| sqlx::Row::try_get::<u64, _>(&row, 0)) {
        Ok(n) => n,
        Err(e) => return Err(super::update_rollback_error(&format!("无法确认更新警告状态: {e}"), tx.rollback().await)),
    };
    if warnings != 0 {
        return Err(super::update_rollback_error("更新产生服务端警告，拒绝提交以防数据截断或转换", tx.rollback().await));
    }

    let n = res.rows_affected();
    if n != 1 {
        return Err(super::update_rollback_error(&super::update_count_err(n), tx.rollback().await));
    }
    tx.commit().await.map_err(|e| format!("提交未得到成功确认: {e}；请核查数据库，勿重复写入"))
}
