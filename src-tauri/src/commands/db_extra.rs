// db_extra.rs — 高级数据库操作命令（插入/删除/截断/导出/导入/迁移/备份/进程管理等）
//
// 与 query.rs 完全隔离：所有辅助函数在本文件内独立定义，不引用 query.rs 的私有符号。

use super::driver::DriverRegistry;
use super::duckdb::{dispatch_duck_query, DuckPool};
use super::sqlserver::{dispatch_ss_columns, dispatch_ss_query, SsPool};
use crate::{
    models::{ColumnInfo, ConnConfig, ConnType},
    storage::StorageState,
};
use std::time::Instant;
use tauri::{Emitter, State};

mod admin;
#[path = "db_logical_backup/mod.rs"]
mod db_logical_backup;
#[path = "db_migration/mod.rs"]
mod db_migration;
#[path = "db_schema_export/mod.rs"]
mod db_schema_export;
#[path = "db_structure_compare/mod.rs"]
mod db_structure_compare;
#[path = "db_table_export/mod.rs"]
mod db_table_export;
pub(super) use admin::users::mysql_apply_privilege_sql;

#[tauri::command]
pub async fn db_backup_integrity(
    id: String,
    schema: String,
    backup_path: String,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, super::driver::DriverRegistry>,
) -> Result<Vec<BackupIntegrityItem>, String> {
    admin::replication::db_backup_integrity_impl(
        id,
        schema,
        backup_path,
        storage,
        duck_pool,
        registry,
    )
    .await
}

#[tauri::command]
pub async fn db_call_procedure(
    id: String,
    schema: String,
    name: String,
    params: Vec<ProcParam>,
    storage: State<'_, StorageState>,
) -> Result<serde_json::Value, String> {
    admin::routines::db_call_procedure_impl(id, schema, name, params, storage).await
}

#[tauri::command]
pub async fn db_change_password(
    id: String,
    username: String,
    host: String,
    new_password: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    admin::users::db_change_password_impl(id, username, host, new_password, storage).await
}

#[tauri::command]
pub async fn db_create_database(
    id: String,
    db_name: String,
    charset: String,
    collate: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    admin::capacity::db_create_database_impl(id, db_name, charset, collate, storage).await
}

#[tauri::command]
pub async fn db_create_user(
    id: String,
    username: String,
    host: String,
    password: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    admin::users::db_create_user_impl(id, username, host, password, storage).await
}

#[tauri::command]
pub async fn db_data_dictionary(
    id: String,
    schema: String,
    ss_schema: Option<String>,
    // 可选：仅生成这些表的字典（单表/多选）；None 或空 → 整库全部基表
    tables: Option<Vec<String>>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, super::driver::DriverRegistry>,
    ss_pool: State<'_, SsPool>,
) -> Result<Vec<DictTable>, String> {
    admin::metadata::db_data_dictionary_impl(
        id, schema, ss_schema, tables, storage, duck_pool, registry, ss_pool,
    )
    .await
}

#[tauri::command]
pub async fn db_drop_database(
    id: String,
    db_name: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    admin::capacity::db_drop_database_impl(id, db_name, storage).await
}

#[tauri::command]
pub async fn db_drop_partition(
    id: String,
    schema: String,
    table: String,
    partition_name: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    admin::replication::db_drop_partition_impl(id, schema, table, partition_name, storage).await
}

#[tauri::command]
pub async fn db_drop_routine(
    id: String,
    schema: String,
    name: String,
    routine_type: String, // "PROCEDURE" | "FUNCTION"
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    admin::routines::db_drop_routine_impl(id, schema, name, routine_type, storage).await
}

#[tauri::command]
pub async fn db_drop_user(
    id: String,
    username: String,
    host: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    admin::users::db_drop_user_impl(id, username, host, storage).await
}

#[tauri::command]
pub async fn db_er_data(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<ErData, String> {
    admin::metadata::db_er_data_impl(id, schema, storage, ss_pool, duck_pool, registry).await
}

#[tauri::command]
pub async fn db_explain(
    id: String,
    sql_text: String,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<Vec<ExplainRow>, String> {
    admin::diagnostics::db_explain_impl(id, sql_text, storage, duck_pool, registry).await
}

#[tauri::command]
pub async fn db_fulltext_search(
    id: String,
    schema: String,
    tables: Vec<String>,
    search: String,
    limit_per_table: Option<i64>,
    storage: State<'_, StorageState>,
) -> Result<Vec<SearchHit>, String> {
    admin::metadata::db_fulltext_search_impl(id, schema, tables, search, limit_per_table, storage)
        .await
}

#[tauri::command]
pub async fn db_grant_privilege(
    id: String,
    username: String,
    host: String,
    privilege: String,
    target: String,
    grant_option: Option<bool>,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    admin::users::db_grant_privilege_impl(
        id,
        username,
        host,
        privilege,
        target,
        grant_option,
        storage,
    )
    .await
}

#[tauri::command]
pub async fn db_health_check(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<HealthItem>, String> {
    admin::diagnostics::db_health_check_impl(id, schema, storage).await
}

#[tauri::command]
pub async fn db_instance_info(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
) -> Result<InstanceInfo, String> {
    admin::capacity::db_instance_info_impl(id, schema, storage).await
}

#[tauri::command]
pub async fn db_instance_metrics(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<InstanceMetrics, String> {
    admin::metadata::db_instance_metrics_impl(id, storage).await
}

#[tauri::command]
pub async fn db_kill_process(
    id: String,
    process_id: u64,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    admin::process::db_kill_process_impl(id, process_id, storage).await
}

#[tauri::command]
pub async fn db_list_partitions(
    id: String,
    schema: String,
    table: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<PartitionInfo>, String> {
    admin::replication::db_list_partitions_impl(id, schema, table, storage).await
}

#[tauri::command]
pub async fn db_list_sequences(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<SequenceInfo>, String> {
    admin::replication::db_list_sequences_impl(id, schema, storage).await
}

#[tauri::command]
pub async fn db_list_users(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<UserEntry>, String> {
    admin::diagnostics::db_list_users_impl(id, storage).await
}

#[tauri::command]
pub async fn db_process_list(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<ProcessEntry>, String> {
    admin::process::db_process_list_impl(id, storage).await
}

#[tauri::command]
pub async fn db_replication_status(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<ReplicationStatus, String> {
    admin::replication::db_replication_status_impl(id, storage).await
}

#[tauri::command]
pub async fn db_revoke_privilege(
    id: String,
    username: String,
    host: String,
    privilege: String,
    target: String,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    admin::users::db_revoke_privilege_impl(id, username, host, privilege, target, storage).await
}

#[tauri::command]
pub async fn db_set_auto_increment(
    id: String,
    schema: String,
    table: String,
    value: i64,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    admin::replication::db_set_auto_increment_impl(id, schema, table, value, storage).await
}

#[tauri::command]
pub async fn db_set_user_lock(
    id: String,
    username: String,
    host: String,
    locked: bool,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    admin::users::db_set_user_lock_impl(id, username, host, locked, storage).await
}

#[tauri::command]
pub async fn db_show_variables(
    id: String,
    kind: String, // "variables" | "status" | "global_variables" | "global_status"
    storage: State<'_, StorageState>,
) -> Result<Vec<VarEntry>, String> {
    admin::capacity::db_show_variables_impl(id, kind, storage).await
}

#[tauri::command]
pub async fn db_slow_queries(
    id: String,
    limit: u64,
    storage: State<'_, StorageState>,
) -> Result<Vec<SlowQueryEntry>, String> {
    admin::diagnostics::db_slow_queries_impl(id, limit, storage).await
}

#[tauri::command]
pub async fn db_table_sizes(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<TableSizeEntry>, String> {
    admin::capacity::db_table_sizes_impl(id, schema, storage).await
}

#[tauri::command]
pub async fn db_terminate_process(
    id: String,
    process_id: u64,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    admin::process::db_terminate_process_impl(id, process_id, storage).await
}

#[tauri::command]
pub async fn db_truncate_partition(
    id: String,
    schema: String,
    table: String,
    partition_name: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    admin::replication::db_truncate_partition_impl(id, schema, table, partition_name, storage).await
}

// ── 客户端标识 ────────────────────────────────────────────────────────────────

const CLIENT_TAG: &str = "/* DBTerm */";
#[path = "db_import/mod.rs"]
mod db_import;
#[path = "db_sql_file/mod.rs"]
mod db_sql_file;
#[path = "db_extra/mysql_publication.rs"]
mod mysql_publication;
#[path = "sql_file_reader.rs"]
pub(super) mod sql_file_reader;
#[path = "db_extra/table_ops/mod.rs"]
mod table_ops;
#[cfg(test)]
use table_ops::mysql_copy_table_atomic;
pub(crate) use table_ops::DeleteBaseline;
#[cfg(test)]
pub(super) use table_ops::{duck_insert_rows_impl, sqlite_exec_ddl, ss_insert_rows_impl};
pub(super) use table_ops::{
    execute_ss_batch_statement, mysql_insert_rows, pg_insert_rows, run_atomic_native_batch,
    run_atomic_ss_batch, sqlite_insert_rows_impl, validate_native_insert_rows,
};
fn tag_sql(sql: &str) -> String {
    format!("{CLIENT_TAG} {sql}")
}

// ── 扩展连接配置（与前端 DbExtra 对应）────────────────────────────────────────

#[derive(serde::Deserialize, Default)]
struct DbConnCfg {
    #[serde(rename = "connectTimeout", default)]
    connect_timeout: u64,
    #[serde(rename = "sslMode", default)]
    ssl_mode: String,
    #[serde(rename = "sslCa", default)]
    ssl_ca: String,
    #[serde(rename = "sslCert", default)]
    ssl_cert: String,
    #[serde(rename = "sslKey", default)]
    ssl_key: String,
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
    #[serde(rename = "pgSearchPath", default)]
    pg_search_path: String,
    #[serde(rename = "pgAppName", default)]
    pg_app_name: String,
}

impl DbConnCfg {
    fn from_config(c: &ConnConfig) -> Result<Self, String> {
        let Some(raw) = c.extra_json.as_deref().filter(|s| !s.trim().is_empty()) else {
            return Ok(Self::default());
        };
        let value: serde_json::Value = serde_json::from_str(raw)
            .map_err(|_| "数据库连接配置格式错误，已拒绝连接".to_string())?;
        if !value.is_object() {
            return Err("数据库连接配置格式错误，已拒绝连接".into());
        }
        serde_json::from_value(value).map_err(|_| "数据库连接配置格式错误，已拒绝连接".to_string())
    }
    fn timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(if self.connect_timeout == 0 {
            30
        } else {
            self.connect_timeout.clamp(3, 300)
        })
    }
    /// 取 SSH 隧道密码：优先 extra_json 中的值，若为空则从 keychain 读取。
    fn tunnel_password(&self, conn_id: &str) -> Result<String, String> {
        self.tunnel_password_with(conn_id, crate::keychain::get_password)
    }
    fn tunnel_password_with(
        &self,
        conn_id: &str,
        lookup: impl FnOnce(&str) -> Result<Option<String>, String>,
    ) -> Result<String, String> {
        if matches!(self.ssh_auth_type.as_str(), "agent" | "none") {
            return Ok(String::new());
        }
        if !self.ssh_password.is_empty() {
            return Ok(self.ssh_password.clone());
        }
        lookup(&format!("{conn_id}::ssh-tunnel"))
            .map_err(|_| "读取数据库 SSH 隧道凭据失败，已拒绝连接".to_string())
            .map(Option::unwrap_or_default)
    }
}

// ── 本地 helpers ──────────────────────────────────────────────────────────────

async fn load_conn(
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

/// 只读护栏：连接标记只读时拒绝写/DDL/管理操作（应用层，引擎无关，不依赖会话只读语义对 DDL 的覆盖）。
fn ensure_writable(config: &ConnConfig) -> Result<(), String> {
    if config.read_only == Some(true) {
        return Err("该连接为只读模式，已拒绝写/DDL/管理操作".to_string());
    }
    Ok(())
}

/// 标识符校验：只允许字母、数字、下划线、美元符和 Unicode 字母字符
fn validate_ident(s: &str) -> Result<(), String> {
    if s.is_empty() || s.len() > 128 {
        return Err(format!("非法标识符: {s:?}"));
    }
    if s.chars()
        .any(|c| !c.is_alphanumeric() && c != '_' && c != '$')
    {
        return Err(format!(
            "标识符含非法字符（只允许字母、数字、_ 和 $）: {s:?}"
        ));
    }
    Ok(())
}

/// MySQL 标识符引用（反引号，内部反引号转义为双反引号）
fn q_mysql(s: &str) -> String {
    format!("`{}`", s.replace('`', "``"))
}

/// 双引号标识符引用（PostgreSQL / ANSI SQL）
fn q_dq(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// WHERE 子句安全校验：用 sqlparser 解析 AST，只允许安全的比较/逻辑表达式
/// 拒绝：子查询、UNION、INSERT/UPDATE/DELETE、存储过程调用、不安全函数等
fn validate_where(w: &str) -> Result<(), String> {
    if w.trim().is_empty() {
        return Ok(());
    }
    use sqlparser::{
        dialect::GenericDialect,
        parser::Parser,
        tokenizer::{Token, Tokenizer, Whitespace},
    };
    let dialect = GenericDialect {};
    let tokens = Tokenizer::new(&dialect, w)
        .tokenize()
        .map_err(|e| format!("WHERE 子句语法错误: {e}"))?;
    if tokens.iter().any(|t| {
        matches!(
            t,
            Token::Whitespace(
                Whitespace::SingleLineComment { .. } | Whitespace::MultiLineComment(_)
            )
        )
    }) {
        return Err("WHERE 条件不允许注释，以免截断后续生成的语句".into());
    }
    let mut parser = Parser::new(&dialect).with_tokens(tokens);
    let expr = parser
        .parse_expr()
        .map_err(|e| format!("WHERE 子句语法错误: {e}"))?;
    if parser.peek_token().token != Token::EOF {
        return Err("WHERE 只能包含单个条件表达式，不能追加 SQL 语句或查询子句".into());
    }
    check_safe_expr(&expr, 0)
}

/// 递归校验 WHERE 表达式 AST，白名单允许安全节点；depth 防止深度嵌套栈溢出。
fn check_safe_expr(expr: &sqlparser::ast::Expr, depth: u32) -> Result<(), String> {
    if depth > 64 {
        return Err("WHERE 子句嵌套层数超过上限（64 层），请简化条件".to_string());
    }
    use sqlparser::ast::{Expr, FunctionArg, FunctionArgExpr, FunctionArguments};
    let d = depth + 1;
    match expr {
        // 基本运算：比较、逻辑、算术
        Expr::BinaryOp { left, right, .. } => {
            check_safe_expr(left, d)?;
            check_safe_expr(right, d)
        }
        Expr::UnaryOp { expr, .. } => check_safe_expr(expr, d),
        Expr::Nested(e) => check_safe_expr(e, d),

        // NULL 判断
        Expr::IsNull(e) | Expr::IsNotNull(e) => check_safe_expr(e, d),
        Expr::IsTrue(e)
        | Expr::IsFalse(e)
        | Expr::IsUnknown(e)
        | Expr::IsNotTrue(e)
        | Expr::IsNotFalse(e)
        | Expr::IsNotUnknown(e) => check_safe_expr(e, d),

        // 范围与集合
        Expr::Between {
            expr, low, high, ..
        } => {
            check_safe_expr(expr, d)?;
            check_safe_expr(low, d)?;
            check_safe_expr(high, d)
        }
        Expr::InList { expr, list, .. } => {
            check_safe_expr(expr, d)?;
            for e in list {
                check_safe_expr(e, d)?;
            }
            Ok(())
        }

        // 模糊匹配（any 字段为 sqlparser ≥ 0.40 新增，忽略即可）
        Expr::Like { expr, pattern, .. }
        | Expr::ILike { expr, pattern, .. }
        | Expr::SimilarTo { expr, pattern, .. } => {
            check_safe_expr(expr, d)?;
            check_safe_expr(pattern, d)
        }

        // 字面量与列名（安全）
        Expr::Value(_) => Ok(()),
        Expr::Identifier(_) | Expr::CompoundIdentifier(_) => Ok(()),
        Expr::TypedString { .. } => Ok(()), // DATE '2024-01-01' 等类型前缀字面量

        // CAST（sqlparser ≥ 0.40 合并了 TryCast/SafeCast 为 Cast 带参数）
        Expr::Cast { expr, .. } => check_safe_expr(expr, d),

        // CASE WHEN … THEN … END：条件表达式
        Expr::Case {
            operand,
            conditions,
            results,
            else_result,
        } => {
            if let Some(op) = operand {
                check_safe_expr(op, d)?;
            }
            for c in conditions {
                check_safe_expr(c, d)?;
            }
            for r in results {
                check_safe_expr(r, d)?;
            }
            if let Some(e) = else_result {
                check_safe_expr(e, d)?;
            }
            Ok(())
        }

        // 函数调用：白名单
        Expr::Function(f) => {
            let name = f.name.to_string().to_uppercase();
            // 允许的标量函数白名单（覆盖 MySQL / PostgreSQL / SQLite 常用函数）
            const SAFE: &[&str] = &[
                // 字符串
                "LOWER",
                "UPPER",
                "TRIM",
                "LTRIM",
                "RTRIM",
                "LENGTH",
                "LEN",
                "CHAR_LENGTH",
                "SUBSTR",
                "SUBSTRING",
                "LEFT",
                "RIGHT",
                "REPLACE",
                "CONCAT",
                "CONCAT_WS",
                "INSTR",
                "LOCATE",
                "POSITION",
                "LPAD",
                "RPAD",
                "REPEAT",
                "REVERSE",
                "SPACE",
                "FORMAT",
                "CHAR",
                "ASCII",
                "ORD",
                "HEX",
                "UNHEX",
                "REGEXP_LIKE",
                "REGEXP_REPLACE",
                "REGEXP_SUBSTR",
                // 数值
                "ABS",
                "CEIL",
                "CEILING",
                "FLOOR",
                "ROUND",
                "TRUNCATE",
                "TRUNC",
                "MOD",
                "POWER",
                "POW",
                "SQRT",
                "EXP",
                "LOG",
                "LOG2",
                "LOG10",
                "SIGN",
                "GREATEST",
                "LEAST",
                "RAND",
                // 日期时间
                "NOW",
                "SYSDATE",
                "CURRENT_DATE",
                "CURRENT_TIME",
                "CURRENT_TIMESTAMP",
                "DATE",
                "TIME",
                "YEAR",
                "MONTH",
                "DAY",
                "HOUR",
                "MINUTE",
                "SECOND",
                "DATE_FORMAT",
                "TO_DATE",
                "TO_CHAR",
                "TO_TIMESTAMP",
                "DATE_ADD",
                "DATE_SUB",
                "DATEDIFF",
                "TIMESTAMPDIFF",
                "TIMEDIFF",
                "ADDDATE",
                "SUBDATE",
                "LAST_DAY",
                "DAYOFWEEK",
                "DAYOFYEAR",
                "WEEK",
                "FROM_UNIXTIME",
                "UNIX_TIMESTAMP",
                "EXTRACT",
                // 类型转换
                "CAST",
                "CONVERT",
                "TO_NUMBER",
                "PARSE_DATE",
                // 空值处理
                "COALESCE",
                "IFNULL",
                "NULLIF",
                "ISNULL",
                "NVL",
                "NVL2",
                // JSON（PostgreSQL/MySQL 8+）
                "JSON_VALUE",
                "JSON_EXTRACT",
                "JSON_CONTAINS",
                "JSON_ARRAY_LENGTH",
                "JSONB_EXTRACT_PATH",
                "JSONB_EXTRACT_PATH_TEXT",
                // 聚合（允许在 HAVING 中使用）
                "COUNT",
                "SUM",
                "AVG",
                "MIN",
                "MAX",
                // 其他安全函数
                "IF",
                "IIF",
                "DECODE",
                "MD5",
                "SHA1",
                "SHA2",
                "UUID",
            ];
            if !SAFE.iter().any(|&s| s == name.as_str()) {
                return Err(format!(
                    "WHERE 子句不允许调用函数 `{name}`（如确有需要请在 SQL 编辑器中执行）"
                ));
            }
            // 递归校验函数参数
            if let FunctionArguments::List(list) = &f.args {
                for arg in &list.args {
                    match arg {
                        FunctionArg::Unnamed(FunctionArgExpr::Expr(e))
                        | FunctionArg::Named {
                            arg: FunctionArgExpr::Expr(e),
                            ..
                        } => {
                            check_safe_expr(e, d)?;
                        }
                        _ => {}
                    }
                }
            }
            Ok(())
        }

        // 明确拒绝危险构造
        Expr::Subquery(_) => Err("WHERE 子句不允许子查询（Subquery）".to_string()),
        Expr::Exists { .. } => Err("WHERE 子句不允许 EXISTS 子查询".to_string()),
        Expr::InSubquery { .. } => Err("WHERE 子句不允许 IN (子查询)".to_string()),
        Expr::AnyOp { .. } | Expr::AllOp { .. } => {
            Err("WHERE 子句不允许 ANY/ALL 子查询".to_string())
        }

        // 其他未知节点：拒绝（宁可严格误拒，不可放行注入）
        other => Err(format!(
            "WHERE 子句包含不支持的表达式（请在 SQL 编辑器中执行复杂查询）: {other}"
        )),
    }
}

/// 文件路径安全校验：必须绝对路径，禁止 `..` 上跳、隐藏分量、NUL、Windows 设备命名空间。
pub(crate) fn validate_path(path: &str) -> Result<(), String> {
    if path.contains('\0') {
        return Err("文件路径包含非法字符（NUL）".to_string());
    }
    // Windows 设备/verbatim 命名空间 \\?\ \\.\ 可绕过路径规范化，拒绝
    if path.starts_with(r"\\?\") || path.starts_with(r"\\.\") {
        return Err("文件路径不允许使用设备命名空间".to_string());
    }
    let p = std::path::Path::new(path);
    if !p.is_absolute() {
        return Err("文件路径必须是绝对路径".to_string());
    }
    for c in p.components() {
        match c {
            // `..` 上跳是目录穿越的主要载体（原实现只挡 .foo 隐藏项，漏了 ParentDir）
            std::path::Component::ParentDir => {
                return Err("文件路径不允许包含 .. 上跳分量".to_string());
            }
            std::path::Component::Normal(s) if s.to_string_lossy().starts_with('.') => {
                return Err(
                    "文件路径不允许包含隐藏目录或隐藏文件（以 . 开头的路径分量）".to_string(),
                );
            }
            _ => {}
        }
    }
    Ok(())
}

// ── 本地连接函数 ──────────────────────────────────────────────────────────────

async fn mysql_connect(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<
    (
        sqlx::mysql::MySqlConnection,
        Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
    ),
    String,
> {
    use crate::commands::query::MySqlPwdExt;
    use crate::db_tunnel::{DbTunnel, DbTunnelCfg};
    use crate::tester::expand_home;
    use sqlx::{mysql::MySqlConnectOptions, ConnectOptions};

    let cfg = DbConnCfg::from_config(config)?;
    let tls_mode = crate::commands::query::mysql_tls_mode(config, &cfg.ssl_mode)?;
    let user = config.username.as_deref().unwrap_or("root");
    let db = config.database.as_deref().unwrap_or("");
    let pwd = password.unwrap_or("");

    let tunnel: Option<std::sync::Arc<DbTunnel>>;
    let (h, p) = if cfg.ssh_tunnel {
        let tcfg = DbTunnelCfg {
            host: cfg.ssh_host.clone(),
            port: cfg.ssh_port,
            user: cfg.ssh_user.clone(),
            auth_type: cfg.ssh_auth_type.clone(),
            password: cfg.tunnel_password(&config.id)?,
            key_path: cfg.ssh_key_path.clone(),
        };
        let t = DbTunnel::open_shared(
            &config.id,
            &tcfg,
            config.host.as_deref().unwrap_or("127.0.0.1"),
            config.port.unwrap_or(3306),
        )
        .await?;
        let lp = t.local_port;
        tunnel = Some(t);
        ("127.0.0.1".to_string(), lp)
    } else {
        tunnel = None;
        (
            config.host.as_deref().unwrap_or("127.0.0.1").to_string(),
            config.port.unwrap_or(3306),
        )
    };

    let mut opts = MySqlConnectOptions::new()
        .host(&h)
        .port(p)
        .username(user)
        .password_opt(pwd);
    if !db.is_empty() {
        opts = opts.database(db);
    }

    opts = opts.ssl_mode(tls_mode);
    if !cfg.ssl_ca.is_empty() {
        opts = opts.ssl_ca(expand_home(&cfg.ssl_ca));
    }
    if !cfg.ssl_cert.is_empty() {
        opts = opts.ssl_client_cert(expand_home(&cfg.ssl_cert));
    }
    if !cfg.ssl_key.is_empty() {
        opts = opts.ssl_client_key(expand_home(&cfg.ssl_key));
    }

    let conn = tokio::time::timeout(cfg.timeout(), opts.connect())
        .await
        .map_err(|_| "连接超时".to_string())?
        .map_err(|e| format!("连接失败: {e}"))?;

    Ok((conn, tunnel))
}

async fn pg_connect(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<
    (
        sqlx::postgres::PgConnection,
        Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
    ),
    String,
> {
    use crate::db_tunnel::{DbTunnel, DbTunnelCfg};
    use crate::tester::expand_home;
    use sqlx::{postgres::PgConnectOptions, ConnectOptions};

    let cfg = DbConnCfg::from_config(config)?;
    let tls_mode = crate::commands::query::pg_tls_mode(config, &cfg.ssl_mode)?;
    let user = config.username.as_deref().unwrap_or("postgres");
    let db = config.database.as_deref().unwrap_or("postgres");
    let pwd = password.unwrap_or("");

    let tunnel: Option<std::sync::Arc<DbTunnel>>;
    let (h, p) = if cfg.ssh_tunnel {
        let tcfg = DbTunnelCfg {
            host: cfg.ssh_host.clone(),
            port: cfg.ssh_port,
            user: cfg.ssh_user.clone(),
            auth_type: cfg.ssh_auth_type.clone(),
            password: cfg.tunnel_password(&config.id)?,
            key_path: cfg.ssh_key_path.clone(),
        };
        let t = DbTunnel::open_shared(
            &config.id,
            &tcfg,
            config.host.as_deref().unwrap_or("127.0.0.1"),
            config.port.unwrap_or(5432),
        )
        .await?;
        let lp = t.local_port;
        tunnel = Some(t);
        ("127.0.0.1".to_string(), lp)
    } else {
        tunnel = None;
        (
            config.host.as_deref().unwrap_or("127.0.0.1").to_string(),
            config.port.unwrap_or(5432),
        )
    };

    let app_name = if cfg.pg_app_name.is_empty() {
        "DBTerm"
    } else {
        cfg.pg_app_name.as_str()
    };
    let mut opts = PgConnectOptions::new()
        .host(&h)
        .port(p)
        .username(user)
        .password(pwd)
        .database(db)
        .application_name(app_name);

    opts = opts.ssl_mode(tls_mode);
    if !cfg.ssl_ca.is_empty() {
        opts = opts.ssl_root_cert(expand_home(&cfg.ssl_ca));
    }
    if !cfg.ssl_cert.is_empty() {
        opts = opts.ssl_client_cert(expand_home(&cfg.ssl_cert));
    }
    if !cfg.ssl_key.is_empty() {
        opts = opts.ssl_client_key(expand_home(&cfg.ssl_key));
    }

    let mut conn = tokio::time::timeout(cfg.timeout(), opts.connect())
        .await
        .map_err(|_| "连接超时".to_string())?
        .map_err(|e| format!("连接失败: {e}"))?;

    // PG0.4: 只读双保险
    if config.read_only == Some(true) {
        sqlx::query("SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY")
            .execute(&mut conn)
            .await
            .ok();
    }

    // PG0.1: 自定义 search_path（逐项白名单校验防止 SQL 注入，与 query.rs 保持一致）
    if !cfg.pg_search_path.is_empty() {
        let mut safe_parts: Vec<String> = Vec::new();
        for s in cfg
            .pg_search_path
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if s == "$user" {
                safe_parts.push("\"$user\"".to_string());
            } else if s.len() <= 128
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
            {
                safe_parts.push(format!("\"{}\"", s.replace('"', "\"\"")));
            } else {
                log::warn!("search_path 含非法 schema 名 '{s}'，已跳过");
            }
        }
        if !safe_parts.is_empty() {
            let _ = sqlx::query(&format!("SET search_path TO {}", safe_parts.join(", ")))
                .execute(&mut conn)
                .await;
        }
    }

    Ok((conn, tunnel))
}

/// MySQL Row → Vec<Option<String>>（与 query.rs mysql_cell 一致）
fn mysql_row_to_strings(row: &sqlx::mysql::MySqlRow) -> Vec<Option<String>> {
    use sqlx::Row;
    (0..row.columns().len())
        .map(|i| {
            if matches!(row.try_get::<Option<String>, _>(i), Ok(None)) {
                return None;
            }
            // 注意：MySQL 无真正布尔类型（BOOL=TINYINT(1)）；若先尝试 bool，
            // 值为 0/1 的整数列会被解码成 "true"/"false" 导致导出/显示错误，故整数优先。
            None.or_else(|| row.try_get::<i8, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<i16, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<i32, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<i64, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<u8, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<u16, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<u32, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<u64, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<f32, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<f64, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| {
                    row.try_get::<chrono::NaiveDate, _>(i)
                        .ok()
                        .map(|v| v.to_string())
                })
                .or_else(|| {
                    row.try_get::<chrono::NaiveDateTime, _>(i)
                        .ok()
                        .map(|v| v.to_string())
                })
                .or_else(|| {
                    row.try_get::<chrono::NaiveTime, _>(i)
                        .ok()
                        .map(|v| v.to_string())
                })
                // MySQL TIME 范围（-838:59:59 ~ 838:59:59）超出 NaiveTime（仅 0~24h）；
                // duration 类列常 >24h，必须用 MySqlTime 兜底，否则非空值会被读成 None 写入 NULL
                .or_else(|| {
                    row.try_get::<sqlx::mysql::types::MySqlTime, _>(i)
                        .ok()
                        .map(|v| v.to_string())
                })
                .or_else(|| row.try_get::<String, _>(i).ok())
                .or_else(|| {
                    row.try_get::<Vec<u8>, _>(i).ok().map(|b|
                // 二进制：优先尝试 UTF-8，否则导出为 MySQL hex 字面量 0xABCD
                String::from_utf8(b.clone()).unwrap_or_else(|_| format!("0x{}", hex::encode(&b))))
                })
                // 最终兜底：DECIMAL/NEWDECIMAL 等以 ASCII 文本编码，但其类型不被 String/Vec<u8> 的兼容
                // 检查接受（compatible 不含 NewDecimal），会被上面所有解码器漏掉而误判为 NULL。
                // try_get_unchecked 跳过类型兼容检查直接 decode：DECIMAL → "123.45"，SQL NULL → Err → None。
                .or_else(|| row.try_get_unchecked::<String, _>(i).ok())
                .or_else(|| {
                    row.try_get_unchecked::<Vec<u8>, _>(i).ok().map(|b| {
                        String::from_utf8(b.clone())
                            .unwrap_or_else(|_| format!("0x{}", hex::encode(&b)))
                    })
                })
        })
        .collect()
}

/// CSV 单元格转义：字符串加双引号，内部双引号转义为双双引号
fn csv_escape(v: &Option<String>) -> String {
    match v {
        None => String::new(),
        Some(s) => {
            if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.clone()
            }
        }
    }
}

/// 标准 SQL 字符串转义（PG / SQLite / Oracle / SQLServer / DuckDB / ClickHouse）：
/// 仅把单引号翻倍，不用 MySQL 的反斜杠转义（这些库默认不识别反斜杠转义，会损坏数据）。
fn sql_escape_value_std(v: &Option<String>) -> String {
    match v {
        None => "NULL".to_string(),
        Some(s) => {
            if s.starts_with("0x") && s.len() > 2 && s[2..].chars().all(|c| c.is_ascii_hexdigit()) {
                return s.clone();
            }
            format!("'{}'", s.replace('\'', "''"))
        }
    }
}

use db_migration::strategies::clickhouse::string_literal as clickhouse_string_literal;

// ── 结果结构体 ────────────────────────────────────────────────────────────────

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub inserted: u64,
    pub skipped: u64,
    pub errors: Vec<String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlExecResult {
    pub executed: u64,
    pub failed: u64,
    pub errors: Vec<String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnChange {
    pub name: String,
    pub before: ColumnInfo,
    pub after: ColumnInfo,
    pub before_definition: Option<String>,
    pub after_definition: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructureDiff {
    pub added: Vec<ColumnInfo>,
    pub removed: Vec<ColumnInfo>,
    pub modified: Vec<ColumnChange>,
    pub alter_sql: String,
    pub danger_drops: Vec<String>, // DROP COLUMN 列名，前端高亮警告
    pub table_options: Option<TableOptionsDiff>,
    pub alter_block_reason: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableOptionsDiff {
    pub kind: String,
    pub source: String,
    pub target: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateResult {
    pub total_rows: u64,
    pub migrated_rows: u64,
    pub skipped_rows: u64,
    pub failed_rows: u64,
    pub elapsed_ms: u64,
    pub errors: Vec<String>,
}

/// 迁移高级选项（全部可选，未传时取默认值——保持旧行为）
#[derive(serde::Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MigrateOptions {
    /// 冲突处理：error（默认，主键冲突报错）| ignore（跳过冲突行）| upsert（按主键更新）
    pub conflict_mode: Option<String>,
    /// 迁移内容：both（默认，结构+数据）| structure（仅结构）| data（仅数据）
    pub content: Option<String>,
    /// 只迁移满足条件的行（不含 WHERE 关键字）
    pub where_clause: Option<String>,
    /// 限制迁移行数（0 / 不传 = 不限制）
    pub row_limit: Option<u64>,
    /// 迁移期间禁用外键检查
    pub disable_fk: Option<bool>,
    /// 整表事务包裹，出错回滚（仅写入阶段）
    pub use_transaction: Option<bool>,
    /// 遇错处理：stop（默认，遇错停止）| skip（跳过错误行继续，并记录）
    pub error_mode: Option<String>,
    /// 列映射：[源列, 目标列] 对；提供时仅迁移这些列并按映射写入
    pub column_map: Option<Vec<[String; 2]>>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupResult {
    pub tables_done: u64,
    pub total_rows: u64,
    pub file_size: u64,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessEntry {
    pub process_id: u64,
    pub user: String,
    pub host: String,
    pub database: String,
    pub command: String,
    pub time_secs: u64,
    pub state: String,
    pub info: Option<String>,
}

// ── 1. db_insert_rows ─────────────────────────────────────────────────────────
#[path = "draft_insert.rs"]
mod draft_insert;
pub(crate) use draft_insert::InsertDraft;
#[tauri::command]
pub async fn db_insert_drafts(
    id: String,
    schema: String,
    table: String,
    ss_schema: Option<String>,
    rows: Vec<InsertDraft>,
    storage: State<'_, StorageState>,
    registry: State<'_, DriverRegistry>,
) -> Result<u64, String> {
    draft_insert::db_insert_drafts(id, schema, table, ss_schema, rows, storage, registry).await
}

#[tauri::command]
pub async fn db_insert_rows(
    id: String,
    schema: String,
    table: String,
    columns: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    ss_pool: State<'_, SsPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<u64, String> {
    table_ops::insert_rows(
        id, schema, table, columns, rows, storage, duck_pool, ss_pool, registry,
    )
    .await
}

#[cfg(test)]
mod batch_insert_atomicity_tests {
    use super::*;

    pub(super) async fn sqlite_fixture() -> (ConnConfig, sqlx::SqlitePool, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "dbterm-batch-{}.sqlite",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::File::create(&path).unwrap();
        let config = serde_json::from_value(serde_json::json!({
            "id":"batch-test","name":"batch-test","type":"sqlite","filePath":path.to_str().unwrap(),
            "useSsl":false,"createdAt":0,"updatedAt":0
        }))
        .unwrap();
        let pool = sqlx::SqlitePool::connect(&super::super::query::sqlite_url(&config).unwrap())
            .await
            .unwrap();
        sqlx::query("CREATE TABLE batch_rows(id TEXT PRIMARY KEY, value TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        (config, pool, path)
    }

    #[tokio::test]
    async fn sqlite_later_duplicate_rolls_back_every_insert() {
        let (config, pool, path) = sqlite_fixture().await;
        let result = sqlite_insert_rows_impl(
            &config,
            "main",
            "batch_rows",
            &["id".into(), "value".into()],
            &[
                vec![Some("1".into()), Some("first".into())],
                vec![Some("1".into()), Some("second".into())],
            ],
        )
        .await;
        assert!(result.is_err());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM batch_rows")
            .fetch_one(&pool)
            .await
            .unwrap();
        pool.close().await;
        std::fs::remove_file(path).unwrap();
        assert_eq!(count, 0, "failed batch must leave no earlier inserted rows");
    }

    #[tokio::test]
    async fn sqlite_valid_batch_commits_every_row() {
        let (config, pool, path) = sqlite_fixture().await;
        let inserted = sqlite_insert_rows_impl(
            &config,
            "main",
            "batch_rows",
            &["id".into(), "value".into()],
            &[
                vec![Some("1".into()), None],
                vec![Some("2".into()), Some("".into())],
            ],
        )
        .await
        .unwrap();
        assert_eq!(inserted, 2);
        let rows: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT id,value FROM batch_rows ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(
            rows,
            vec![("1".into(), None), ("2".into(), Some("".into()))]
        );
        pool.close().await;
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn sqlite_malformed_later_row_leaves_existing_rows_untouched() {
        let (config, pool, path) = sqlite_fixture().await;
        sqlx::query("INSERT INTO batch_rows VALUES('existing','keep')")
            .execute(&pool)
            .await
            .unwrap();
        let result = sqlite_insert_rows_impl(
            &config,
            "main",
            "batch_rows",
            &["id".into(), "value".into()],
            &[vec![Some("1".into()), None], vec![Some("2".into())]],
        )
        .await;
        assert!(result.is_err());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM batch_rows")
            .fetch_one(&pool)
            .await
            .unwrap();
        pool.close().await;
        std::fs::remove_file(path).unwrap();
        assert_eq!(count, 1);
    }

    #[tokio::test]
    #[ignore = "requires explicitly selected disposable local MySQL: DBTERM_TEST_MYSQL_PORT"]
    async fn mysql_rejects_nontransactional_target_and_rolls_back_later_chunk() {
        let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let config: ConnConfig = serde_json::from_value(serde_json::json!({
            "id":"batch-local-test","name":"batch-local-test","type":"mysql","host":"127.0.0.1",
            "port":port,"username":"root","useSsl":false,"createdAt":0,"updatedAt":0
        }))
        .unwrap();
        let db = format!("dbterm_batch_{}", uuid::Uuid::new_v4().simple());
        let (mut conn, _) = mysql_connect(&config, None).await.unwrap();
        sqlx::query(&format!("CREATE DATABASE `{db}`"))
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!(
            "CREATE TABLE `{db}`.legacy(id VARCHAR(20) PRIMARY KEY) ENGINE=MyISAM"
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        let legacy = mysql_insert_rows(
            &config,
            None,
            &db,
            "legacy",
            &["id".into()],
            &[vec![Some("1".into())]],
        )
        .await;
        let legacy_count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{db}`.legacy"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!(
            "CREATE TABLE `{db}`.safe(id VARCHAR(20) PRIMARY KEY) ENGINE=InnoDB"
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        let mut rows: Vec<_> = (0..201).map(|i| vec![Some(i.to_string())]).collect();
        rows.push(vec![Some("0".into())]);
        let duplicate = mysql_insert_rows(&config, None, &db, "safe", &["id".into()], &rows).await;
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{db}`.safe"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        let import_result =
            import_rows_stop(&config, None, &db, "safe", &["id".into()], &rows).await;
        let import_count: i64 =
            sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {}.safe", q_mysql(&db)))
                .fetch_one(&mut conn)
                .await
                .unwrap();
        assert!(import_result.is_err());
        assert_eq!(
            import_count, 0,
            "stop-mode file import must roll back all chunks"
        );
        let valid = mysql_insert_rows(
            &config,
            None,
            &db,
            "safe",
            &["id".into()],
            &[vec![Some("valid".into())], vec![Some("also-valid".into())]],
        )
        .await;
        sqlx::query(&format!(
            "CREATE TABLE `{db}`.fractional(value DECIMAL(4,1)) ENGINE=InnoDB"
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        let conversion = mysql_insert_rows(
            &config,
            None,
            &db,
            "fractional",
            &["value".into()],
            &[vec![Some("1.25".into())]],
        )
        .await;
        let fractional_count: i64 =
            sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{db}`.fractional"))
                .fetch_one(&mut conn)
                .await
                .unwrap();
        sqlx::query(&format!("DROP DATABASE `{db}`"))
            .execute(&mut conn)
            .await
            .unwrap();
        assert!(legacy.is_err(), "nontransactional target must be refused");
        assert_eq!(legacy_count, 0);
        assert!(duplicate.is_err());
        assert_eq!(count, 0);
        assert_eq!(valid.unwrap(), 2);
        assert!(
            conversion.is_err(),
            "warning-producing coercion must roll back"
        );
        assert_eq!(fractional_count, 0);
    }

    #[tokio::test]
    #[ignore = "requires explicitly selected disposable local PostgreSQL: DBTERM_TEST_PG_PORT"]
    async fn pg_later_chunk_duplicate_rolls_back_first_chunk() {
        let port: u16 = std::env::var("DBTERM_TEST_PG_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let config: ConnConfig = serde_json::from_value(serde_json::json!({
            "id":"batch-local-test","name":"batch-local-test","type":"postgres","host":"127.0.0.1",
            "port":port,"username":"postgres","database":"postgres","useSsl":false,"createdAt":0,"updatedAt":0
        })).unwrap();
        let schema = format!("dbterm_batch_{}", uuid::Uuid::new_v4().simple());
        let (mut conn, _) = pg_connect(&config, None).await.unwrap();
        sqlx::query(&format!("CREATE SCHEMA {schema}"))
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!(
            "CREATE TABLE {schema}.batch_rows(id TEXT PRIMARY KEY)"
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        let mut rows: Vec<_> = (0..201).map(|i| vec![Some(i.to_string())]).collect();
        rows.push(vec![Some("0".into())]);
        let result =
            pg_insert_rows(&config, None, &schema, "batch_rows", &["id".into()], &rows).await;
        let import_result =
            import_rows_stop(&config, None, &schema, "batch_rows", &["id".into()], &rows).await;
        assert!(import_result.is_err());
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {schema}.batch_rows"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
            .execute(&mut conn)
            .await
            .unwrap();
        assert!(result.is_err());
        assert_eq!(count, 0);
    }
}

#[path = "pg_write_types.rs"]
mod pg_write_types;

#[cfg(test)]
#[path = "pg_insert_fidelity_tests.rs"]
mod pg_insert_fidelity_tests;

#[path = "optimistic_delete.rs"]
mod optimistic_delete;

// ── 2. db_delete_rows ─────────────────────────────────────────────────────────

#[tauri::command]
pub async fn db_delete_rows(
    id: String,
    schema: String,
    table: String,
    ss_schema: Option<String>,
    pk_columns: Vec<String>,
    pk_values_list: Vec<Vec<Option<String>>>,
    baseline: Option<DeleteBaseline>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    ss_pool: State<'_, SsPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<u64, String> {
    table_ops::delete_rows(
        id,
        schema,
        table,
        ss_schema,
        pk_columns,
        pk_values_list,
        baseline,
        storage,
        duck_pool,
        ss_pool,
        registry,
    )
    .await
}

#[cfg(test)]
async fn delete_rows_for_test(
    config: ConnConfig,
    schema: &str,
    table: &str,
    pk_columns: &[String],
    pk_values_list: &[Vec<Option<String>>],
    baseline: DeleteBaseline,
) -> Result<u64, String> {
    baseline.validate(pk_columns, pk_values_list)?;
    ensure_writable(&config)?;
    let id = config.id.clone();
    let duck_pool: DuckPool = std::sync::Arc::new(tokio::sync::Mutex::new(Default::default()));
    let ss_pool: SsPool = std::sync::Arc::new(tokio::sync::Mutex::new(Default::default()));
    let registry: DriverRegistry = std::sync::Arc::new(tokio::sync::Mutex::new(Default::default()));
    table_ops::delete_rows_with_config(
        id,
        schema.into(),
        table.into(),
        None,
        pk_columns.to_vec(),
        pk_values_list.to_vec(),
        baseline,
        config,
        None,
        &duck_pool,
        &ss_pool,
        &registry,
    )
    .await
}

#[cfg(test)]
#[path = "optimistic_delete_tests.rs"]
mod optimistic_delete_tests;

#[cfg(test)]
#[path = "pg_delete_fidelity_tests.rs"]
mod pg_delete_fidelity_tests;

#[cfg(test)]
mod delete_atomicity_tests {
    use super::*;

    fn baseline(rows: &[(Option<&str>, Option<&str>)]) -> DeleteBaseline {
        DeleteBaseline {
            columns: vec!["id".into(), "value".into()],
            rows: rows
                .iter()
                .map(|(id, value)| vec![id.map(str::to_string), value.map(str::to_string)])
                .collect(),
        }
    }

    fn mysql_id_tag_baseline(rows: &[(Option<&str>, Option<&str>)]) -> DeleteBaseline {
        DeleteBaseline {
            columns: vec!["id".into(), "tag".into()],
            rows: rows
                .iter()
                .map(|(id, tag)| vec![id.map(str::to_string), tag.map(str::to_string)])
                .collect(),
        }
    }

    async fn fixture() -> (ConnConfig, sqlx::SqlitePool, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "dbterm-delete-{}.sqlite",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::File::create(&path).unwrap();
        let config = serde_json::from_value(serde_json::json!({
            "id":"delete-test","name":"delete-test","type":"sqlite","filePath":path.to_str().unwrap(),
            "useSsl":false,"createdAt":0,"updatedAt":0
        })).unwrap();
        let pool = sqlx::SqlitePool::connect(&super::super::query::sqlite_url(&config).unwrap())
            .await
            .unwrap();
        sqlx::query("CREATE TABLE delete_rows(id TEXT UNIQUE, value TEXT); INSERT INTO delete_rows VALUES('1','first'),('2','second'),(NULL,'null-key')").execute(&pool).await.unwrap();
        (config, pool, path)
    }

    #[tokio::test]
    async fn sqlite_later_trigger_failure_restores_earlier_deleted_row() {
        let (config, pool, path) = fixture().await;
        sqlx::query("CREATE TRIGGER block_second BEFORE DELETE ON delete_rows WHEN OLD.id='2' BEGIN SELECT RAISE(ABORT,'blocked'); END").execute(&pool).await.unwrap();
        let result = delete_rows_for_test(
            config,
            "main",
            "delete_rows",
            &["id".into()],
            &[vec![Some("1".into())], vec![Some("2".into())]],
            baseline(&[(Some("1"), Some("first")), (Some("2"), Some("second"))]),
        )
        .await;
        assert!(result.is_err());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM delete_rows")
            .fetch_one(&pool)
            .await
            .unwrap();
        pool.close().await;
        std::fs::remove_file(path).unwrap();
        assert_eq!(
            count, 3,
            "failed delete batch must restore earlier deletion"
        );
    }

    #[tokio::test]
    async fn sqlite_malformed_later_key_leaves_all_rows() {
        let (config, pool, path) = fixture().await;
        let result = delete_rows_for_test(
            config,
            "main",
            "delete_rows",
            &["id".into()],
            &[vec![Some("1".into())], vec![]],
            baseline(&[(Some("1"), Some("first")), (Some("2"), Some("second"))]),
        )
        .await;
        assert!(result.is_err());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM delete_rows")
            .fetch_one(&pool)
            .await
            .unwrap();
        pool.close().await;
        std::fs::remove_file(path).unwrap();
        assert_eq!(count, 3);
    }

    #[tokio::test]
    async fn sqlite_null_key_predicate_deletes_the_selected_row() {
        let (config, pool, path) = fixture().await;
        let result = delete_rows_for_test(
            config,
            "main",
            "delete_rows",
            &["id".into()],
            &[vec![None]],
            baseline(&[(None, Some("null-key"))]),
        )
        .await;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM delete_rows WHERE id IS NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
        pool.close().await;
        std::fs::remove_file(path).unwrap();
        assert_eq!(result.unwrap(), 1);
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn sqlite_nonunique_locator_rolls_back_instead_of_deleting_multiple_rows() {
        let (config, pool, path) = fixture().await;
        sqlx::query("UPDATE delete_rows SET value='duplicate' WHERE id IS NOT NULL")
            .execute(&pool)
            .await
            .unwrap();
        let result = delete_rows_for_test(
            config,
            "main",
            "delete_rows",
            &["value".into()],
            &[vec![Some("duplicate".into())]],
            baseline(&[(Some("1"), Some("duplicate"))]),
        )
        .await;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM delete_rows")
            .fetch_one(&pool)
            .await
            .unwrap();
        pool.close().await;
        std::fs::remove_file(path).unwrap();
        assert!(result.is_err());
        assert_eq!(count, 3);
    }

    #[tokio::test]
    #[ignore = "requires disposable local MySQL DBTERM_TEST_MYSQL_PORT"]
    async fn mysql_later_fk_failure_restores_earlier_delete_and_null_matches() {
        let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let config: ConnConfig = serde_json::from_value(serde_json::json!({
            "id":"delete-local-test","name":"delete-local-test","type":"mysql","host":"127.0.0.1",
            "port":port,"username":"root","useSsl":false,"createdAt":0,"updatedAt":0
        }))
        .unwrap();
        let db = format!("dbterm_delete_{}", uuid::Uuid::new_v4().simple());
        let (mut conn, _) = mysql_connect(&config, None).await.unwrap();
        sqlx::query(&format!("CREATE DATABASE `{db}`"))
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!(
            "CREATE TABLE `{db}`.parent(id INT PRIMARY KEY, tag VARCHAR(8)) ENGINE=InnoDB"
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        sqlx::query(&format!("CREATE TABLE `{db}`.child(id INT PRIMARY KEY,parent_id INT,FOREIGN KEY(parent_id) REFERENCES `{db}`.parent(id)) ENGINE=InnoDB")).execute(&mut conn).await.unwrap();
        sqlx::query(&format!(
            "INSERT INTO `{db}`.parent VALUES(1,'same'),(2,'same'),(3,NULL)"
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        sqlx::query(&format!("INSERT INTO `{db}`.child VALUES(1,2)"))
            .execute(&mut conn)
            .await
            .unwrap();
        let blocked = delete_rows_for_test(
            config.clone(),
            &db,
            "parent",
            &["id".into()],
            &[vec![Some("1".into())], vec![Some("2".into())]],
            mysql_id_tag_baseline(&[(Some("1"), Some("same")), (Some("2"), Some("same"))]),
        )
        .await;
        let after_block: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{db}`.parent"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        let conversion = delete_rows_for_test(
            config.clone(),
            &db,
            "parent",
            &["id".into()],
            &[vec![Some("1garbage".into())]],
            mysql_id_tag_baseline(&[(Some("1"), Some("same"))]),
        )
        .await;
        let after_conversion: i64 =
            sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{db}`.parent"))
                .fetch_one(&mut conn)
                .await
                .unwrap();
        let null = delete_rows_for_test(
            config.clone(),
            &db,
            "parent",
            &["tag".into()],
            &[vec![None]],
            mysql_id_tag_baseline(&[(Some("3"), None)]),
        )
        .await;
        let ambiguous = delete_rows_for_test(
            config,
            &db,
            "parent",
            &["tag".into()],
            &[vec![Some("same".into())]],
            mysql_id_tag_baseline(&[(Some("1"), Some("same"))]),
        )
        .await;
        let final_count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{db}`.parent"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!("DROP DATABASE `{db}`"))
            .execute(&mut conn)
            .await
            .unwrap();
        assert!(blocked.is_err());
        assert_eq!(after_block, 3);
        assert!(conversion.is_err());
        assert_eq!(after_conversion, 3);
        assert_eq!(null.unwrap(), 1);
        assert!(ambiguous.is_err());
        assert_eq!(final_count, 2);
    }
}

// ── DuckDB insert/delete helpers ──────────────────────────────────────────────

/// Execute on one dedicated, locked session. Never retry an ambiguous COMMIT.
#[cfg(test)]
mod native_insert_atomicity_tests {
    use super::*;
    #[test]
    fn native_delete_runner_restores_earlier_deletes_after_later_failure() {
        use sqlx::Connection;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut db = runtime
            .block_on(sqlx::SqliteConnection::connect("sqlite::memory:"))
            .unwrap();
        for sql in [
            "CREATE TABLE target(id INT)",
            "INSERT INTO target VALUES(1),(2)",
            "CREATE TRIGGER reject_second BEFORE DELETE ON target WHEN old.id=2 BEGIN SELECT RAISE(ABORT,'blocked'); END",
        ] { runtime.block_on(sqlx::query(sql).execute(&mut db)).unwrap(); }
        let error = run_atomic_native_batch(
            "BEGIN",
            [
                "DELETE FROM target WHERE id=1".into(),
                "DELETE FROM target WHERE id=2".into(),
            ]
            .into_iter(),
            |sql| {
                runtime
                    .block_on(sqlx::query(sql).execute(&mut db))
                    .map(|r| r.rows_affected())
                    .map_err(|e| e.to_string())
            },
        )
        .unwrap_err();
        assert!(error.contains("已回滚"));
        let count: i64 = runtime
            .block_on(sqlx::query_scalar("SELECT COUNT(*) FROM target").fetch_one(&mut db))
            .unwrap();
        assert_eq!(count, 2);
    }
    #[tokio::test]
    async fn native_delete_routes_by_conn_type_without_cross_engine_fallback() {
        let duckdb: ConnConfig = serde_json::from_value(serde_json::json!({
            "id":"never-connect","name":"test","type":"duckdb",
            "useSsl":false,"createdAt":0,"updatedAt":0
        }))
        .unwrap();
        let keys = vec!["id".into()];
        let values = vec![vec![Some("1".into())]];
        let baseline = DeleteBaseline {
            columns: vec!["id".into(), "value".into()],
            rows: vec![vec![Some("1".into()), Some("row".into())]],
        };
        let error = delete_rows_for_test(duckdb, "", "table", &keys, &values, baseline.clone())
            .await
            .unwrap_err();
        assert_eq!(error, "DuckDB 驱动未注册");

        let clickhouse: ConnConfig = serde_json::from_value(serde_json::json!({
            "id":"unsupported","name":"test","type":"clickHouse",
            "useSsl":false,"createdAt":0,"updatedAt":0
        }))
        .unwrap();
        assert_eq!(
            delete_rows_for_test(clickhouse, "", "table", &keys, &values, baseline)
                .await
                .unwrap_err(),
            "此连接类型不支持行删除操作"
        );
    }
    #[tokio::test]
    async fn malformed_native_batches_fail_before_driver_or_credentials() {
        let config: ConnConfig = serde_json::from_value(serde_json::json!({
            "id":"never-connect","name":"test","type":"duckdb",
            "useSsl":false,"createdAt":0,"updatedAt":0
        }))
        .unwrap();
        let duck: DuckPool =
            std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
        let ss: SsPool =
            std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
        let registry: DriverRegistry =
            std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
        let columns = vec!["id".into()];
        let rows = vec![vec![Some("first".into())], vec![]];
        assert!(duck_insert_rows_impl(
            "never-connect",
            &config,
            "",
            "table",
            &columns,
            &rows,
            &duck,
            &registry
        )
        .await
        .unwrap_err()
        .contains("第 2 行"));
        assert!(ss_insert_rows_impl(
            "never-connect",
            &config,
            "dbo",
            "table",
            &columns,
            &rows,
            &ss
        )
        .await
        .unwrap_err()
        .contains("第 2 行"));
        assert!(super::super::oracle::insert_rows_impl(
            config,
            None,
            "SCHEMA".into(),
            "TABLE".into(),
            columns,
            rows,
            &registry
        )
        .await
        .unwrap_err()
        .contains("第 2 行"));
    }
    #[test]
    fn native_transaction_runner_rolls_back_actual_constraint_failure() {
        use sqlx::Connection;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut db = runtime
            .block_on(sqlx::SqliteConnection::connect("sqlite::memory:"))
            .unwrap();
        runtime
            .block_on(
                sqlx::query("CREATE TABLE batch_rows(id INTEGER PRIMARY KEY)").execute(&mut db),
            )
            .unwrap();
        let error = run_atomic_native_batch(
            "BEGIN",
            [
                "INSERT INTO batch_rows VALUES(1)".into(),
                "INSERT INTO batch_rows VALUES(1)".into(),
            ]
            .into_iter(),
            |sql| {
                runtime
                    .block_on(sqlx::query(sql).execute(&mut db))
                    .map(|r| r.rows_affected())
                    .map_err(|e| e.to_string())
            },
        )
        .unwrap_err();
        assert!(error.contains("已回滚"));
        let count: i64 = runtime
            .block_on(sqlx::query_scalar("SELECT COUNT(*) FROM batch_rows").fetch_one(&mut db))
            .unwrap();
        assert_eq!(count, 0);
        assert_eq!(
            run_atomic_native_batch(
                "BEGIN",
                [
                    "INSERT INTO batch_rows VALUES(1)".into(),
                    "INSERT INTO batch_rows VALUES(2)".into(),
                ]
                .into_iter(),
                |sql| runtime
                    .block_on(sqlx::query(sql).execute(&mut db))
                    .map(|r| r.rows_affected())
                    .map_err(|e| e.to_string())
            )
            .unwrap(),
            2
        );
    }
    #[tokio::test]
    async fn sqlserver_batch_rolls_back_later_failure_and_does_not_retry_commit() {
        struct Fake {
            calls: Vec<String>,
            fail_commit: bool,
            fail_rollback: bool,
        }
        fn execute<'a>(
            state: &'a mut Fake,
            sql: &'a str,
        ) -> futures::future::BoxFuture<'a, Result<u64, String>> {
            Box::pin(async move {
                state.calls.push(sql.into());
                if state.fail_rollback && sql == "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION" {
                    return Err("rollback lost".into());
                }
                if sql == "bad" || (state.fail_commit && sql == "COMMIT TRANSACTION") {
                    Err("injected".into())
                } else {
                    Ok(1)
                }
            })
        }
        let mut failure = Fake {
            calls: vec![],
            fail_commit: false,
            fail_rollback: false,
        };
        assert!(run_atomic_ss_batch(
            &mut failure,
            ["first".into(), "bad".into()].into_iter(),
            execute
        )
        .await
        .is_err());
        assert_eq!(
            failure.calls,
            [
                "SET XACT_ABORT ON; BEGIN TRANSACTION",
                "first",
                "bad",
                "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION"
            ]
        );
        let mut rollback = Fake {
            calls: vec![],
            fail_commit: false,
            fail_rollback: true,
        };
        let error = run_atomic_ss_batch(&mut rollback, ["bad".into()].into_iter(), execute)
            .await
            .unwrap_err();
        assert!(
            error.contains("injected") && error.contains("rollback lost") && error.contains("未知")
        );
        let mut commit = Fake {
            calls: vec![],
            fail_commit: true,
            fail_rollback: false,
        };
        let error = run_atomic_ss_batch(&mut commit, ["first".into()].into_iter(), execute)
            .await
            .unwrap_err();
        assert!(error.contains("未知"));
        assert_eq!(
            commit.calls,
            [
                "SET XACT_ABORT ON; BEGIN TRANSACTION",
                "first",
                "COMMIT TRANSACTION"
            ]
        );
    }
    #[test]
    fn later_native_insert_failure_rolls_back_and_reports_rollback_failure() {
        let mut calls = Vec::new();
        let error =
            run_atomic_native_batch("BEGIN", ["first".into(), "bad".into()].into_iter(), |sql| {
                calls.push(sql.to_string());
                match sql {
                    "bad" => Err("duplicate".into()),
                    "ROLLBACK" => Err("lost connection".into()),
                    _ => Ok(1),
                }
            })
            .unwrap_err();
        assert_eq!(calls, ["BEGIN", "first", "bad", "ROLLBACK"]);
        assert!(error.contains("duplicate") && error.contains("lost connection"));
    }
    #[test]
    fn uncertain_native_commit_is_not_retried() {
        let mut calls = Vec::new();
        let error = run_atomic_native_batch("BEGIN", ["first".into()].into_iter(), |sql| {
            calls.push(sql.to_string());
            if sql == "COMMIT" {
                Err("connection lost".into())
            } else {
                Ok(1)
            }
        })
        .unwrap_err();
        assert_eq!(calls, ["BEGIN", "first", "COMMIT"]);
        assert!(error.contains("未知"));
    }
    #[test]
    fn native_batch_rejects_any_malformed_row_before_writing() {
        assert!(
            validate_native_insert_rows(&["id".into()], &[vec![Some("ok".into())], vec![]])
                .is_err()
        );
        assert!(validate_native_insert_rows(&[], &[vec![]]).is_err());
        assert!(validate_native_insert_rows(&["id".into()], &[vec![None]]).is_ok());
    }
}

/// Import parsed records through DBterm's explicit field mapping. Stop mode is
/// file-atomic; skip mode commits valid rows independently and reports rejects.
async fn duck_import_rows_impl(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
    header_rows: usize,
    on_error: &str,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<ImportResult, String> {
    db_import::duck_import_rows(
        id,
        config,
        schema,
        table,
        columns,
        rows,
        header_rows,
        on_error,
        duck_pool,
        registry,
    )
    .await
}

#[cfg(test)]
mod duck_import_native_tests {
    use super::*;

    fn fixture() -> (ConnConfig, DuckPool, DriverRegistry) {
        let config: ConnConfig = serde_json::from_value(serde_json::json!({
            "id":"duck-import-test", "name":"duck-import-test", "type":"duckdb",
            "filePath":std::env::temp_dir().join(format!("dbterm-duck-import-{}.duckdb", uuid::Uuid::new_v4().simple())).to_string_lossy(),
            "useSsl":false, "createdAt":0, "updatedAt":0
        })).unwrap();
        let pool = std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
        let library = std::env::var("DBTERM_TEST_DUCKDB_LIBRARY")
            .expect("verified local DuckDB library required");
        let meta = super::super::driver::builtin_registry()
            .into_iter()
            .find(|m| m.driver_type == "duckdb")
            .unwrap();
        let state = super::super::driver::DriverState {
            meta,
            status: super::super::driver::DriverStatus::Ready,
            custom_path: Some(library),
            installed_version: Some("1.5.3".into()),
            load_error: None,
        };
        let registry =
            std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::from([
                ("duckdb".into(), state),
            ])));
        (config, pool, registry)
    }

    #[tokio::test]
    #[ignore = "requires verified local DBTERM_TEST_DUCKDB_LIBRARY"]
    async fn parsed_format_import_respects_schema_mapping_and_atomic_modes() {
        let (config, pool, registry) = fixture();
        let db_path = config.file_path.clone().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        super::super::duckdb::dispatch_duck_query(
            &id,
            &config,
            "CREATE SCHEMA target",
            &pool,
            &registry,
        )
        .await
        .unwrap();
        super::super::duckdb::dispatch_duck_query(
            &id,
            &config,
            "CREATE TABLE target.rows(id INTEGER PRIMARY KEY, value VARCHAR)",
            &pool,
            &registry,
        )
        .await
        .unwrap();
        let columns = vec!["value".into(), "id".into()];
        let good_then_bad = vec![
            vec![Some("中文,\nvalue".into()), Some("1".into())],
            vec![Some("duplicate".into()), Some("1".into())],
            vec![Some("last".into()), Some("2".into())],
        ];
        let stop = duck_import_rows_impl(
            &id,
            &config,
            "target",
            "rows",
            &columns,
            &good_then_bad,
            1,
            "stop",
            &pool,
            &registry,
        )
        .await;
        assert!(
            stop.is_err(),
            "stop must reject a duplicate and roll back the preceding row"
        );
        let count = super::super::duckdb::dispatch_duck_query(
            &id,
            &config,
            "SELECT count(*) FROM target.rows",
            &pool,
            &registry,
        )
        .await
        .unwrap();
        assert_eq!(count.rows[0][0].as_deref(), Some("0"));
        let skip = duck_import_rows_impl(
            &id,
            &config,
            "target",
            "rows",
            &columns,
            &good_then_bad,
            1,
            "skip",
            &pool,
            &registry,
        )
        .await
        .unwrap();
        assert_eq!((skip.inserted, skip.skipped), (2, 1));
        assert!(skip.errors[0].contains("第 3 行"));
        let rows = super::super::duckdb::dispatch_duck_query(
            &id,
            &config,
            "SELECT id,value FROM target.rows ORDER BY id",
            &pool,
            &registry,
        )
        .await
        .unwrap();
        assert_eq!(
            rows.rows,
            vec![
                vec![Some("1".into()), Some("中文,\nvalue".into())],
                vec![Some("2".into()), Some("last".into())]
            ]
        );
        let inserted = duck_insert_rows_impl(
            &id,
            &config,
            "target",
            "rows",
            &["value".into(), "id".into()],
            &[vec![Some("regular insert".into()), Some("3".into())]],
            &pool,
            &registry,
        )
        .await
        .unwrap();
        assert_eq!(inserted, 1);
        let rows = super::super::duckdb::dispatch_duck_query(
            &id,
            &config,
            "SELECT value FROM target.rows WHERE id=3",
            &pool,
            &registry,
        )
        .await
        .unwrap();
        assert_eq!(rows.rows[0][0].as_deref(), Some("regular insert"));
        assert!(duck_import_rows_impl(
            &id,
            &config,
            "missing",
            "rows",
            &columns,
            &good_then_bad[..1],
            1,
            "skip",
            &pool,
            &registry
        )
        .await
        .err()
        .expect("unknown schema must fail before insert")
        .contains("目标校验"));
        pool.lock().await.clear();
        std::fs::remove_file(db_path).unwrap();
    }
}

// Native delete behavior is verified through the table-operation route tests.

// ── 3. db_truncate_table ──────────────────────────────────────────────────────

#[tauri::command]
pub async fn db_truncate_table(
    id: String,
    schema: String,
    table: String,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<(), String> {
    table_ops::truncate_table_impl(id, schema, table, storage, ss_pool, duck_pool, registry).await
}

#[tauri::command]
pub async fn db_drop_table(
    id: String,
    schema: String,
    table: String,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<(), String> {
    table_ops::drop_table_impl(id, schema, table, storage, ss_pool, duck_pool, registry).await
}

#[tauri::command]
pub async fn db_rename_table(
    id: String,
    schema: String,
    old_name: String,
    new_name: String,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<(), String> {
    table_ops::rename_table_impl(
        id, schema, old_name, new_name, storage, ss_pool, duck_pool, registry,
    )
    .await
}

#[tauri::command]
pub async fn db_copy_table(
    id: String,
    schema: String,
    src_table: String,
    dst_table: String,
    copy_data: bool,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    table_ops::copy_table_impl(id, schema, src_table, dst_table, copy_data, storage).await
}

// ── 4. db_drop_table ──────────────────────────────────────────────────────────

// ── 5. db_rename_table ────────────────────────────────────────────────────────

// ── 6. db_copy_table ──────────────────────────────────────────────────────────

// ── 7. db_export_table ────────────────────────────────────────────────────────

#[tauri::command]
pub async fn db_export_table(
    id: String,
    schema: String,
    table: String,
    format: String,
    where_clause: Option<String>,
    path: String,
    structure: Option<String>,
    task_id: Option<String>,
    cancel_map: State<'_, super::db_export::ExportCancelMap>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, super::duckdb::DuckPool>,
    ss_pool: State<'_, super::sqlserver::SsPool>,
    registry: State<'_, super::driver::DriverRegistry>,
    app_handle: tauri::AppHandle,
) -> Result<u64, String> {
    db_table_export::db_export_table_impl(
        id,
        schema,
        table,
        format,
        where_clause,
        path,
        structure,
        task_id,
        cancel_map,
        storage,
        duck_pool,
        ss_pool,
        registry,
        app_handle,
    )
    .await
}

// ── 7b. db_export_schema：整库导出（Navicat 风格，仅 MySQL 系）──────────────────
/// 导出整个 schema 的所有基表为单个 .sql 文件
/// - `structure`: "only"=仅结构 / 其他(含 "with"/None)=结构+数据
/// 返回导出的表数量
#[tauri::command]
pub async fn db_export_schema(
    id: String,
    schema: String,
    structure: Option<String>,
    path: String,
    storage: State<'_, StorageState>,
) -> Result<u64, String> {
    if !schema.is_empty() {
        validate_ident(&schema)?;
    }
    validate_path(&path)?;

    let (config, password) = load_conn(&id, &storage).await?;
    match db_schema_export::select_strategy(&config.conn_type) {
        Some(db_schema_export::Strategy::Mysql) => {
            db_schema_export::mysql::export_schema(config, password, schema, structure, path).await
        }
        None => Err("整库导出目前仅支持 MySQL 系数据库".into()),
    }
}

// File imports must share the guarded, typed, single-transaction insert path.
async fn import_rows_stop(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
) -> Result<ImportResult, String> {
    db_import::import_rows_stop(config, password, schema, table, columns, rows).await
}

// Independently testable file-import writer; no stored connections or IPC.
async fn sqlite_import_rows(
    config: &ConnConfig,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
    has_header: bool,
    on_error: &str,
) -> Result<ImportResult, String> {
    db_import::sqlite_import_rows(config, schema, table, columns, rows, has_header, on_error).await
}

#[cfg(test)]
async fn remove_sqlite_test_file(path: &std::path::Path) {
    // SQLx drops its SQLite worker asynchronously. Windows retains the file
    // handle until that worker exits, even after another fixture pool closes.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        match std::fs::remove_file(path) {
            Ok(()) => return,
            Err(error)
                if cfg!(windows)
                    && matches!(error.raw_os_error(), Some(32 | 33))
                    && std::time::Instant::now() < deadline =>
            {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            Err(error) => panic!("删除 SQLite 测试文件 {} 失败: {error}", path.display()),
        }
    }
}

#[cfg(test)]
mod import_transaction_tests {
    use super::*;

    #[cfg(windows)]
    #[tokio::test]
    async fn sqlite_test_cleanup_waits_for_windows_file_handle_release() {
        use std::os::windows::fs::OpenOptionsExt;
        let path =
            std::env::temp_dir().join(format!("dbterm-cleanup-{}.sqlite", uuid::Uuid::new_v4()));
        let held = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert_eq!(
            std::fs::remove_file(&path).unwrap_err().raw_os_error(),
            Some(32)
        );
        let release = tokio::task::spawn_blocking(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            drop(held);
        });
        remove_sqlite_test_file(&path).await;
        release.await.unwrap();
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn stop_import_commits_exact_null_empty_and_multiline_values() {
        let (config, pool, path) = super::batch_insert_atomicity_tests::sqlite_fixture().await;
        let rows = vec![
            vec![Some("1".into()), None],
            vec![Some("2".into()), Some("".into())],
            vec![Some("3".into()), Some("首行\n次行".into())],
        ];
        let result = import_rows_stop(
            &config,
            None,
            "main",
            "batch_rows",
            &["id".into(), "value".into()],
            &rows,
        )
        .await
        .unwrap();
        let actual: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT id,value FROM batch_rows ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        pool.close().await;
        std::fs::remove_file(path).unwrap();
        assert_eq!(result.inserted, 3);
        assert!(result.errors.is_empty());
        assert_eq!(
            actual,
            vec![
                ("1".into(), None),
                ("2".into(), Some("".into())),
                ("3".into(), Some("首行\n次行".into()))
            ]
        );
    }
    #[tokio::test]
    async fn sqlite_explicit_skip_still_keeps_valid_rows_and_reports_rejected_row() {
        let (config, pool, path) = super::batch_insert_atomicity_tests::sqlite_fixture().await;
        let rows = vec![
            vec![Some("1".into()), None],
            vec![Some("1".into()), None],
            vec![Some("2".into()), None],
        ];
        let result = sqlite_import_rows(
            &config,
            "main",
            "batch_rows",
            &["id".into(), "value".into()],
            &rows,
            true,
            "skip",
        )
        .await
        .unwrap();
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM batch_rows")
            .fetch_one(&pool)
            .await
            .unwrap();
        pool.close().await;
        std::fs::remove_file(path).unwrap();
        assert_eq!((result.inserted, result.skipped, count), (2, 1, 2));
        assert_eq!(result.errors.len(), 1);
    }
    #[tokio::test]
    async fn sqlite_skip_fatal_trigger_aborts_import_and_preserves_original_rows() {
        let (config, pool, path) = super::batch_insert_atomicity_tests::sqlite_fixture().await;
        sqlx::query("INSERT INTO batch_rows VALUES('existing','keep')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("CREATE TRIGGER abort_import BEFORE INSERT ON batch_rows WHEN NEW.id='abort' BEGIN SELECT RAISE(ROLLBACK,'transaction aborted'); END").execute(&pool).await.unwrap();
        let rows = vec![
            vec![Some("new".into()), None],
            vec![Some("abort".into()), None],
            vec![Some("last".into()), None],
        ];
        let result = sqlite_import_rows(
            &config,
            "main",
            "batch_rows",
            &["id".into(), "value".into()],
            &rows,
            true,
            "skip",
        )
        .await;
        let actual: Vec<(String, String)> =
            sqlx::query_as("SELECT id,value FROM batch_rows ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        pool.close().await;
        remove_sqlite_test_file(&path).await;
        assert_eq!(
            actual,
            vec![("existing".into(), "keep".into())],
            "fatal import failure must not retain earlier or later imported rows"
        );
        assert!(
            result.is_err(),
            "transaction abort cannot be skipped as a bad row"
        );
    }
    #[tokio::test]
    async fn json_import_preserves_exact_values_through_sqlite_transaction() {
        let (config, pool, path) = super::batch_insert_atomicity_tests::sqlite_fixture().await;
        let columns = ["id".to_string(), "value".to_string()];
        let rows=super::super::import_json::records(r#"[{"id":123456789012345678901234567890,"value":"NULL"},{"id":"2","value":null},{"id":"3","value":{"n":1.234567890123456789,"text":"中文"}}]"#,&columns,"NULL").unwrap();
        let result = import_rows_stop(&config, None, "main", "batch_rows", &columns, &rows)
            .await
            .unwrap();
        let actual: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT id,value FROM batch_rows ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        pool.close().await;
        std::fs::remove_file(path).unwrap();
        assert_eq!(result.inserted, 3);
        assert_eq!(
            actual,
            vec![
                ("123456789012345678901234567890".into(), Some("NULL".into())),
                ("2".into(), None),
                (
                    "3".into(),
                    Some(r#"{"n":1.234567890123456789,"text":"中文"}"#.into())
                )
            ]
        );
    }
    #[tokio::test]
    async fn xml_import_keeps_text_empty_and_null_values_in_sqlite() {
        let (config, pool, path) = super::batch_insert_atomicity_tests::sqlite_fixture().await;
        let columns = ["id".to_string(), "value".to_string()];
        let rows=super::super::import_xml::records(r#"<batch_rows><row><id>1</id><value>&#20013;<![CDATA[<x>&]]>&amp;lt;</value></row><row><id>2</id><value></value></row><row><id>3</id><value/></row><row><id>4</id><value>NULL</value></row></batch_rows>"#,&columns,"NULL").unwrap();
        let result = import_rows_stop(&config, None, "main", "batch_rows", &columns, &rows)
            .await
            .unwrap();
        let actual: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT id,value FROM batch_rows ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        pool.close().await;
        std::fs::remove_file(path).unwrap();
        assert_eq!(result.inserted, 4);
        assert_eq!(
            actual,
            vec![
                ("1".into(), Some("中<x>&&lt;".into())),
                ("2".into(), Some("".into())),
                ("3".into(), None),
                ("4".into(), Some("NULL".into()))
            ]
        );
    }
    #[tokio::test]
    async fn excel_mapped_records_preserve_values_through_sqlite_transaction() {
        let (config, pool, path) = super::batch_insert_atomicity_tests::sqlite_fixture().await;
        let mut range = calamine::Range::new((0, 0), (2, 1));
        range.set_value((0, 0), calamine::Data::String("value".into()));
        range.set_value((0, 1), calamine::Data::String("id".into()));
        range.set_value((1, 0), calamine::Data::String("001中文\ntext".into()));
        range.set_value((1, 1), calamine::Data::Int(1));
        range.set_value((2, 0), calamine::Data::Empty);
        range.set_value((2, 1), calamine::Data::Int(2));
        let columns = ["id", "value"].map(String::from);
        let rows = super::super::import_excel::records(&range, &columns, true, "NULL").unwrap();
        let outcome = import_rows_stop(&config, None, "main", "batch_rows", &columns, &rows)
            .await
            .unwrap();
        let actual: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT id,value FROM batch_rows ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        pool.close().await;
        std::fs::remove_file(path).unwrap();
        assert_eq!(outcome.inserted, 2);
        assert_eq!(
            actual,
            vec![
                ("1".into(), Some("001中文\ntext".into())),
                ("2".into(), None)
            ]
        );
    }
    #[tokio::test]
    async fn sqlite_stop_import_late_error_preserves_only_original_rows() {
        let (config, pool, path) = super::batch_insert_atomicity_tests::sqlite_fixture().await;
        sqlx::query("INSERT INTO batch_rows VALUES('existing','keep')")
            .execute(&pool)
            .await
            .unwrap();
        let rows = vec![
            vec![Some("new".into()), Some("first".into())],
            vec![Some("existing".into()), Some("duplicate".into())],
        ];
        let result = sqlite_import_rows(
            &config,
            "main",
            "batch_rows",
            &["id".into(), "value".into()],
            &rows,
            true,
            "stop",
        )
        .await;
        let actual: Vec<(String, String)> =
            sqlx::query_as("SELECT id,value FROM batch_rows ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        pool.close().await;
        std::fs::remove_file(path).unwrap();
        assert_eq!(
            actual,
            vec![("existing".into(), "keep".into())],
            "failed stop-mode import must roll back earlier inserted records"
        );
        assert!(
            result.is_err(),
            "stop failure must not be reported as successful partial import"
        );
    }
}

#[cfg(test)]
#[path = "import_skip_tests.rs"]
mod import_skip_tests;

async fn mysql_import_rows(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
    has_header: bool,
    on_error: &str,
) -> Result<ImportResult, String> {
    db_import::mysql_import_rows(
        config, password, schema, table, columns, rows, has_header, on_error,
    )
    .await
}

async fn pg_import_rows(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
    has_header: bool,
    on_error: &str,
) -> Result<ImportResult, String> {
    db_import::pg_import_rows(
        config, password, schema, table, columns, rows, has_header, on_error,
    )
    .await
}

// ── 8. db_import_csv ──────────────────────────────────────────────────────────

const MAX_IMPORT_FILE_BYTES: u64 = 128 * 1024 * 1024;

fn read_import_file(path: &str) -> Result<Vec<u8>, String> {
    read_import_file_limited(path, MAX_IMPORT_FILE_BYTES)
}

fn read_import_file_limited(path: &str, limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| format!("读取导入文件失败: {e}"))?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("读取导入文件失败: {e}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "导入文件超过{}MiB上限，已拒绝读取，数据库尚未写入",
            limit / 1024 / 1024
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod import_file_limit_tests {
    use super::*;

    #[test]
    fn bounded_reader_accepts_limit_and_rejects_the_first_byte_over_it() {
        let path =
            std::env::temp_dir().join(format!("dbterm-import-limit-{}", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"12345").unwrap();
        assert_eq!(
            read_import_file_limited(path.to_str().unwrap(), 5).unwrap(),
            b"12345"
        );
        assert!(read_import_file_limited(path.to_str().unwrap(), 4)
            .unwrap_err()
            .contains("上限"));
        std::fs::remove_file(path).unwrap();
    }
}

#[tauri::command]
pub async fn db_import_csv(
    id: String,
    schema: String,
    table: String,
    path: String,
    columns: Vec<String>,
    has_header: bool,
    null_value: String,
    on_error: String,
    // 导入格式："csv"（默认）| "tsv" | "txt" | "json" | "xml" | "excel"
    format: Option<String>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, super::driver::DriverRegistry>,
) -> Result<ImportResult, String> {
    db_import::db_import_csv(
        id, schema, table, path, columns, has_header, null_value, on_error, format, storage,
        duck_pool, registry,
    )
    .await
}

// ── 9. db_exec_sql_file ───────────────────────────────────────────────────────

#[tauri::command]
pub async fn db_exec_sql_file(
    id: String,
    path: String,
    task_id: Option<String>,
    // 可选：先 USE 指定库（MySQL 系），让无库前缀的脚本落到目标库
    schema: Option<String>,
    app_handle: tauri::AppHandle,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, super::driver::DriverRegistry>,
) -> Result<SqlExecResult, String> {
    let _ = &duck_pool; // Import uses a dedicated session; keep the command signature stable.
    validate_path(&path)?;
    if let Some(ref s) = schema {
        if !s.is_empty() {
            validate_ident(s)?;
        }
    }

    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    db_sql_file::execute_file(
        &id,
        &config,
        password.as_deref(),
        schema.as_deref(),
        &path,
        task_id,
        &app_handle,
        &registry,
    )
    .await
}

// ── 10. db_diff_structure ─────────────────────────────────────────────────────
// 支持跨连接对比：src_id 与 dst_id 可以是不同实例（同类型数据库族）
// 以 src 为基准：src 有 dst 无 → ADD；dst 有 src 无 → DROP（高危）；两者都有但不同 → MODIFY

/// 同族结构对比的连接「族」编号（0 = 不支持）。
fn struct_family(ct: &ConnType) -> u8 {
    match ct {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => 1,
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => 2,
        ConnType::Oracle => 3,
        ConnType::SqlServer => 4,
        ConnType::ClickHouse => 5,
        _ => 0,
    }
}


#[cfg(test)]
mod schema_compare_safety_tests {
    use super::*;
    #[test]
    fn incomplete_engine_metadata_never_claims_complete_schema_equality() {
        assert!(require_complete_schema_compare(1).is_ok());
        for family in [0, 2, 3, 4, 5] {
            assert!(require_complete_schema_compare(family).is_err());
        }
    }
    #[test]
    fn schema_sql_modes_reject_literal_interpretation_mismatch() {
        assert!(validate_schema_sql_modes("STRICT_TRANS_TABLES", "STRICT_ALL_TABLES").is_ok());
        assert!(validate_schema_sql_modes("NO_BACKSLASH_ESCAPES", "").is_err());
        assert!(validate_schema_sql_modes("", "ANSI_QUOTES").is_err());
    }
    #[tokio::test]
    #[ignore = "requires disposable local MySQL DBTERM_TEST_MYSQL_PORT"]
    async fn mysql_backspace_default_requires_same_escape_mode_for_raw_alter() {
        use sqlx::Row;
        let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let config: ConnConfig = serde_json::from_value(serde_json::json!({
            "id":"mode-local-test","name":"mode-local-test","type":"mysql","host":"127.0.0.1",
            "port":port,"username":"root","useSsl":false,"createdAt":0,"updatedAt":0
        }))
        .unwrap();
        let db = format!("dbterm_mode_{}", uuid::Uuid::new_v4().simple());
        let (mut conn, _) = mysql_connect(&config, None).await.unwrap();
        sqlx::query("SET SESSION sql_mode='STRICT_TRANS_TABLES'")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!("CREATE DATABASE `{db}`"))
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!(
            "CREATE TABLE `{db}`.source(s VARCHAR(20) DEFAULT 'a\\b')"
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        sqlx::query(&format!(
            "CREATE TABLE `{db}`.target(s VARCHAR(20) DEFAULT 'other')"
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        let raw = mysql_read_ddl(&mut conn, &mysql_qualified(&db, "source"))
            .await
            .unwrap();
        let source_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        sqlx::query("SET SESSION sql_mode='STRICT_TRANS_TABLES,NO_BACKSLASH_ESCAPES'")
            .execute(&mut conn)
            .await
            .unwrap();
        let target_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert!(validate_schema_sql_modes(&source_mode, &target_mode).is_err());
        sqlx::query("SET SESSION sql_mode='STRICT_TRANS_TABLES'")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!(
            "ALTER TABLE `{db}`.target MODIFY COLUMN {}",
            mysql_column_definition(&raw, "s").unwrap()
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        let rows = sqlx::query("SELECT HEX(COLUMN_DEFAULT) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? ORDER BY TABLE_NAME").bind(&db).fetch_all(&mut conn).await.unwrap();
        let values: Vec<String> = rows.iter().map(|r| r.try_get(0).unwrap()).collect();
        sqlx::query(&format!("DROP DATABASE `{db}`"))
            .execute(&mut conn)
            .await
            .unwrap();
        assert_eq!(values, ["6108", "6108"]);
    }
    #[test]
    fn database_signature_keeps_charset_collation_encryption_and_normalizes_only_name() {
        let a = "CREATE DATABASE `a` /*!40100 DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci */ /*!80016 DEFAULT ENCRYPTION='N' */";
        let b = a.replacen("`a`", "`b`", 1);
        assert_eq!(
            mysql_database_signature(a, "a").unwrap(),
            mysql_database_signature(&b, "b").unwrap()
        );
        for changed in [
            b.replace("utf8mb4_0900_ai_ci", "utf8mb4_bin"),
            b.replace("ENCRYPTION='N'", "ENCRYPTION='Y'"),
        ] {
            assert_ne!(
                mysql_database_signature(a, "a").unwrap(),
                mysql_database_signature(&changed, "b").unwrap()
            );
        }
    }
    #[test]
    fn raw_definition_column_list_must_match_metadata_order_and_names() {
        let raw = "CREATE TABLE `t` (\n  `id` int NOT NULL,\n  `value` varchar(10) INVISIBLE,\n  PRIMARY KEY (`id`)\n) ENGINE=InnoDB";
        assert!(validate_mysql_definition_columns(raw, &["id".into(), "value".into()]).is_ok());
        assert!(validate_mysql_definition_columns(raw, &["id".into()]).is_err());
        assert!(validate_mysql_definition_columns(raw, &["value".into(), "id".into()]).is_err());
    }
    #[tokio::test]
    #[ignore = "requires disposable local MySQL DBTERM_TEST_MYSQL_PORT"]
    async fn mysql_full_definition_capture_includes_hidden_generated_and_rejects_triggers() {
        let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let config: ConnConfig = serde_json::from_value(serde_json::json!({
            "id":"schema-local-test","name":"schema-local-test","type":"mysql","host":"127.0.0.1",
            "port":port,"username":"root","useSsl":false,"createdAt":0,"updatedAt":0
        }))
        .unwrap();
        let db = format!("dbterm_schema_{}", uuid::Uuid::new_v4().simple());
        let (mut conn, _) = mysql_connect(&config, None).await.unwrap();
        sqlx::query(&format!("CREATE DATABASE `{db}`"))
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!("CREATE TABLE `{db}`.sample(id INT PRIMARY KEY,hidden VARCHAR(8) CHARACTER SET latin1 COLLATE latin1_bin INVISIBLE COMMENT 'keep',calc INT GENERATED ALWAYS AS (id+1) STORED) ENGINE=InnoDB COMMENT='table-comment'")).execute(&mut conn).await.unwrap();
        let (cols, raw, reader, guard) =
            mysql_schema_compare_definition(&config, None, &db, "sample")
                .await
                .unwrap();
        assert_eq!(
            cols.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["id", "hidden", "calc"]
        );
        assert!(raw.contains("INVISIBLE"));
        assert!(raw.contains("GENERATED ALWAYS"));
        assert!(raw.contains("latin1_bin"));
        assert!(raw.contains("table-comment"));
        drop(reader);
        drop(guard);
        sqlx::Executor::execute(&mut conn, format!("CREATE TRIGGER `{db}`.sample_trigger BEFORE INSERT ON `{db}`.sample FOR EACH ROW SET @schema_compare_trigger=1").as_str()).await.unwrap();
        let rejected = mysql_schema_compare_definition(&config, None, &db, "sample")
            .await
            .is_err();
        sqlx::query(&format!("DROP DATABASE `{db}`"))
            .execute(&mut conn)
            .await
            .unwrap();
        assert!(
            rejected,
            "unsupported trigger behavior cannot be reported equal"
        );
    }
}

fn require_complete_schema_compare(family: u8) -> Result<(), String> {
    if family != 1 {
        return Err("此引擎尚未实现完整结构比对（索引、约束、生成列、注释及表选项），已拒绝显示为完全一致或生成不完整同步 SQL".into());
    }
    Ok(())
}

fn validate_schema_sql_modes(source: &str, target: &str) -> Result<(), String> {
    db_structure_compare::mysql::validate_sql_modes(source, target)
}

fn mysql_database_signature(raw: &str, schema: &str) -> Result<String, String> {
    db_structure_compare::mysql::database_signature(raw, schema)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseDefinitionDiff {
    identical: bool,
    source_ddl: String,
    target_ddl: String,
}

#[tauri::command]
pub async fn db_diff_database_definition(
    src_id: String,
    src_schema: String,
    dst_id: String,
    dst_schema: String,
    storage: State<'_, StorageState>,
) -> Result<DatabaseDefinitionDiff, String> {
    validate_ident(&src_schema)?;
    validate_ident(&dst_schema)?;
    let (src_config, src_password) = load_conn(&src_id, &storage).await?;
    let (dst_config, dst_password) = load_conn(&dst_id, &storage).await?;
    db_structure_compare::ensure_complete_strategy(&src_config.conn_type)?;
    db_structure_compare::ensure_complete_strategy(&dst_config.conn_type)?;
    db_structure_compare::database_definition(
        &src_config,
        src_password.as_deref(),
        &src_schema,
        &dst_config,
        dst_password.as_deref(),
        &dst_schema,
    )
    .await
}

#[tauri::command]
pub async fn db_diff_schema_snapshot(
    src_id: String,
    src_schema: String,
    dst_id: String,
    dst_schema: String,
    task_id: Option<String>,
    app: tauri::AppHandle,
    storage: State<'_, StorageState>,
) -> Result<db_structure_compare::snapshot::SchemaSnapshotDiff, String> {
    validate_ident(&src_schema)?;
    validate_ident(&dst_schema)?;
    let (source, sp) = load_conn(&src_id, &storage).await?;
    let (target, dp) = load_conn(&dst_id, &storage).await?;
    db_structure_compare::snapshot::compare_command(
        &source,
        sp.as_deref(),
        &src_schema,
        &target,
        dp.as_deref(),
        &dst_schema,
        task_id.as_deref(),
        &app,
    )
    .await
}

fn validate_mysql_definition_columns(raw: &str, names: &[String]) -> Result<(), String> {
    db_structure_compare::mysql::validate_definition_columns(raw, names)
}

async fn mysql_schema_compare_definition(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<
    (
        Vec<ColumnInfo>,
        String,
        sqlx::mysql::MySqlConnection,
        Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
    ),
    String,
> {
    db_structure_compare::mysql::schema_compare_definition(config, password, schema, table).await
}

async fn mysql_schema_compare_read(
    conn: &mut sqlx::mysql::MySqlConnection,
    schema: &str,
    table: &str,
) -> Result<(Vec<ColumnInfo>, String), String> {
    db_structure_compare::mysql::schema_compare_read(conn, schema, table).await
}

#[tauri::command]
pub async fn db_diff_structure(
    src_id: String,
    src_schema: String,
    src_table: String,
    dst_id: String,
    dst_schema: String,
    dst_table: String,
    storage: State<'_, StorageState>,
    _ss_pool: State<'_, SsPool>,
    _registry: State<'_, DriverRegistry>,
) -> Result<StructureDiff, String> {
    validate_ident(&src_table)?;
    validate_ident(&dst_table)?;
    if !src_schema.is_empty() {
        validate_ident(&src_schema)?;
    }
    if !dst_schema.is_empty() {
        validate_ident(&dst_schema)?;
    }

    let (src_cfg, src_pwd) = load_conn(&src_id, &storage).await?;
    let (dst_cfg, dst_pwd) = load_conn(&dst_id, &storage).await?;

    db_structure_compare::validate_structure_pair(&src_cfg.conn_type, &dst_cfg.conn_type)?;
    let sf = struct_family(&src_cfg.conn_type);
    let df = struct_family(&dst_cfg.conn_type);
    let src_schema = if sf == 1 && src_schema.is_empty() {
        src_cfg
            .database
            .clone()
            .filter(|s| !s.is_empty())
            .ok_or("请选择源数据库")?
    } else {
        src_schema
    };
    let dst_schema = if df == 1 && dst_schema.is_empty() {
        dst_cfg
            .database
            .clone()
            .filter(|s| !s.is_empty())
            .ok_or("请选择目标数据库")?
    } else {
        dst_schema
    };
    db_structure_compare::structure_diff(
        &src_id,
        &src_cfg,
        src_pwd.as_deref(),
        &src_schema,
        &src_table,
        &dst_id,
        &dst_cfg,
        dst_pwd.as_deref(),
        &dst_schema,
        &dst_table,
        &_ss_pool,
        &_registry,
    )
    .await
}

fn mysql_structure_diff_from_definition(
    cols_src: Vec<ColumnInfo>,
    source_ddl: String,
    src_table: &str,
    cols_dst: Vec<ColumnInfo>,
    target_ddl: String,
    dst_schema: &str,
    dst_table: &str,
    target_sql_mode: &str,
) -> Result<StructureDiff, String> {
    db_structure_compare::mysql::structure_diff_from_definition(
        cols_src,
        source_ddl,
        src_table,
        cols_dst,
        target_ddl,
        dst_schema,
        dst_table,
        target_sql_mode,
    )
}

// ── 11. db_migrate_table ──────────────────────────────────────────────────────

#[cfg(test)]
mod migration_route_contract_tests {
    use super::db_migration::{
        migration_route_class, migration_source_strategy, migration_target_strategy,
        MigrationDbStrategy,
    };
    use crate::models::ConnType;

    fn kinds() -> Vec<ConnType> {
        vec![
            ConnType::Local,
            ConnType::Ssh,
            ConnType::Mysql,
            ConnType::Postgres,
            ConnType::Sqlite,
            ConnType::Redis,
            ConnType::Tidb,
            ConnType::OceanBase,
            ConnType::Mariadb,
            ConnType::KingBase,
            ConnType::OpenGauss,
            ConnType::ClickHouse,
            ConnType::Mongodb,
            ConnType::Duckdb,
            ConnType::SqlServer,
            ConnType::Oracle,
        ]
    }

    const EXPECTED_ROWS: [&str; 16] = [
        "SSSSSSSSSSSSSSSS",
        "SSSSSSSSSSSSSSSS",
        "TTMFFTMMMFFGTGGG",
        "TTFFFTFFFFFGTGGG",
        "TTFFFTFFFFFGTGGG",
        "SSSSSSSSSSSSSSSS",
        "TTMFFTMMMFFGTGGG",
        "TTMFFTMMMFFGTGGG",
        "TTMFFTMMMFFGTGGG",
        "TTFFFTFFFFFGTGGG",
        "TTFFFTFFFFFGTGGG",
        "TTGGGTGGGGGATGGG",
        "SSSSSSSSSSSSSSSS",
        "TTGGGTGGGGGGTGGG",
        "TTGGGTGGGGGGTGAG",
        "TTGGGTGGGGGGTGGA",
    ];

    const EXPECTED_SOURCE_STRATEGIES: [MigrationDbStrategy; 16] = [
        MigrationDbStrategy::Unsupported,
        MigrationDbStrategy::Unsupported,
        MigrationDbStrategy::Mysql,
        MigrationDbStrategy::Postgres,
        MigrationDbStrategy::Sqlite,
        MigrationDbStrategy::Unsupported,
        MigrationDbStrategy::TiDb,
        MigrationDbStrategy::OceanBase,
        MigrationDbStrategy::MariaDb,
        MigrationDbStrategy::KingBase,
        MigrationDbStrategy::OpenGauss,
        MigrationDbStrategy::ClickHouse,
        MigrationDbStrategy::Unsupported,
        MigrationDbStrategy::Duckdb,
        MigrationDbStrategy::SqlServer,
        MigrationDbStrategy::Oracle,
    ];

    const EXPECTED_TARGET_STRATEGIES: [MigrationDbStrategy; 16] = [
        MigrationDbStrategy::Unsupported,
        MigrationDbStrategy::Unsupported,
        MigrationDbStrategy::Mysql,
        MigrationDbStrategy::Postgres,
        MigrationDbStrategy::Sqlite,
        MigrationDbStrategy::Unsupported,
        MigrationDbStrategy::TiDb,
        MigrationDbStrategy::OceanBase,
        MigrationDbStrategy::MariaDb,
        MigrationDbStrategy::KingBase,
        MigrationDbStrategy::OpenGauss,
        MigrationDbStrategy::ClickHouse,
        MigrationDbStrategy::Unsupported,
        MigrationDbStrategy::Duckdb,
        MigrationDbStrategy::SqlServer,
        MigrationDbStrategy::Oracle,
    ];

    fn expected_code(source_index: usize, target_index: usize) -> char {
        EXPECTED_ROWS[source_index]
            .chars()
            .nth(target_index)
            .unwrap()
    }

    fn route_name(code: char) -> &'static str {
        match code {
            'S' => "unsupported-source",
            'T' => "unsupported-target",
            'A' => "same-engine-special",
            'M' => "mysql-pair-preflight",
            'F' => "stream-eligible",
            'G' => "general-buffered",
            _ => unreachable!(),
        }
    }

    #[test]
    fn production_source_target_dispatch_matches_the_complete_conn_type_matrix() {
        let kinds = kinds();
        for (source_index, source) in kinds.iter().enumerate() {
            for (target_index, target) in kinds.iter().enumerate() {
                assert_eq!(
                    migration_route_class(source, target),
                    route_name(expected_code(source_index, target_index)),
                    "route mismatch for {source:?} -> {target:?}"
                );
                assert_eq!(
                    migration_source_strategy(source),
                    EXPECTED_SOURCE_STRATEGIES[source_index],
                    "source workflow strategy mismatch for {source:?} -> {target:?}"
                );
                assert_eq!(
                    migration_target_strategy(target),
                    EXPECTED_TARGET_STRATEGIES[target_index],
                    "target workflow strategy mismatch for {source:?} -> {target:?}"
                );
            }
        }
    }

    #[test]
    fn special_engine_cross_type_pairs_remain_general_buffered() {
        for source in [ConnType::Oracle, ConnType::SqlServer, ConnType::ClickHouse] {
            for target in [ConnType::Oracle, ConnType::SqlServer, ConnType::ClickHouse] {
                if source != target {
                    assert_eq!(
                        migration_route_class(&source, &target),
                        "general-buffered",
                        "cross-type branch changed for {source:?} -> {target:?}"
                    );
                    assert_ne!(
                        migration_route_class(&source, &target),
                        "same-engine-special",
                        "cross-type pair must not enter the special workflow"
                    );
                }
            }
        }
    }

    #[test]
    fn production_stream_eligibility_matches_the_frozen_pair_boundary() {
        let streaming_types = [
            ConnType::Mysql,
            ConnType::Postgres,
            ConnType::Sqlite,
            ConnType::Tidb,
            ConnType::OceanBase,
            ConnType::Mariadb,
            ConnType::KingBase,
            ConnType::OpenGauss,
        ];
        let kinds = kinds();
        for source in &kinds {
            for target in &kinds {
                let expected = streaming_types.contains(source) && streaming_types.contains(target);
                assert_eq!(
                    super::db_migration::migration_stream_pair_eligible(
                        source, target, false, true, "append"
                    ),
                    expected,
                    "stream eligibility changed for {source:?} -> {target:?}"
                );
            }
        }
        assert!(super::db_migration::migration_stream_pair_eligible(
            &ConnType::Mysql,
            &ConnType::OceanBase,
            false,
            false,
            "replace"
        ));
        assert!(!super::db_migration::migration_stream_pair_eligible(
            &ConnType::Postgres,
            &ConnType::Mysql,
            false,
            false,
            "replace"
        ));
        assert!(super::db_migration::migration_stream_pair_eligible(
            &ConnType::Mysql,
            &ConnType::Mysql,
            true,
            true,
            "replace"
        ));
        assert!(!super::db_migration::migration_stream_pair_eligible(
            &ConnType::Mysql,
            &ConnType::Mysql,
            false,
            true,
            "mirror"
        ));
    }
}

use db_migration::strategies::mysql::{
    migration_preflight_is_mysql_pair, mysql_migration_column_safety,
    mysql_validate_migration_target,
};

fn same_engine_migration_is_single_atomic_statement(
    same_conn: bool,
    strategy: &str,
    do_structure: bool,
    do_data: bool,
    clear_before: bool,
) -> bool {
    same_conn && strategy == "append" && !do_structure && do_data && !clear_before
}

fn same_engine_structure_copy_allowed(same_conn: bool, do_structure: bool) -> bool {
    !same_conn || !do_structure
}

fn same_engine_cross_connection_supported(source: &ConnType, target: &ConnType) -> bool {
    matches!(
        (source, target),
        (ConnType::Oracle, ConnType::Oracle)
            | (ConnType::SqlServer, ConnType::SqlServer)
            | (ConnType::ClickHouse, ConnType::ClickHouse)
    )
}

pub(super) use db_migration::strategies::clickhouse::rewrite_table_ddl as clickhouse_rewrite_table_ddl;

pub(super) use db_migration::strategies::duckdb::rewrite_table_ddl as duckdb_rewrite_table_ddl;

pub(super) use db_migration::strategies::oracle::rewrite_table_ddl as oracle_rewrite_table_ddl;

pub(super) use db_migration::strategies::sqlserver::rewrite_table_ddl as sqlserver_rewrite_table_ddl;

#[cfg(test)]
mod same_engine_atomicity_tests {
    use super::{
        clickhouse_rewrite_table_ddl, clickhouse_string_literal, duckdb_rewrite_table_ddl,
        oracle_rewrite_table_ddl, same_engine_cross_connection_supported,
        same_engine_migration_is_single_atomic_statement, same_engine_structure_copy_allowed,
        sqlserver_rewrite_table_ddl,
    };
    use crate::models::ConnType;

    #[test]
    fn only_same_connection_append_data_is_allowed_without_transaction_wrapper() {
        assert!(same_engine_migration_is_single_atomic_statement(
            true, "append", false, true, false
        ));
        for case in [
            (false, "append", false, true, false),
            (true, "replace", false, true, false),
            (true, "truncate", false, true, true),
            (true, "append", true, true, false),
            (true, "append", false, false, false),
        ] {
            assert!(!same_engine_migration_is_single_atomic_statement(
                case.0, case.1, case.2, case.3, case.4
            ));
        }
    }

    #[test]
    fn same_connection_structure_copy_is_never_allowed() {
        assert!(!same_engine_structure_copy_allowed(true, true));
        assert!(same_engine_structure_copy_allowed(true, false));
        assert!(same_engine_structure_copy_allowed(false, true));
    }

    #[test]
    fn cross_connection_copy_is_limited_to_the_same_engine() {
        assert!(same_engine_cross_connection_supported(
            &ConnType::Oracle,
            &ConnType::Oracle
        ));
        assert!(same_engine_cross_connection_supported(
            &ConnType::SqlServer,
            &ConnType::SqlServer
        ));
        assert!(same_engine_cross_connection_supported(
            &ConnType::ClickHouse,
            &ConnType::ClickHouse
        ));
        assert!(!same_engine_cross_connection_supported(
            &ConnType::Oracle,
            &ConnType::SqlServer
        ));
        assert!(!same_engine_cross_connection_supported(
            &ConnType::Postgres,
            &ConnType::Postgres
        ));
    }

    #[test]
    fn clickhouse_cross_database_ddl_only_rewrites_the_table_reference() {
        let raw =
            "CREATE TABLE `source_db`.`orders` (\n `id` UInt64\n) ENGINE = MergeTree ORDER BY id";
        let rewritten =
            clickhouse_rewrite_table_ddl(raw, "source_db", "orders", "target_db", "orders_copy")
                .unwrap();
        assert_eq!(rewritten, "CREATE TABLE `target_db`.`orders_copy` (\n `id` UInt64\n) ENGINE = MergeTree ORDER BY id");
        assert!(clickhouse_rewrite_table_ddl(
            raw,
            "source_db",
            "other",
            "target_db",
            "orders_copy"
        )
        .is_err());
    }

    #[test]
    fn clickhouse_ddl_rewrite_handles_optional_clause_and_preserves_engine_literals() {
        let raw = "CREATE TABLE IF NOT EXISTS `source_db`.`orders` (id UInt64) ENGINE = MergeTree ORDER BY tuple() COMMENT 'source_db.orders'";
        let rewritten =
            clickhouse_rewrite_table_ddl(raw, "source_db", "orders", "target_db", "orders_copy")
                .unwrap();
        assert_eq!(rewritten, "CREATE TABLE IF NOT EXISTS `target_db`.`orders_copy` (id UInt64) ENGINE = MergeTree ORDER BY tuple() COMMENT 'source_db.orders'");

        let raw_with_whitespace =
            "CREATE TABLE\n  `source_db`.`orders` (id UInt64) ENGINE = MergeTree ORDER BY id";
        assert_eq!(
            clickhouse_rewrite_table_ddl(
                raw_with_whitespace,
                "source_db",
                "orders",
                "target_db",
                "orders_copy"
            )
            .unwrap(),
            "CREATE TABLE\n  `target_db`.`orders_copy` (id UInt64) ENGINE = MergeTree ORDER BY id"
        );
    }

    #[test]
    fn clickhouse_string_literal_escapes_backslash_and_control_characters() {
        assert_eq!(clickhouse_string_literal("plain text"), "'plain text'");
        assert_eq!(
            clickhouse_string_literal("a'b\\c\n\r\t\0"),
            "'a\\'b\\\\c\\n\\r\\t\\0'"
        );
    }

    #[test]
    fn duckdb_cross_database_ddl_rewrites_only_the_create_table_reference() {
        let raw = "CREATE TABLE \"main\".\"orders\" (id BIGINT PRIMARY KEY, code VARCHAR UNIQUE, CHECK (id > 0));";
        let rewritten =
            duckdb_rewrite_table_ddl(raw, "main", "orders", "archive", "orders_copy").unwrap();
        assert_eq!(rewritten, "CREATE TABLE \"archive\".\"orders_copy\" (id BIGINT PRIMARY KEY, code VARCHAR UNIQUE, CHECK (id > 0));");
        assert!(duckdb_rewrite_table_ddl(raw, "main", "other", "archive", "orders_copy").is_err());
    }

    #[test]
    fn oracle_cross_schema_ddl_only_rewrites_the_create_table_reference() {
        let raw = "CREATE TABLE \"SRC\".\"ORDERS\" (\"ID\" NUMBER PRIMARY KEY) TABLESPACE \"APP\"";
        let rewritten =
            oracle_rewrite_table_ddl(raw, "src", "orders", "dst", "orders_copy").unwrap();
        assert_eq!(
            rewritten,
            "CREATE TABLE \"DST\".\"ORDERS_COPY\" (\"ID\" NUMBER PRIMARY KEY) TABLESPACE \"APP\""
        );
        assert!(oracle_rewrite_table_ddl(raw, "src", "other", "dst", "orders_copy").is_err());
    }

    #[test]
    fn sqlserver_cross_database_ddl_rewrites_only_the_source_table_reference() {
        let raw = "CREATE TABLE [srcdb].[dbo].[orders] ([id] int CONSTRAINT [pk_orders] PRIMARY KEY);\nCREATE INDEX [ix_orders] ON [dbo].[orders] ([id]);";
        let rewritten =
            sqlserver_rewrite_table_ddl(raw, "srcdb", "orders", "dstdb", "orders_copy").unwrap();
        assert!(rewritten.contains("CREATE TABLE [dstdb].[dbo].[orders_copy]"));
        assert!(rewritten.contains("CREATE INDEX [ix_orders] ON [dstdb].[dbo].[orders_copy]"));
        assert!(
            sqlserver_rewrite_table_ddl(raw, "srcdb", "other", "dstdb", "orders_copy").is_err()
        );
    }
}

// Check actual sessions rather than saved connection IDs or host spellings.

// Preflight and the locked source session must decode the same metadata.

#[tauri::command]
pub async fn db_migrate_table(
    src_id: String,
    src_schema: String,
    src_table: String,
    dst_id: String,
    dst_schema: String,
    dst_table: String,
    strategy: String,
    batch_size: u64,
    options: Option<MigrateOptions>,
    app_handle: tauri::AppHandle,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, super::driver::DriverRegistry>,
    ss_pool: State<'_, SsPool>,
) -> Result<MigrateResult, String> {
    db_migration::workflow::db_migrate_table_impl(
        src_id, src_schema, src_table, dst_id, dst_schema, dst_table, strategy, batch_size,
        options, app_handle, storage, duck_pool, registry, ss_pool,
    )
    .await
}

// ── S3.3 跨引擎迁移辅助 ─────────────────────────────────────────────────────

/// 拆出类型的基名(大写)与括号内参数，如 "varchar(255)" → ("VARCHAR", Some("255"))
fn base_and_len(raw: &str) -> (String, Option<String>) {
    let s = raw.trim();
    match (s.find('('), s.rfind(')')) {
        (Some(a), Some(b)) if b > a => (
            s[..a].trim().to_uppercase(),
            Some(s[a + 1..b].trim().to_string()),
        ),
        _ => (s.to_uppercase(), None),
    }
}

use db_migration::strategies::postgres::{pg_relation_oid, pg_restore_backup};

// ── 流式迁移基础设施（MySQL / PostgreSQL / SQLite）────────────────────────────────
#[cfg(test)]
#[path = "migration_scalar_tests.rs"]
mod migration_scalar_tests;

use db_migration::strategies::mysql::{
    mysql_migration_projection, mysql_migration_scalar, mysql_numeric_columns_for_target,
    mysql_transfer_row,
};
pub(crate) use db_migration::strategies::postgres::{fmt_f32, fmt_f64};

/// 流式写入的目标连接（按方言分派）
/// field 1 的 Arc<DbTunnel> 不被直接读取，但必须持有以保持 SSH 隧道存活（Drop 守卫）
#[allow(dead_code)]
enum StreamDst {
    My(
        sqlx::mysql::MySqlConnection,
        Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
    ),
    Pg(
        sqlx::postgres::PgConnection,
        Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
    ),
    Lite(sqlx::sqlite::SqliteConnection),
}

struct DstSetup {
    dst: StreamDst,
    dst_q: String,      // 目标表（含 schema、按方言引用）
    pg_pk: Vec<String>, // 仅 PG upsert 用
    /// replace 策略下备份旧表的引用名；drive_stream 成功后 DROP，失败后 RENAME 回原表
    bak_q: Option<String>,
    orig_q: Option<String>, // bak_q 对应的原始表名（用于失败后恢复）
    /// Only a private stage is written before publication. Never restore/drop final names on errors.
    publication: Option<mysql_publication::MySqlPublication>,
    pg_created_oid: Option<i64>,
    verify_all_rows: bool,
    requires_row_writes: bool,
    mysql_numeric_columns: Vec<String>, // ENUM ordinals / SET masks must never travel as labels.
}

/// 仅替换 SHOW CREATE TABLE 返回的首个表名。列、索引、外键和表选项一字不改。
/// DDL 不符合预期时失败，而不是猜测或拼装一个可能不等价的目标表。
fn mysql_apply_ddl(raw: &str, src_table: &str, dst_q: &str) -> Result<String, String> {
    mysql_publication::mysql_apply_ddl(raw, src_table, dst_q)
}

/// SHOW CREATE emits one physical line per column; never reconstruct attributes
/// from ColumnInfo, which omits collation, comments and ON UPDATE/generated SQL.
fn mysql_column_definition<'a>(raw: &'a str, column: &str) -> Result<&'a str, String> {
    db_structure_compare::mysql::column_definition(raw, column)
}

fn mysql_export_database_ddl(raw: &str, schema: &str) -> Result<String, String> {
    let prefix = format!("CREATE DATABASE {}", q_mysql(schema));
    let rest = raw
        .strip_prefix(&prefix)
        .ok_or("数据库原始定义格式异常，已拒绝改写")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return Err("数据库原始定义格式异常".into());
    }
    Ok(format!(
        "CREATE DATABASE IF NOT EXISTS {}{rest}",
        q_mysql(schema)
    ))
}

fn mysql_table_index_and_options(
    raw: &str,
    table: &str,
    columns: &[ColumnInfo],
) -> Result<(String, String), String> {
    db_structure_compare::mysql::table_index_and_options(raw, table, columns)
}

fn normalize_mysql_table_options(options: &str) -> String {
    db_structure_compare::mysql::normalize_table_options(options)
}

async fn create_mysql_verified(
    conn: &mut sqlx::mysql::MySqlConnection,
    ddl: &str,
    dst_q: &str,
    dst_table: &str,
) -> Result<(), String> {
    mysql_publication::create_mysql_verified(conn, ddl, dst_q, dst_table).await
}

#[cfg(test)]
mod mysql_ddl_fidelity_tests {
    use super::mysql_apply_ddl;

    #[test]
    fn transfer_digest_handles_null_boundaries_duplicates_and_same_count_changes() {
        let digest = |rows: Vec<Vec<Option<&str>>>| {
            let mut d = super::TransferDigest::default();
            for r in rows {
                d.add(
                    &r.into_iter()
                        .map(|v| v.map(String::from))
                        .collect::<Vec<_>>(),
                );
            }
            d
        };
        assert_ne!(digest(vec![vec![None]]), digest(vec![vec![Some("")]]));
        assert_ne!(
            digest(vec![vec![Some("a"), Some("bc")]]),
            digest(vec![vec![Some("ab"), Some("c")]])
        );
        assert_ne!(digest(vec![vec![Some("1")]]), digest(vec![vec![Some("2")]]));
        assert_ne!(
            digest(vec![vec![Some("1")]]),
            digest(vec![vec![Some("1")], vec![Some("1")]])
        );
        assert_eq!(
            digest(vec![vec![Some("1")], vec![Some("2")]]),
            digest(vec![vec![Some("2")], vec![Some("1")]])
        );
    }

    #[test]
    fn where_filter_rejects_statement_and_query_suffix_injection() {
        for unsafe_filter in [
            "id = 1; DELETE FROM important",
            "id = 1 UNION SELECT 2",
            "id = 1 ORDER BY id",
            "id = 1 LIMIT 1",
            "id = 1 -- hide generated suffix",
        ] {
            assert!(
                super::validate_where(unsafe_filter).is_err(),
                "accepted: {unsafe_filter}"
            );
        }
        assert!(super::validate_where("id > 0 AND (name = 'a;b' OR name IS NULL)").is_ok());
        assert!(super::validate_where("`id` > CAST(X'313233' AS CHAR)").is_ok());
    }

    #[test]
    fn migration_only_replaces_table_identifier_in_user_ddl() {
        let source = include_str!("fixtures/mc_pos_settlement_company.sql").trim_end();
        let expected = source.replacen(
            "CREATE TABLE `mc_pos_settlement_company`",
            "CREATE TABLE `target_db`.`mc_pos_settlement_company`",
            1,
        );
        assert_eq!(
            mysql_apply_ddl(
                source,
                "mc_pos_settlement_company",
                "`target_db`.`mc_pos_settlement_company`"
            )
            .unwrap(),
            expected
        );
    }

    #[test]
    fn database_export_preserves_charset_collation_and_version_comments() {
        let raw = "CREATE DATABASE `a` /*!40100 DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci */ /*!80016 DEFAULT ENCRYPTION='N' */";
        assert_eq!(
            super::mysql_export_database_ddl(raw, "a").unwrap(),
            raw.replacen("CREATE DATABASE", "CREATE DATABASE IF NOT EXISTS", 1)
        );
        assert!(super::mysql_export_database_ddl(raw, "other").is_err());
    }

    #[test]
    fn migration_preserves_foreign_keys_and_column_collations() {
        let source = "CREATE TABLE `child` (\n  `id` bigint NOT NULL,\n  `name` varchar(24) CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_bin NOT NULL,\n  CONSTRAINT `fk_parent` FOREIGN KEY (`id`) REFERENCES `parent` (`id`) ON DELETE CASCADE\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci";
        let expected = source.replacen("CREATE TABLE `child`", "CREATE TABLE `dest`.`child`", 1);
        assert_eq!(
            mysql_apply_ddl(source, "child", "`dest`.`child`").unwrap(),
            expected
        );
    }

    #[test]
    fn structure_diff_uses_complete_column_sql_including_expression_defaults() {
        let source = include_str!("fixtures/mc_pos_settlement_company.sql").trim_end();
        assert_eq!(super::mysql_column_definition(source, "update_time").unwrap(),
            "`update_time` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP COMMENT '更新时间'");
        let source = "CREATE TABLE `t` (\n  `s` varchar(24) CHARACTER SET latin1 COLLATE latin1_bin DEFAULT 'a,b' COMMENT 'ends,',\n  `calc` int GENERATED ALWAYS AS ((1 + 2)) STORED\n) ENGINE=InnoDB";
        assert_eq!(
            super::mysql_column_definition(source, "s").unwrap(),
            "`s` varchar(24) CHARACTER SET latin1 COLLATE latin1_bin DEFAULT 'a,b' COMMENT 'ends,'"
        );
        assert_eq!(
            super::mysql_column_definition(source, "calc").unwrap(),
            "`calc` int GENERATED ALWAYS AS ((1 + 2)) STORED"
        );
        assert!(super::mysql_column_definition(source, "missing").is_err());
    }

    #[test]
    fn structure_diff_detects_attributes_missing_from_column_summary() {
        let base = "CREATE TABLE `t` (\n  `s` varchar(24) DEFAULT 'x'\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4";
        let col = crate::models::ColumnInfo {
            name: "s".into(),
            data_type: "varchar(24)".into(),
            nullable: true,
            key: String::new(),
            default_value: Some("x".into()),
        };
        for definition in [
            "`s` varchar(24) CHARACTER SET latin1 COLLATE latin1_bin DEFAULT 'x'",
            "`s` varchar(24) DEFAULT 'x' COMMENT 'different'",
            "`s` varchar(24) DEFAULT 'x' INVISIBLE",
        ] {
            let other = base.replace("`s` varchar(24) DEFAULT 'x'", definition);
            assert_eq!(
                super::mysql_table_index_and_options(base, "t", std::slice::from_ref(&col))
                    .unwrap(),
                super::mysql_table_index_and_options(&other, "t", std::slice::from_ref(&col))
                    .unwrap()
            );
            assert_ne!(
                super::mysql_column_definition(base, "s").unwrap(),
                super::mysql_column_definition(&other, "s").unwrap()
            );
        }
        let other = base.replace("DEFAULT CHARSET=utf8mb4", "DEFAULT CHARSET=latin1");
        assert_ne!(
            super::mysql_table_index_and_options(base, "t", std::slice::from_ref(&col)).unwrap(),
            super::mysql_table_index_and_options(&other, "t", &[col]).unwrap()
        );
    }

    #[test]
    fn structure_diff_treats_explicit_btree_as_default_for_innodb_indexes() {
        let source = "CREATE TABLE `t` (\n  `id` bigint NOT NULL,\n  PRIMARY KEY (`id`),\n  UNIQUE KEY `uk_id` (`id`)\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4";
        let target = source
            .replace("PRIMARY KEY (`id`)", "PRIMARY KEY (`id`) USING BTREE")
            .replace(
                "UNIQUE KEY `uk_id` (`id`)",
                "UNIQUE KEY `uk_id` (`id`) USING BTREE",
            );
        let col = crate::models::ColumnInfo {
            name: "id".into(),
            data_type: "bigint".into(),
            nullable: false,
            key: "PRI".into(),
            default_value: None,
        };
        assert_eq!(
            super::mysql_table_index_and_options(source, "t", std::slice::from_ref(&col)).unwrap(),
            super::mysql_table_index_and_options(&target, "t", std::slice::from_ref(&col)).unwrap()
        );
    }

    #[test]
    fn structure_diff_ignores_index_clause_position_but_keeps_column_order() {
        let source = "CREATE TABLE `t` (\n  `a` int NOT NULL,\n  `b` int NOT NULL,\n  KEY `idx_a` (`a`),\n  UNIQUE KEY `uk_ba` (`b`,`a`)\n) ENGINE=InnoDB";
        let reordered = "CREATE TABLE `t` (\n  `a` int NOT NULL,\n  `b` int NOT NULL,\n  UNIQUE KEY `uk_ba` (`b`,`a`),\n  KEY `idx_a` (`a`)\n) ENGINE=InnoDB";
        let changed_column_order = reordered.replace("(`b`,`a`)", "(`a`,`b`)");
        let columns = [
            crate::models::ColumnInfo {
                name: "a".into(),
                data_type: "int".into(),
                nullable: false,
                key: String::new(),
                default_value: None,
            },
            crate::models::ColumnInfo {
                name: "b".into(),
                data_type: "int".into(),
                nullable: false,
                key: String::new(),
                default_value: None,
            },
        ];
        let source_parts = super::mysql_table_index_and_options(source, "t", &columns).unwrap();
        let reordered_parts =
            super::mysql_table_index_and_options(reordered, "t", &columns).unwrap();
        let changed_parts =
            super::mysql_table_index_and_options(&changed_column_order, "t", &columns).unwrap();
        assert_eq!(source_parts, reordered_parts);
        assert_ne!(source_parts, changed_parts);
    }

    #[test]
    fn structure_diff_reports_field_collation_in_before_and_after_definitions() {
        let source = "CREATE TABLE `t` (\n  `pos_no` varchar(24) CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci NOT NULL\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4".to_string();
        let target = "CREATE TABLE `t` (\n  `pos_no` varchar(24) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4".to_string();
        let column = crate::models::ColumnInfo {
            name: "pos_no".into(),
            data_type: "varchar(24)".into(),
            nullable: false,
            key: String::new(),
            default_value: None,
        };
        let diff = super::mysql_structure_diff_from_definition(
            vec![column.clone()],
            source,
            "t",
            vec![column],
            target,
            "db",
            "t",
            "",
        )
        .unwrap();
        assert_eq!(diff.modified.len(), 1);
        assert!(diff.modified[0]
            .before_definition
            .as_deref()
            .unwrap()
            .contains("COLLATE utf8mb4_bin"));
        assert!(diff.modified[0]
            .after_definition
            .as_deref()
            .unwrap()
            .contains("COLLATE utf8mb4_0900_ai_ci"));
        assert!(diff.alter_sql.contains("COLLATE utf8mb4_0900_ai_ci"));
    }

    #[test]
    fn structure_diff_compares_columns_when_only_table_default_collation_differs() {
        let source = "CREATE TABLE `mc_app_menu` (\n  `id` bigint unsigned NOT NULL AUTO_INCREMENT COMMENT '主键',\n  `menu_no` varchar(24) COLLATE utf8mb4_unicode_ci NOT NULL COMMENT '业务标识',\n  PRIMARY KEY (`id`) USING BTREE,\n  UNIQUE KEY `uk_menu_no` (`menu_no`) USING BTREE\n) ENGINE=InnoDB AUTO_INCREMENT=131 DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci ROW_FORMAT=DYNAMIC COMMENT='菜单'".to_string();
        let target = "CREATE TABLE `mc_app_menu` (\n  `id` bigint unsigned NOT NULL AUTO_INCREMENT COMMENT '主键',\n  `menu_no` varchar(24) NOT NULL COMMENT '业务标识',\n  PRIMARY KEY (`id`) USING BTREE,\n  UNIQUE KEY `uk_menu_no` (`menu_no`) USING BTREE\n) ENGINE=InnoDB AUTO_INCREMENT=131 DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci ROW_FORMAT=DYNAMIC COMMENT='菜单'".to_string();
        let id = crate::models::ColumnInfo {
            name: "id".into(),
            data_type: "bigint unsigned".into(),
            nullable: false,
            key: "PRI".into(),
            default_value: None,
        };
        let menu_no = crate::models::ColumnInfo {
            name: "menu_no".into(),
            data_type: "varchar(24)".into(),
            nullable: false,
            key: "UNI".into(),
            default_value: None,
        };
        let diff = super::mysql_structure_diff_from_definition(
            vec![id.clone(), menu_no.clone()],
            source,
            "mc_app_menu",
            vec![id, menu_no],
            target,
            "sql_maychi_test",
            "mc_app_menu",
            "",
        )
        .unwrap();
        assert_eq!(
            diff.modified
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["menu_no"]
        );
        let options = diff.table_options.expect("表默认排序规则差异需要显示");
        assert!(options.source.contains("COLLATE=utf8mb4_unicode_ci"));
        assert!(options.target.contains("COLLATE=utf8mb4_0900_ai_ci"));
        assert!(
            diff.alter_sql.is_empty(),
            "表选项尚未纳入完整 ALTER 时不能输出部分 SQL"
        );
        assert!(diff.alter_block_reason.is_some());
    }

    #[test]
    fn mysql_table_options_ignore_auto_increment_runtime_counter_only() {
        assert_eq!(
            super::normalize_mysql_table_options(
                "ENGINE=InnoDB AUTO_INCREMENT=131 DEFAULT CHARSET=utf8mb4"
            ),
            super::normalize_mysql_table_options(
                "ENGINE=InnoDB AUTO_INCREMENT=999 DEFAULT CHARSET=utf8mb4"
            )
        );
        assert_ne!(
            super::normalize_mysql_table_options(
                "ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"
            ),
            super::normalize_mysql_table_options(
                "ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci"
            )
        );
        assert_eq!(
            super::normalize_mysql_table_options(
                "ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 ROW_FORMAT=DYNAMIC"
            ),
            super::normalize_mysql_table_options(
                "ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 ROW_FORMAT=COMPACT"
            )
        );
        assert_eq!(
            super::normalize_mysql_table_options("ENGINE=InnoDB DEFAULT CHARSET=utf8mb4"),
            super::normalize_mysql_table_options(
                "ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 ROW_FORMAT=DYNAMIC"
            )
        );
        assert_eq!(
            super::normalize_mysql_table_options(
                "ENGINE=InnoDB AUTO_INCREMENT = 3 DEFAULT CHARSET=utf8mb4"
            ),
            super::normalize_mysql_table_options(
                "ENGINE=InnoDB AUTO_INCREMENT = 1025 DEFAULT CHARSET=utf8mb4"
            )
        );
    }

    #[test]
    fn structure_diff_ignores_only_auto_increment_value_in_full_table_ddl() {
        let source = "CREATE TABLE `mc_business_owner` (\n  `id` bigint unsigned NOT NULL AUTO_INCREMENT COMMENT '主键'\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci ROW_FORMAT=DYNAMIC COMMENT='商务负责人主数据表，记录内部维护运营商关系的商务/运营人员'".to_string();
        let target = "CREATE TABLE `mc_business_owner` (\n  `id` bigint unsigned NOT NULL AUTO_INCREMENT COMMENT '主键'\n) ENGINE=InnoDB AUTO_INCREMENT=3 DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci ROW_FORMAT=DYNAMIC COMMENT='商务负责人主数据表，记录内部维护运营商关系的商务/运营人员'".to_string();
        let diff = super::mysql_structure_diff_from_definition(
            vec![],
            source,
            "mc_business_owner",
            vec![],
            target,
            "sql_maychi_test",
            "mc_business_owner",
            "",
        )
        .unwrap();
        assert!(
            diff.table_options.is_none(),
            "AUTO_INCREMENT 运行时计数不能成为表选项差异"
        );
        assert!(
            diff.alter_sql.is_empty(),
            "不能为 AUTO_INCREMENT 计数变化生成结构同步 SQL"
        );
    }

    #[test]
    fn structure_diff_ignores_runtime_counter_and_row_format_but_keeps_column_definition_changes() {
        let source = "CREATE TABLE `mc_device_online` (\n  `device_no` varchar(24) NOT NULL COMMENT '终端业务编号：BOARD=mc_device.device_no, PAX=mc_device_pos.pos_no',\n  `client_id` varchar(128) NOT NULL DEFAULT '' COMMENT 'MQTT clientId（AWS 端为 IMEI 或 pos_sn）'\n) ENGINE=InnoDB AUTO_INCREMENT=1025 DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci".to_string();
        let target = "CREATE TABLE `mc_device_online` (\n  `device_no` varchar(24) NOT NULL COMMENT '当前柜体或POS编号；离柜BOARD为NULL',\n  `client_id` varchar(128) NOT NULL COMMENT '物理终端MQTT clientId；旧空值为NULL'\n) ENGINE=InnoDB AUTO_INCREMENT=17 DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci ROW_FORMAT=DYNAMIC".to_string();
        let cols = |default_value: Option<&str>| crate::models::ColumnInfo {
            name: "unused".into(),
            data_type: "varchar(128)".into(),
            nullable: false,
            key: String::new(),
            default_value: default_value.map(str::to_string),
        };
        let source_cols = vec![
            crate::models::ColumnInfo {
                name: "device_no".into(),
                data_type: "varchar(24)".into(),
                nullable: false,
                key: String::new(),
                default_value: None,
            },
            {
                let mut c = cols(Some(""));
                c.name = "client_id".into();
                c
            },
        ];
        let target_cols = vec![
            crate::models::ColumnInfo {
                name: "device_no".into(),
                data_type: "varchar(24)".into(),
                nullable: false,
                key: String::new(),
                default_value: None,
            },
            {
                let mut c = cols(None);
                c.name = "client_id".into();
                c
            },
        ];
        let diff = super::mysql_structure_diff_from_definition(
            source_cols,
            source,
            "mc_device_online",
            target_cols,
            target,
            "db",
            "mc_device_online",
            "",
        )
        .unwrap();
        assert_eq!(
            diff.modified
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["device_no", "client_id"]
        );
        assert!(
            diff.table_options.is_none(),
            "AUTO_INCREMENT/ROW_FORMAT 不应造成表级差异"
        );
        assert!(!diff.alter_sql.is_empty(), "字段定义差异应生成 ALTER TABLE");
    }

    #[test]
    fn migration_rejects_malformed_source_ddl_instead_of_building_partial_table() {
        assert!(mysql_apply_ddl("CREATE VIEW `v` AS SELECT 1", "v", "`dest`.`v`").is_err());
        assert!(mysql_apply_ddl("CREATE TABLE `broken`", "broken", "`dest`.`broken`").is_err());
    }

    #[tokio::test]
    #[ignore = "requires explicitly selected disposable local MySQL: DBTERM_TEST_MYSQL_PORT"]
    async fn real_mysql_setup_preserves_ddl_and_restores_existing_table_on_create_failure() {
        use super::*;
        use sqlx::Row;
        let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT")
            .expect("disposable port required")
            .parse()
            .unwrap();
        let db = format!("dbterm_test_{}", uuid::Uuid::new_v4().simple());
        let config: ConnConfig = serde_json::from_value(serde_json::json!({
            "id":"disposable-mysql-test", "name":"disposable", "type":"mysql",
            "host":"127.0.0.1", "port":port, "username":"root", "useSsl":false,
            "createdAt":0, "updatedAt":0
        }))
        .unwrap();
        let (mut conn, _) = mysql_connect(&config, None).await.unwrap();
        sqlx::query(&format!("CREATE DATABASE `{db}` DEFAULT CHARSET=latin1"))
            .execute(&mut conn)
            .await
            .unwrap();
        let source_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        let full_source = include_str!("fixtures/mc_pos_settlement_company.sql").trim_end();
        let mut full_setup = open_stream_dst(
            &config,
            None,
            &db,
            "mc_pos_settlement_company",
            "replace",
            true,
            false,
            false,
            false,
            &[],
            &[],
            false,
            "",
            &ConnType::Mysql,
            "mc_pos_settlement_company",
            Some(full_source),
            Some(&source_mode),
        )
        .await
        .unwrap()
        .unwrap();
        stream_finish(&mut full_setup, false, false).await.unwrap();
        drop(full_setup);
        let row = sqlx::query(&format!(
            "SHOW CREATE TABLE `{db}`.`mc_pos_settlement_company`"
        ))
        .fetch_one(&mut conn)
        .await
        .unwrap();
        let full_actual: String = row.try_get(1).unwrap();
        assert_eq!(full_actual, full_source);
        // Column summaries are equal while complete definitions differ. Apply exactly
        // the raw MODIFY clause used by the structure diff and compare full DDL.
        sqlx::query(&format!("CREATE TABLE `{db}`.`diff_source` (id int PRIMARY KEY, s varchar(24) CHARACTER SET latin1 COLLATE latin1_bin DEFAULT 'x' COMMENT 'source' INVISIBLE) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4"))
            .execute(&mut conn).await.unwrap();
        sqlx::query(&format!("CREATE TABLE `{db}`.`diff_target` (id int PRIMARY KEY, s varchar(24) DEFAULT 'x') ENGINE=InnoDB DEFAULT CHARSET=utf8mb4"))
            .execute(&mut conn).await.unwrap();
        let source_row = sqlx::query(&format!("SHOW CREATE TABLE `{db}`.`diff_source`"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        let source_sql: String = source_row.try_get(1).unwrap();
        let target_row = sqlx::query(&format!("SHOW CREATE TABLE `{db}`.`diff_target`"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        let target_sql: String = target_row.try_get(1).unwrap();
        assert_ne!(
            mysql_column_definition(&source_sql, "s").unwrap(),
            mysql_column_definition(&target_sql, "s").unwrap()
        );
        sqlx::query(&format!(
            "ALTER TABLE `{db}`.`diff_target` MODIFY COLUMN {}",
            mysql_column_definition(&source_sql, "s").unwrap()
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        let after = sqlx::query(&format!("SHOW CREATE TABLE `{db}`.`diff_target`"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        let after: String = after.try_get(1).unwrap();
        assert_eq!(
            mysql_apply_ddl(&after, "diff_target", "`same`").unwrap(),
            mysql_apply_ddl(&source_sql, "diff_source", "`same`").unwrap()
        );
        let raw = "CREATE TABLE `source` (\n  `id` bigint unsigned NOT NULL AUTO_INCREMENT,\n  `plan_code` varchar(64) NOT NULL DEFAULT '',\n  `update_time` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,\n  PRIMARY KEY (`id`),\n  UNIQUE KEY `uk_plan` ((nullif(`plan_code`,_utf8mb4'')))\n) ENGINE=InnoDB AUTO_INCREMENT=3 DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci ROW_FORMAT=DYNAMIC COMMENT='保真'";
        let cols = vec![
            "id".to_string(),
            "plan_code".to_string(),
            "update_time".to_string(),
        ];
        let mut setup = open_stream_dst(
            &config,
            None,
            &db,
            "copy",
            "replace",
            true,
            false,
            false,
            false,
            &cols,
            &[],
            false,
            "",
            &ConnType::Mysql,
            "source",
            Some(raw),
            Some(&source_mode),
        )
        .await
        .unwrap()
        .unwrap();
        stream_finish(&mut setup, false, false).await.unwrap();
        drop(setup);
        let row = sqlx::query(&format!("SHOW CREATE TABLE `{db}`.`copy`"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        let actual: String = row.try_get(1).unwrap();
        assert_eq!(actual, raw.replacen("`source`", "`copy`", 1));
        create_mysql_verified(
            &mut conn,
            &mysql_apply_ddl(raw, "source", &format!("`{db}`.`source`")).unwrap(),
            &format!("`{db}`.`source`"),
            "source",
        )
        .await
        .unwrap();
        sqlx::query("SET SESSION sql_mode=CONCAT(@@SESSION.sql_mode, ',NO_AUTO_VALUE_ON_ZERO')")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!("INSERT INTO `{db}`.`source` VALUES (0,'零值','2026-01-02 03:04:05'),(2,'002','2026-01-03 04:05:06')"))
            .execute(&mut conn).await.unwrap();
        let mut setup = open_stream_dst(
            &config,
            None,
            &db,
            "copy",
            "append",
            false,
            false,
            false,
            true,
            &cols,
            &[],
            false,
            "",
            &ConnType::Mysql,
            "source",
            Some(raw),
            Some(&source_mode),
        )
        .await
        .unwrap()
        .unwrap();
        if let StreamDst::My(ref mut actual, _) = setup.dst {
            let enabled: i64 = sqlx::query_scalar("SELECT @@SESSION.foreign_key_checks")
                .fetch_one(actual)
                .await
                .unwrap();
            assert_eq!(enabled, 1);
        }
        use futures::{StreamExt, TryStreamExt};
        let select = format!("SELECT CAST(id AS CHAR CHARACTER SET utf8mb4),CAST(plan_code AS CHAR CHARACTER SET utf8mb4),CAST(update_time AS CHAR CHARACTER SET utf8mb4) FROM `{db}`.`source` ORDER BY id");
        let stream = sqlx::query(&select)
            .fetch(&mut conn)
            .map_ok(|r| mysql_row_to_strings(&r))
            .boxed();
        let result = drive_stream(
            stream,
            setup,
            &cols,
            "error",
            false,
            true,
            false,
            10,
            2,
            &|_, _, _| {},
            Instant::now(),
        )
        .await
        .unwrap();
        assert_eq!(result.migrated_rows, 2);
        let rows = sqlx::query(&format!(
            "SELECT id,plan_code,CAST(update_time AS CHAR) FROM `{db}`.`copy` ORDER BY id"
        ))
        .fetch_all(&mut conn)
        .await
        .unwrap();
        assert_eq!(rows[0].try_get::<u64, _>(0).unwrap(), 0);
        assert_eq!(rows[0].try_get::<String, _>(1).unwrap(), "零值");
        assert_eq!(rows[1].try_get::<String, _>(1).unwrap(), "002");
        assert_eq!(
            rows[1].try_get::<String, _>(2).unwrap(),
            "2026-01-03 04:05:06"
        );
        sqlx::query(&format!("CREATE TABLE `{db}`.`old` (id int PRIMARY KEY)"))
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!("INSERT INTO `{db}`.`old` VALUES (42)"))
            .execute(&mut conn)
            .await
            .unwrap();
        let old_q = mysql_qualified(&db, "old");
        let old_raw = mysql_read_ddl(&mut conn, &old_q).await.unwrap();
        let metadata = sqlx::query("SELECT CAST(COLUMN_NAME AS CHAR CHARACTER SET utf8mb4),CAST(COLUMN_TYPE AS CHAR CHARACTER SET utf8mb4) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME='old' ORDER BY ORDINAL_POSITION")
            .bind(&db).fetch_all(&mut conn).await.unwrap();
        assert_eq!(metadata.len(), 1);
        assert_eq!(metadata[0].try_get::<String, _>(0).unwrap(), "id");
        assert_eq!(metadata[0].try_get::<String, _>(1).unwrap(), "int");
        let opposite_mode = if source_mode
            .split(',')
            .any(|mode| mode == "NO_BACKSLASH_ESCAPES")
        {
            source_mode
                .split(',')
                .filter(|mode| *mode != "NO_BACKSLASH_ESCAPES")
                .collect::<Vec<_>>()
                .join(",")
        } else {
            format!("{source_mode},NO_BACKSLASH_ESCAPES")
        };
        let source_mode_before: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        sqlx::query("SET SESSION sql_mode=?")
            .bind(&opposite_mode)
            .execute(&mut conn)
            .await
            .unwrap();
        let actual_opposite_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        let mode_specific_raw = mysql_read_ddl(&mut conn, &old_q).await.unwrap();
        sqlx::query("SET SESSION sql_mode=?")
            .bind(&source_mode_before)
            .execute(&mut conn)
            .await
            .unwrap();
        let stage_count_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME LIKE '__dbterm_stage_%'").bind(&db).fetch_one(&mut conn).await.unwrap();
        let mismatch = open_stream_dst(
            &config,
            None,
            &db,
            "old",
            "replace",
            true,
            false,
            false,
            true,
            &["id".into()],
            &[],
            false,
            "",
            &ConnType::Mysql,
            "old",
            Some(&mode_specific_raw),
            Some(&actual_opposite_mode),
        )
        .await;
        assert!(
            mismatch.is_err(),
            "incompatible source SQL mode must refuse before staging"
        );
        let stage_count_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME LIKE '__dbterm_stage_%'").bind(&db).fetch_one(&mut conn).await.unwrap();
        assert_eq!(stage_count_before, stage_count_after);
        assert!(open_stream_dst(
            &config,
            None,
            &db,
            "old",
            "replace",
            true,
            false,
            false,
            true,
            &["id".into()],
            &[],
            false,
            "",
            &ConnType::Mysql,
            "old",
            Some(&old_raw),
            None
        )
        .await
        .is_err());
        assert_eq!(mysql_read_ddl(&mut conn, &old_q).await.unwrap(), old_raw);
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT @@SESSION.sql_mode")
                .fetch_one(&mut conn)
                .await
                .unwrap(),
            source_mode_before
        );
        let id_cols = vec!["id".to_string()];
        let stage = open_stream_dst(
            &config,
            None,
            &db,
            "old",
            "replace",
            true,
            false,
            false,
            true,
            &id_cols,
            &[],
            false,
            "",
            &ConnType::Mysql,
            "old",
            Some(&old_raw),
            Some(&source_mode),
        )
        .await
        .unwrap()
        .unwrap();
        let old_count: i64 =
            sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {old_q} WHERE id=42"))
                .fetch_one(&mut conn)
                .await
                .unwrap();
        assert_eq!(
            old_count, 1,
            "old destination remains visible during staging"
        );
        let failed = futures::stream::iter(vec![
            Ok(vec![Some("1".into())]),
            Err(sqlx::Error::Protocol("injected read failure".into())),
        ])
        .boxed();
        assert!(drive_stream(
            failed,
            stage,
            &id_cols,
            "error",
            false,
            true,
            false,
            1,
            2,
            &|_, _, _| {},
            Instant::now()
        )
        .await
        .is_err());
        let old_count: i64 =
            sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {old_q} WHERE id=42"))
                .fetch_one(&mut conn)
                .await
                .unwrap();
        assert_eq!(old_count, 1);
        let data_only = open_stream_dst(
            &config,
            None,
            &db,
            "old",
            "truncate",
            false,
            true,
            false,
            true,
            &id_cols,
            &[],
            false,
            "",
            &ConnType::Mysql,
            "old",
            Some(&old_raw),
            Some(&source_mode),
        )
        .await
        .unwrap()
        .unwrap();
        let failure = futures::stream::iter(vec![
            Ok(vec![Some("9".into())]),
            Err(sqlx::Error::Protocol("injected after DELETE".into())),
        ])
        .boxed();
        assert!(drive_stream(
            failure,
            data_only,
            &id_cols,
            "error",
            false,
            true,
            false,
            1,
            2,
            &|_, _, _| {},
            Instant::now()
        )
        .await
        .is_err());
        let preserved: i32 = sqlx::query_scalar(&format!("SELECT id FROM {old_q}"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(preserved, 42, "DELETE and INSERT must rollback together");
        let mut tampered = open_stream_dst(
            &config,
            None,
            &db,
            "old",
            "replace",
            true,
            false,
            false,
            true,
            &id_cols,
            &[],
            false,
            "",
            &ConnType::Mysql,
            "old",
            Some(&old_raw),
            Some(&source_mode),
        )
        .await
        .unwrap()
        .unwrap();
        stream_write_chunk(
            &mut tampered,
            &id_cols,
            "error",
            false,
            false,
            &[vec![Some("7".into())]],
        )
        .await
        .unwrap();
        let mut expected = TransferDigest::default();
        expected.add(&[Some("7".into())]);
        tampered.publication.as_mut().unwrap().content = Some((id_cols.clone(), expected));
        if let StreamDst::My(ref mut actual, _) = tampered.dst {
            sqlx::Executor::execute(&mut *actual, sqlx::raw_sql("COMMIT"))
                .await
                .unwrap();
        }
        sqlx::query(&format!("UPDATE {} SET id=8", tampered.dst_q))
            .execute(&mut conn)
            .await
            .unwrap();
        let err = stream_finish(&mut tampered, false, false)
            .await
            .unwrap_err();
        assert!(err.contains("内容指纹不一致"), "{err}");
        let old_count: i64 =
            sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {old_q} WHERE id=42"))
                .fetch_one(&mut conn)
                .await
                .unwrap();
        assert_eq!(old_count, 1, "same-count stage tampering must not publish");
        let stage = open_stream_dst(
            &config,
            None,
            &db,
            "old",
            "replace",
            true,
            false,
            false,
            true,
            &id_cols,
            &[],
            false,
            "",
            &ConnType::Mysql,
            "old",
            Some(&old_raw),
            Some(&source_mode),
        )
        .await
        .unwrap()
        .unwrap();
        let backup = stage
            .publication
            .as_ref()
            .unwrap()
            .backup_q
            .clone()
            .unwrap();
        let success = futures::stream::iter(vec![Ok(vec![Some("7".into())])]).boxed();
        let result = drive_stream(
            success,
            stage,
            &id_cols,
            "error",
            false,
            true,
            false,
            1,
            1,
            &|_, _, _| {},
            Instant::now(),
        )
        .await
        .unwrap();
        assert!(result.errors[0].contains(&backup));
        let actual: i32 = sqlx::query_scalar(&format!("SELECT id FROM {old_q}"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(actual, 7);
        let old: i32 = sqlx::query_scalar(&format!("SELECT id FROM {backup}"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(old, 42);
        sqlx::query(&format!("DROP TABLE {old_q}"))
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!("RENAME TABLE {backup} TO {old_q}"))
            .execute(&mut conn)
            .await
            .unwrap();
        let bad = raw.replace("utf8mb4_0900_ai_ci", "utf8mb4_nonexistent_ci");
        assert!(open_stream_dst(
            &config,
            None,
            &db,
            "old",
            "replace",
            true,
            false,
            false,
            false,
            &cols,
            &[],
            false,
            "",
            &ConnType::Mysql,
            "source",
            Some(&bad),
            Some(&source_mode)
        )
        .await
        .is_err());
        let count: i64 =
            sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{db}`.`old` WHERE id=42"))
                .fetch_one(&mut conn)
                .await
                .unwrap();
        assert_eq!(count, 1);
        sqlx::query(&format!("CREATE TABLE `{db}`.`dependent` (id int PRIMARY KEY, FOREIGN KEY (id) REFERENCES `{db}`.`old`(id) ON DELETE CASCADE)"))
            .execute(&mut conn).await.unwrap();
        sqlx::query(&format!("INSERT INTO `{db}`.`dependent` VALUES (42)"))
            .execute(&mut conn)
            .await
            .unwrap();
        let error = open_stream_dst(
            &config,
            None,
            &db,
            "old",
            "truncate",
            false,
            true,
            false,
            true,
            &cols,
            &[],
            false,
            "",
            &ConnType::Mysql,
            "source",
            None,
            Some(&source_mode),
        )
        .await
        .err()
        .expect("must reject cascading clear");
        assert!(error.contains("外键引用"), "{error}");
        let count: i64 = sqlx::query_scalar(&format!(
            "SELECT COUNT(*) FROM `{db}`.`dependent` WHERE id=42"
        ))
        .fetch_one(&mut conn)
        .await
        .unwrap();
        assert_eq!(count, 1);
        sqlx::query(&format!("DROP DATABASE `{db}`"))
            .execute(&mut conn)
            .await
            .unwrap();
    }
}

#[cfg(test)]
#[path = "publication_disconnect_tests.rs"]
mod publication_disconnect_tests;

#[cfg(test)]
mod publication_acceptance_tests {
    use super::*;
    #[tokio::test]
    #[ignore = "requires explicitly disposable local MySQL DBTERM_TEST_MYSQL_PORT"]
    async fn real_mysql_delete_commit_disconnect_checks_complete_batch_and_unknown_receipt() {
        super::super::query::commit_disconnect_tests::assert_mysql_batch_commit_faults(
            false,
            |config, db| async move {
                delete_rows_for_test(
                    config,
                    &db,
                    "t",
                    &["id".into()],
                    &[vec![Some("1".into())], vec![Some("2".into())]],
                    DeleteBaseline {
                        columns: vec!["id".into(), "v".into()],
                        rows: vec![
                            vec![Some("1".into()), Some("a".into())],
                            vec![Some("2".into()), Some("b".into())],
                        ],
                    },
                )
                .await
            },
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "requires explicitly selected disposable local MySQL: DBTERM_TEST_MYSQL_PORT"]
    async fn real_mysql_publish_rejects_stage_charset_and_concurrent_target_ddl_changes() {
        let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT")
            .expect("disposable port required")
            .parse()
            .unwrap();
        let config: ConnConfig = serde_json::from_value(serde_json::json!({
            "id":"publication-acceptance","name":"disposable","type":"mysql",
            "host":"127.0.0.1","port":port,"username":"root","useSsl":false,"createdAt":0,"updatedAt":0
        })).unwrap();
        let (mut conn, _) = mysql_connect(&config, None).await.unwrap();
        let db = format!("dbterm_publish_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE DATABASE `{db}` DEFAULT CHARSET=latin1"))
            .execute(&mut conn)
            .await
            .unwrap();
        let source = mysql_qualified(&db, "source");
        let target = mysql_qualified(&db, "target");
        sqlx::query(&format!("CREATE TABLE {source} (id int PRIMARY KEY, v varchar(24) NOT NULL) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci")).execute(&mut conn).await.unwrap();
        sqlx::query(&format!("CREATE TABLE {target} LIKE {source}"))
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!("INSERT INTO {target} VALUES (42,'preserve')"))
            .execute(&mut conn)
            .await
            .unwrap();
        let raw = mysql_read_ddl(&mut conn, &source).await.unwrap();
        let original = mysql_read_ddl(&mut conn, &target).await.unwrap();
        let mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        for alter_stage in [true, false] {
            let mut setup = open_stream_dst(
                &config,
                None,
                &db,
                "target",
                "replace",
                true,
                false,
                false,
                false,
                &[],
                &[],
                false,
                "",
                &ConnType::Mysql,
                "source",
                Some(&raw),
                Some(&mode),
            )
            .await
            .unwrap()
            .unwrap();
            let backup = setup
                .publication
                .as_ref()
                .unwrap()
                .backup_q
                .clone()
                .unwrap();
            let changed_target = if alter_stage {
                sqlx::query(&format!("ALTER TABLE {} MODIFY COLUMN v varchar(24) CHARACTER SET latin1 COLLATE latin1_bin NOT NULL", setup.dst_q)).execute(&mut conn).await.unwrap();
                original.clone()
            } else {
                sqlx::query(&format!(
                    "ALTER TABLE {target} ADD COLUMN concurrent_note int NOT NULL DEFAULT 7"
                ))
                .execute(&mut conn)
                .await
                .unwrap();
                mysql_read_ddl(&mut conn, &target).await.unwrap()
            };
            let error = stream_finish(&mut setup, false, false).await.unwrap_err();
            assert!(
                error.contains(if alter_stage {
                    "结构校验失败"
                } else {
                    "目标结构发生变化"
                }),
                "{error}"
            );
            assert_eq!(
                mysql_read_ddl(&mut conn, &target).await.unwrap(),
                changed_target,
                "failed publication must not rewrite the destination"
            );
            let value: String = sqlx::query_scalar(&format!("SELECT v FROM {target} WHERE id=42"))
                .fetch_one(&mut conn)
                .await
                .unwrap();
            assert_eq!(value, "preserve");
            assert!(
                mysql_read_ddl(&mut conn, &backup).await.is_err(),
                "publication failure must not rename original into backup"
            );
            assert_eq!(
                mysql_read_ddl(&mut conn, &source).await.unwrap(),
                raw,
                "source definition must remain unchanged"
            );
            drop(setup);
        }
        let mut setup = open_stream_dst(
            &config,
            None,
            &db,
            "target",
            "replace",
            true,
            false,
            false,
            false,
            &[],
            &[],
            false,
            "",
            &ConnType::Mysql,
            "source",
            Some(&raw),
            Some(&mode),
        )
        .await
        .unwrap()
        .unwrap();
        let stage = setup.dst_q.clone();
        let backup = setup
            .publication
            .as_ref()
            .unwrap()
            .backup_q
            .clone()
            .unwrap();
        sqlx::query(&format!("INSERT INTO {stage} VALUES (7,'replacement')"))
            .execute(&mut conn)
            .await
            .unwrap();
        stream_finish(&mut setup, false, false).await.unwrap();
        let published: String = sqlx::query_scalar(&format!("SELECT v FROM {target} WHERE id=7"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(published, "replacement");
        let preserved: String = sqlx::query_scalar(&format!("SELECT v FROM {backup} WHERE id=42"))
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(preserved, "preserve");
        sqlx::query(&format!("DROP DATABASE `{db}`"))
            .execute(&mut conn)
            .await
            .unwrap();
    }
}

/// 建立流式写入目标；None 表示跳过已存在的目标表。
#[allow(clippy::too_many_arguments)]
async fn open_stream_dst(
    dst_config: &ConnConfig,
    dst_pwd: Option<&str>,
    dst_schema: &str,
    dst_table: &str,
    strategy: &str,
    do_structure: bool,
    clear_before_insert: bool,
    disable_fk: bool,
    use_tx: bool,
    col_names: &[String],
    col_types: &[String],
    can_like: bool,
    src_like_q: &str,
    src_type: &ConnType,
    src_table: &str,
    native_ddl: Option<&str>,
    source_sql_mode: Option<&str>,
) -> Result<Option<DstSetup>, String> {
    match dst_config.conn_type {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
            db_migration::strategies::mysql::open_stream_target(
                dst_config,
                dst_pwd,
                dst_schema,
                dst_table,
                strategy,
                do_structure,
                clear_before_insert,
                use_tx,
                col_names,
                col_types,
                native_ddl,
                source_sql_mode,
                src_table,
            )
            .await
        }

        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => {
            db_migration::strategies::postgres::open_stream_target(
                dst_config,
                dst_pwd,
                dst_schema,
                dst_table,
                strategy,
                do_structure,
                clear_before_insert,
                use_tx,
                col_names,
                col_types,
                can_like,
                src_like_q,
            )
            .await
        }
        ConnType::Sqlite => {
            db_migration::strategies::sqlite::open_stream_target(
                dst_config,
                dst_schema,
                dst_table,
                strategy,
                do_structure,
                clear_before_insert,
                disable_fk,
                use_tx,
                col_names,
                col_types,
                can_like,
                src_like_q,
                src_type,
            )
            .await
        }
        _ => Err("目标连接类型不支持流式迁移".into()),
    }
}

/// 写入一个数据块，返回 (成功行数, 失败行数)
async fn stream_write_chunk(
    setup: &mut DstSetup,
    col_names: &[String],
    conflict: &str,
    skip_errors: bool,
    use_transaction: bool,
    chunk: &[Vec<Option<String>>],
) -> Result<(u64, u64), String> {
    let dst = setup.dst_q.clone();
    let pg_pk = setup.pg_pk.clone();
    match &mut setup.dst {
        StreamDst::My(conn, _) => {
            db_migration::strategies::mysql::write_stream_chunk(
                conn,
                &dst,
                col_names,
                &setup.mysql_numeric_columns,
                conflict,
                skip_errors,
                chunk,
            )
            .await
        }
        StreamDst::Pg(conn, _) => {
            db_migration::strategies::postgres::write_stream_chunk(
                conn,
                &dst,
                &pg_pk,
                col_names,
                conflict,
                skip_errors,
                setup.requires_row_writes,
                use_transaction,
                chunk,
            )
            .await
        }
        StreamDst::Lite(conn) => {
            db_migration::strategies::sqlite::write_stream_chunk(
                conn,
                &dst,
                col_names,
                conflict,
                skip_errors,
                setup.requires_row_writes,
                chunk,
            )
            .await
        }
    }
}

/// Order-independent SHA-256 multiset fingerprint. Includes NULL and byte lengths.
#[derive(Default, Debug, PartialEq)]
pub(super) struct TransferDigest {
    pub(super) rows: u64,
    pub(super) sum: [u64; 4],
}
impl TransferDigest {
    pub(super) fn add(&mut self, row: &[Option<String>]) {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update((row.len() as u64).to_le_bytes());
        for cell in row {
            match cell {
                None => hash.update([0]),
                Some(s) => {
                    hash.update([1]);
                    hash.update((s.len() as u64).to_le_bytes());
                    hash.update(s.as_bytes());
                }
            }
        }
        let digest = hash.finalize();
        for (i, bytes) in digest.chunks_exact(8).enumerate() {
            self.sum[i] = self.sum[i].wrapping_add(u64::from_le_bytes(bytes.try_into().unwrap()));
        }
        self.rows += 1;
    }
}

async fn mysql_verify_staged_content(
    setup: &mut DstSetup,
    columns: &[String],
    expected: &TransferDigest,
) -> Result<(), String> {
    if let StreamDst::My(conn, _) = &mut setup.dst {
        mysql_verify_content(conn, &setup.dst_q, columns, expected).await?;
    }
    Ok(())
}

async fn mysql_verify_content(
    conn: &mut sqlx::mysql::MySqlConnection,
    target: &str,
    columns: &[String],
    expected: &TransferDigest,
) -> Result<(), String> {
    mysql_publication::mysql_verify_content(conn, target, columns, expected).await
}

/// Hash protocol bytes, not String casts: copies retain BLOB, BIT, float and zero dates.
async fn mysql_raw_content_digest(
    conn: &mut sqlx::mysql::MySqlConnection,
    table: &str,
    columns: &[String],
) -> Result<TransferDigest, String> {
    mysql_publication::mysql_raw_content_digest(conn, table, columns).await
}

fn mysql_qualified(schema: &str, table: &str) -> String {
    db_migration::strategies::mysql::qualified(schema, table)
}

fn pg_commit_outcome_unknown(error: &str) -> bool {
    db_migration::strategies::postgres::commit_outcome_unknown(error)
}

async fn mysql_read_ddl(
    conn: &mut sqlx::mysql::MySqlConnection,
    table: &str,
) -> Result<String, String> {
    mysql_publication::mysql_read_ddl(conn, table).await
}

async fn mysql_validate_live_table(
    conn: &mut sqlx::mysql::MySqlConnection,
    schema: &str,
    table: &str,
    require_innodb: bool,
    reject_incoming_fk: bool,
) -> Result<(), String> {
    mysql_publication::mysql_validate_live_table(
        conn,
        schema,
        table,
        require_innodb,
        reject_incoming_fk,
    )
    .await
}

async fn mysql_publish(
    conn: &mut sqlx::mysql::MySqlConnection,
    stage_q: &str,
    publish: &mysql_publication::MySqlPublication,
) -> Result<(), String> {
    mysql_publication::mysql_publish(conn, stage_q, publish).await
}

async fn stream_finish(setup: &mut DstSetup, use_tx: bool, disable_fk: bool) -> Result<(), String> {
    match &mut setup.dst {
        StreamDst::My(_, _) => {
            db_migration::strategies::mysql::finish_stream_target(setup, use_tx, disable_fk)
                .await?;
        }
        StreamDst::Pg(conn, _) => {
            db_migration::strategies::postgres::finish_stream_target(conn, use_tx).await?;
        }
        StreamDst::Lite(conn) => {
            db_migration::strategies::sqlite::finish_stream_target(conn, use_tx, disable_fk)
                .await?;
        }
    }
    Ok(())
}

async fn stream_rollback(setup: &mut DstSetup, use_tx: bool, disable_fk: bool) {
    match &mut setup.dst {
        StreamDst::My(_, _) => {
            db_migration::strategies::mysql::rollback_stream_target(setup, use_tx, disable_fk)
                .await;
        }
        StreamDst::Pg(conn, _) => {
            db_migration::strategies::postgres::rollback_stream_target(conn, use_tx).await;
        }
        StreamDst::Lite(conn) => {
            db_migration::strategies::sqlite::rollback_stream_target(conn, use_tx, disable_fk)
                .await;
        }
    }
}

async fn stream_abort_before_publish(
    setup: &mut DstSetup,
    use_tx: bool,
    disable_fk: bool,
    error: String,
) -> String {
    if matches!(&setup.dst, StreamDst::My(_, _)) {
        return db_migration::strategies::mysql::abort_stream_target_before_publish(
            setup, use_tx, disable_fk, error,
        )
        .await;
    }
    stream_rollback(setup, use_tx, disable_fk).await;
    error
}

/// 驱动一个行流：缓冲到分批阈值后写入，内存与表大小无关
#[allow(clippy::too_many_arguments)]
async fn drive_stream(
    mut stream: futures::stream::BoxStream<'_, Result<Vec<Option<String>>, sqlx::Error>>,
    mut setup: DstSetup,
    col_names: &[String],
    conflict: &str,
    skip_errors: bool,
    use_tx: bool,
    disable_fk: bool,
    batch_usize: usize,
    total_est: u64,
    emit: &(dyn Fn(&str, u64, u64) + Send + Sync),
    start: Instant,
) -> Result<MigrateResult, String> {
    use futures::TryStreamExt;
    let n_cols = col_names.len().max(1);
    let max_rows = ((65535 / n_cols).max(1)).min(batch_usize.max(1));
    let mut buf: Vec<Vec<Option<String>>> = Vec::with_capacity(max_rows);
    // 行数限制不足以限制 LONGTEXT 批次；达到字节阈值就提前写出。
    const MAX_BATCH_BYTES: usize = 8 * 1024 * 1024;
    let mut buffered_bytes = 0usize;
    let mut expected_content = TransferDigest::default();
    let (mut migrated, mut failed) = (0u64, 0u64);
    let errors: Vec<String> = setup
        .publication
        .as_ref()
        .and_then(|p| p.backup_q.as_ref())
        .map(|b| {
            vec![format!(
                "旧目标完整保留为备份 {b}；确认业务数据后再手动清理"
            )]
        })
        .unwrap_or_default();
    let mut read_err: Option<String> = None;
    let mut done = false;
    while !done {
        match stream.try_next().await {
            Ok(Some(row)) => {
                expected_content.add(&row);
                buffered_bytes = buffered_bytes.saturating_add(
                    row.iter()
                        .map(|v| {
                            std::mem::size_of::<Option<String>>()
                                + v.as_ref().map_or(0, String::len)
                        })
                        .sum::<usize>(),
                );
                buf.push(row);
            }
            Ok(None) => done = true,
            Err(e) => {
                read_err = Some(format!("读取源数据失败: {e}"));
                break;
            }
        }
        if buf.len() >= max_rows || buffered_bytes >= MAX_BATCH_BYTES || (done && !buf.is_empty()) {
            match stream_write_chunk(&mut setup, col_names, conflict, skip_errors, use_tx, &buf)
                .await
            {
                Ok((ok, bad)) => {
                    migrated += ok;
                    failed += bad;
                }
                Err(e) => {
                    drop(stream);
                    return Err(
                        stream_abort_before_publish(&mut setup, use_tx, disable_fk, e).await,
                    );
                }
            }
            buf.clear();
            buffered_bytes = 0;
            emit("migrating", total_est.max(migrated + failed), migrated);
        }
    }
    drop(stream);
    if let Some(e) = read_err {
        return Err(stream_abort_before_publish(&mut setup, use_tx, disable_fk, e).await);
    }
    if setup.verify_all_rows {
        let verified = mysql_verify_staged_content(&mut setup, col_names, &expected_content).await;
        if let Err(e) = verified {
            return Err(stream_abort_before_publish(&mut setup, use_tx, disable_fk, e).await);
        }
    }
    if let Some(p) = &mut setup.publication {
        p.content = Some((col_names.to_vec(), expected_content));
    }
    stream_finish(&mut setup, use_tx, disable_fk).await?;
    let total = migrated + failed;
    emit("done", total, migrated);
    Ok(MigrateResult {
        total_rows: total,
        migrated_rows: migrated,
        skipped_rows: 0,
        failed_rows: failed,
        elapsed_ms: start.elapsed().as_millis() as u64,
        errors,
    })
}

// ── 12. db_logical_backup ─────────────────────────────────────────────────────
// G1 优化：流式写文件（BufWriter）+ 每 1000 行发一次进度事件 + 取消支持

#[tauri::command]
pub async fn db_logical_backup(
    id: String,
    schema: String,
    ss_schema: Option<String>,
    tables: Vec<String>,
    // 额外导出的对象（仅 MySQL 系；视图/函数/存储过程导出的是结构）
    views: Option<Vec<String>>,
    funcs: Option<Vec<String>>,
    procs: Option<Vec<String>>,
    // MariaDB 原生序列（10.3+）；非 MariaDB 忽略
    seqs: Option<Vec<String>>,
    path: String,
    // 导出内容："structure" 仅结构 / "data" 仅数据 / 其他(both) 结构+数据
    content: Option<String>,
    // 实例级导出：为 true 时在文件头写入 CREATE DATABASE IF NOT EXISTS + USE，
    // 让每个 .sql 都能单独还原（仅 MySQL 系；单库 BackupPanel 传 None/false 即老行为）
    create_db: Option<bool>,
    task_id: Option<String>,
    app_handle: tauri::AppHandle,
    cancel_map: State<'_, crate::commands::db_export::ExportCancelMap>,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
) -> Result<BackupResult, String> {
    use std::sync::Arc;

    if !schema.is_empty() {
        validate_ident(&schema)?;
    }
    for table in &tables {
        validate_ident(table)?;
    }
    validate_path(&path)?;

    let cancel = db_logical_backup::BackupCancel::new(Arc::clone(&cancel_map), task_id.clone())?;
    let with_structure = content.as_deref() != Some("data");
    let with_data = content.as_deref() != Some("structure");
    let (config, password) = load_conn(&id, &storage).await?;
    let table_list = tables.clone();
    let total_tables = table_list.len() as u64;
    let destination_path = path;
    let mut staged = super::db_export::StagedExport::new(&destination_path)?;
    let progress = db_logical_backup::BackupProgress {
        app_handle: &app_handle,
        task_id: task_id.as_deref(),
        total_tables,
    };
    let stats = db_logical_backup::run(db_logical_backup::BackupRequest {
        id: &id,
        schema: &schema,
        ss_schema: ss_schema.as_deref(),
        tables: &table_list,
        views: views.as_deref(),
        funcs: funcs.as_deref(),
        procs: procs.as_deref(),
        seqs: seqs.as_deref(),
        path: &staged.path,
        with_structure,
        with_data,
        create_db,
        config: &config,
        password: password.as_deref(),
        ss_pool: &ss_pool,
        cancel: &cancel,
        progress: &progress,
    })
    .await?;
    staged.commit()?;
    if stats.cleanup_before_file_size {
        cancel.cleanup();
    }
    let file_size = std::fs::metadata(&destination_path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if !stats.cleanup_before_file_size {
        cancel.cleanup();
    }
    Ok(BackupResult {
        tables_done: stats.tables_done,
        total_rows: stats.total_rows,
        file_size,
    })
}

// ── 13. db_process_list ───────────────────────────────────────────────────────

// ── 14. db_kill_process ───────────────────────────────────────────────────────

// PG5.1 — pg_terminate_backend（强制断开，需强确认在前端完成）

// ── 14b. db_cancel_query：按取消令牌主动终止正在运行的查询 ────────────────────
// 取消令牌通过 execute_query.cancelToken 单独传入，不写进 SQL 文本，避免在
// SHOW FULL PROCESSLIST.Info / pg_stat_activity.query 中泄露内部标记。
#[tauri::command]
pub async fn db_cancel_query(
    id: String,
    token: String,
    storage: State<'_, StorageState>,
) -> Result<bool, String> {
    // 令牌仅允许字母数字，杜绝借 LIKE/拼接注入
    if token.is_empty() || !token.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("无效的取消令牌".into());
    }
    let _ = storage;
    Ok(crate::commands::query::cancel_abort_for(&token, &id))
}

// ── 15. db_table_sizes (F2 容量统计) ─────────────────────────────────────────

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableSizeEntry {
    pub table_name: String,
    pub table_rows: u64,
    pub data_bytes: u64,
    pub index_bytes: u64,
    pub total_bytes: u64,
}

// ── 16. db_show_variables (F5 变量/状态) ──────────────────────────────────────

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VarEntry {
    pub name: String,
    pub value: String,
}

// ── 17. db_instance_info (R10 实例信息) ───────────────────────────────────────

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceInfo {
    pub version: String,
    pub version_full: String,
    pub uptime_secs: u64,
    pub charset: String,
    pub timezone: String,
    pub max_conn: u64,
    pub curr_conn: u64,
    pub db_size_bytes: u64,
}

// ── 18. db_create_database / db_drop_database (R1 库管理) ────────────────────

// ── 19. db_explain (E3 EXPLAIN 执行计划) ──────────────────────────────────────

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainRow {
    pub id: Option<String>,
    pub select_type: Option<String>,
    pub table: Option<String>,
    pub partitions: Option<String>,
    pub access_type: Option<String>,
    pub possible_keys: Option<String>,
    pub key: Option<String>,
    pub key_len: Option<String>,
    pub r#ref: Option<String>,
    pub rows: Option<String>,
    pub filtered: Option<String>,
    pub extra: Option<String>,
    pub is_danger: bool, // ALL/index/filesort/temporary
}

// ── 20. db_slow_queries (F3 慢查询) ───────────────────────────────────────────

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlowQueryEntry {
    pub query: String,
    pub exec_count: u64,
    pub total_time_ms: f64,
    pub avg_time_ms: f64,
    pub max_time_ms: f64,
    pub rows_sent: u64,
    pub rows_examined: u64,
    // PG5.2 — shared buffer hit rate (None for non-PG)
    pub shared_blks_hit: Option<u64>,
    pub shared_blks_read: Option<u64>,
}

// ── 21. db_list_users (F4 用户权限只读) ──────────────────────────────────────

/// 读 MySQL 行的字符串列：mysql.user 的 User/plugin 等列常为 utf8mb3 字符集，
/// sqlx 的 try_get::<String> 可能解不出 → 回退按字节读再 UTF-8 转换，避免显示成空。

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserEntry {
    pub name: String,
    pub host: String,
    pub auth_plugin: String,
    pub password_expired: bool,
    pub account_locked: bool,
    pub super_priv: bool,
    pub grants: Vec<String>,
}

/// 无 mysql.user 读取权限时（托管/共享实例常见，错误 1142）的降级：
/// 仅返回当前登录账号——`SELECT CURRENT_USER()` 与 `SHOW GRANTS`（针对自身）始终可用。

// ── 22. db_health_check (H4 一键健康巡检) ────────────────────────────────────

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct HealthItem {
    pub category: String,
    pub name: String,
    pub status: String, // "ok" | "warn" | "error"
    pub detail: String,
    pub suggestion: String,
}

// ── 23. db_drop_routine (R3 删除存储过程/函数) ───────────────────────────────

// ── 23. db_call_procedure (R3 执行存储过程) ──────────────────────────────────

#[derive(serde::Deserialize)]
#[allow(dead_code)]
pub struct ProcParam {
    pub name: String,
    pub value: String,
}

// ── 25. db_verify_migration (Q6 迁移后校验) ──────────────────────────────────

#[cfg(test)]
mod migration_verification_tests {
    #[tokio::test]
    async fn admin_sql_tls_unknown_mode_fails_before_network() {
        let mut config: crate::models::ConnConfig = serde_json::from_value(serde_json::json!({"id":"admin-tls","name":"test","type":"mysql","host":"127.0.0.1","port":1,"useSsl":false,"extraJson":"{\"sslMode\":\"typo\"}","createdAt":0,"updatedAt":0})).unwrap();
        let error = match super::mysql_connect(&config, None).await {
            Ok(_) => panic!("unexpected connection"),
            Err(e) => e,
        };
        assert!(error.contains("TLS 模式"), "{error}");
        config.conn_type = crate::models::ConnType::Postgres;
        let error = match super::pg_connect(&config, None).await {
            Ok(_) => panic!("unexpected connection"),
            Err(e) => e,
        };
        assert!(error.contains("TLS 模式"), "{error}");
    }
    #[tokio::test]
    #[ignore = "requires isolated MySQL at DBTERM_TEST_MYSQL_URL"]
    async fn real_mysql_migration_verification_detects_equal_count_different_content() {
        use sqlx::{Connection, Executor};
        let url = std::env::var("DBTERM_TEST_MYSQL_URL").unwrap();
        let options: sqlx::mysql::MySqlConnectOptions = url.parse().unwrap();
        let mut conn = sqlx::mysql::MySqlConnection::connect(&url).await.unwrap();
        let db = format!("dbterm_verify_{}", uuid::Uuid::new_v4().simple());
        conn.execute(format!("CREATE DATABASE `{db}`").as_str())
            .await
            .unwrap();
        conn.execute(format!("USE `{db}`").as_str()).await.unwrap();
        conn.execute("CREATE TABLE a(id INT PRIMARY KEY, value VARBINARY(8), computed INT AS (id+1) STORED, hidden INT INVISIBLE) ENGINE=InnoDB; CREATE TABLE b LIKE a; INSERT INTO a(id,value,hidden) VALUES(1,0x00ff,7); INSERT INTO b(id,value,hidden) VALUES(1,0x00ff,8)").await.unwrap();
        let config: crate::models::ConnConfig = serde_json::from_value(serde_json::json!({"id":"verify","name":"test","type":"mysql","host":options.get_host(),"port":options.get_port(),"username":options.get_username(),"database":db,"useSsl":false,"createdAt":0,"updatedAt":0})).unwrap();
        let password = std::env::var("DBTERM_TEST_MYSQL_PASSWORD").ok();
        let result = super::db_migration::verification::verify_mysql_pair(
            &config,
            password.as_deref(),
            &db,
            "a",
            &config,
            password.as_deref(),
            &db,
            "b",
        )
        .await
        .unwrap();
        assert!(result.count_match);
        assert_eq!(result.structure_match, Some(true));
        assert_eq!(result.content_match, Some(false));
        conn.execute("UPDATE b SET hidden=7").await.unwrap();
        let result = super::db_migration::verification::verify_mysql_pair(
            &config,
            password.as_deref(),
            &db,
            "a",
            &config,
            password.as_deref(),
            &db,
            "b",
        )
        .await
        .unwrap();
        assert_eq!(result.content_match, Some(true));
        conn.execute("ALTER TABLE b ADD COLUMN extra INT")
            .await
            .unwrap();
        let result = super::db_migration::verification::verify_mysql_pair(
            &config,
            password.as_deref(),
            &db,
            "a",
            &config,
            password.as_deref(),
            &db,
            "b",
        )
        .await
        .unwrap();
        assert_eq!(result.structure_match, Some(false));
        conn.execute("CREATE TABLE ts_a(id INT PRIMARY KEY, instant TIMESTAMP(6)) ENGINE=InnoDB; CREATE TABLE ts_b LIKE ts_a; SET time_zone='+00:00'; INSERT INTO ts_a VALUES(1,'2026-11-14 10:20:30.123456'); INSERT INTO ts_b SELECT * FROM ts_a").await.unwrap();
        let mut source_tz = sqlx::mysql::MySqlConnection::connect(&url).await.unwrap();
        let mut target_tz = sqlx::mysql::MySqlConnection::connect(&url).await.unwrap();
        source_tz.execute("SET time_zone='+08:00'").await.unwrap();
        target_tz.execute("SET time_zone='-05:00'").await.unwrap();
        super::db_migration::verification::begin_mysql_snapshot(&mut source_tz)
            .await
            .unwrap();
        super::db_migration::verification::begin_mysql_snapshot(&mut target_tz)
            .await
            .unwrap();
        let source_zone: String = sqlx::query_scalar("SELECT @@SESSION.time_zone")
            .fetch_one(&mut source_tz)
            .await
            .unwrap();
        let target_zone: String = sqlx::query_scalar("SELECT @@SESSION.time_zone")
            .fetch_one(&mut target_tz)
            .await
            .unwrap();
        assert_eq!(source_zone, "+00:00");
        assert_eq!(target_zone, "+00:00");
        let columns = vec!["id".into(), "instant".into()];
        let source_digest = super::mysql_raw_content_digest(
            &mut source_tz,
            &super::mysql_qualified(&db, "ts_a"),
            &columns,
        )
        .await
        .unwrap();
        let target_digest = super::mysql_raw_content_digest(
            &mut target_tz,
            &super::mysql_qualified(&db, "ts_b"),
            &columns,
        )
        .await
        .unwrap();
        assert_eq!(source_digest, target_digest);
        source_tz.execute("ROLLBACK").await.unwrap();
        target_tz.execute("ROLLBACK").await.unwrap();
        conn.execute(format!("DROP DATABASE `{db}`").as_str())
            .await
            .unwrap();
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyTableResult {
    pub table: String,
    pub src_count: i64,
    pub dst_count: i64,
    pub count_match: bool,
    pub content_checked: Option<bool>,
    pub content_match: Option<bool>,
    pub structure_match: Option<bool>,
    pub snapshot_boundary: Option<String>,
    pub error: Option<String>,
}

#[tauri::command]
pub async fn db_verify_migration(
    src_id: String,
    src_schema: String,
    dst_id: String,
    dst_schema: String,
    tables: Vec<String>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, super::driver::DriverRegistry>,
) -> Result<Vec<VerifyTableResult>, String> {
    let (src_cfg, src_pwd) = load_conn(&src_id, &storage).await?;
    let (dst_cfg, dst_pwd) = load_conn(&dst_id, &storage).await?;

    let mut results: Vec<VerifyTableResult> = Vec::new();

    for table in &tables {
        let result = verify_one_table(
            &src_cfg,
            src_pwd.as_deref(),
            &src_schema,
            &dst_cfg,
            dst_pwd.as_deref(),
            &dst_schema,
            table,
            &duck_pool,
            &registry,
        )
        .await;
        results.push(result);
    }

    Ok(results)
}

async fn verify_one_table(
    src_cfg: &ConnConfig,
    src_pwd: Option<&str>,
    src_schema: &str,
    dst_cfg: &ConnConfig,
    dst_pwd: Option<&str>,
    dst_schema: &str,
    table: &str,
    duck_pool: &DuckPool,
    registry: &super::driver::DriverRegistry,
) -> VerifyTableResult {
    if matches!(
        db_migration::verification::strategy_for_pair(&src_cfg.conn_type, &dst_cfg.conn_type),
        db_migration::verification::VerificationStrategy::MysqlSnapshot { .. }
    ) {
        return match db_migration::verification::verify_mysql_pair(
            src_cfg, src_pwd, src_schema, table, dst_cfg, dst_pwd, dst_schema, table,
        )
        .await
        {
            Ok(result) => result,
            Err(error) => VerifyTableResult {
                table: table.into(),
                src_count: -1,
                dst_count: -1,
                count_match: false,
                content_checked: Some(false),
                content_match: None,
                structure_match: None,
                snapshot_boundary: None,
                error: Some(error),
            },
        };
    }
    // Count from source
    let src_count =
        match get_table_count(src_cfg, src_pwd, src_schema, table, duck_pool, registry).await {
            Ok(n) => n,
            Err(e) => {
                return VerifyTableResult {
                    table: table.to_string(),
                    src_count: -1,
                    dst_count: -1,
                    count_match: false,
                    content_checked: Some(false),
                    content_match: None,
                    structure_match: None,
                    snapshot_boundary: None,
                    error: Some(format!("源库计数失败: {e}")),
                }
            }
        };

    // Count from dest
    let dst_count =
        match get_table_count(dst_cfg, dst_pwd, dst_schema, table, duck_pool, registry).await {
            Ok(n) => n,
            Err(e) => {
                return VerifyTableResult {
                    table: table.to_string(),
                    src_count,
                    dst_count: -1,
                    count_match: false,
                    content_checked: Some(false),
                    content_match: None,
                    structure_match: None,
                    snapshot_boundary: None,
                    error: Some(format!("目标库计数失败: {e}")),
                }
            }
        };

    let count_match = src_count == dst_count;

    VerifyTableResult {
        table: table.to_string(),
        src_count,
        dst_count,
        count_match,
        content_checked: Some(false),
        content_match: None,
        structure_match: None,
        snapshot_boundary: None,
        error: Some("仅完成行数比较；未执行内容校验，不能据此确认数据一致".into()),
    }
}

#[path = "db_extra/table_count/mod.rs"]
mod table_count;

async fn get_table_count(
    cfg: &ConnConfig,
    pwd: Option<&str>,
    schema: &str,
    table: &str,
    duck_pool: &DuckPool,
    registry: &super::driver::DriverRegistry,
) -> Result<i64, String> {
    table_count::get_table_count(cfg, pwd, schema, table, duck_pool, registry).await
}

// ══════════════════════════════════════════════════════════════════════════════
// H2 — 主从复制状态
// ══════════════════════════════════════════════════════════════════════════════

#[derive(serde::Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ReplicationStatus {
    pub is_replica: bool,
    pub replica_running: bool,
    pub source_host: String,
    pub source_port: u16,
    pub replica_io_state: String,
    pub lag_seconds: Option<f64>,
    pub binlog_file: String,
    pub binlog_pos: u64,
    pub error_msg: String,
    /// For PG: streaming replication
    pub sent_lsn: String,
    pub replay_lsn: String,
}

// ══════════════════════════════════════════════════════════════════════════════
// G4 — 备份完整性校验（逐表行数对比）
// ══════════════════════════════════════════════════════════════════════════════

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupIntegrityItem {
    pub table: String,
    pub db_count: i64,
    pub backup_count: i64,
    pub match_ok: bool,
    pub error: Option<String>,
}

// ══════════════════════════════════════════════════════════════════════════════
// L3 — 序列/自增管理
// ══════════════════════════════════════════════════════════════════════════════

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SequenceInfo {
    pub table_name: String,
    pub column_name: String,
    pub current_value: i64,
    pub seq_name: Option<String>, // PG only
}

// ══════════════════════════════════════════════════════════════════════════════
// R4 — 分区表管理
// ══════════════════════════════════════════════════════════════════════════════

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartitionInfo {
    pub name: String,
    pub method: String,
    pub expression: String,
    pub description: String,
    pub row_count: i64,
    pub data_length_mb: f64,
    pub created_time: String,
}

// ══════════════════════════════════════════════════════════════════════════════
// I4 — 用户权限管理（写操作：建用户/授权/回收/改密）
// ══════════════════════════════════════════════════════════════════════════════

/// 用户名/主机名安全校验（不允许特殊字符）
fn validate_username(s: &str) -> Result<(), String> {
    if s.is_empty() || s.len() > 64 {
        return Err("用户名长度必须在 1-64 字符之间".into());
    }
    if s.chars()
        .any(|c| c == '\'' || c == '"' || c == '\\' || c == '\0')
    {
        return Err("用户名包含非法字符".into());
    }
    Ok(())
}

fn validate_host(s: &str) -> Result<(), String> {
    if s.is_empty() || s.len() > 60 {
        return Err("主机名长度必须在 1-60 字符之间".into());
    }
    if s.chars()
        .any(|c| c == '\'' || c == '"' || c == '\\' || c == '\0')
    {
        return Err("主机名包含非法字符".into());
    }
    Ok(())
}

// GRANT / REVOKE take effect immediately; FLUSH would add an unrelated RELOAD requirement.

#[cfg(test)]
#[path = "mysql_privilege_tests.rs"]
mod mysql_privilege_tests;

/// 锁定 / 解锁账号：MySQL 系 ALTER USER ... ACCOUNT LOCK/UNLOCK；PG 系 ALTER ROLE ... NOLOGIN/LOGIN

// ══════════════════════════════════════════════════════════════════════════════
// Q4 — 增量迁移（按主键/时间列只迁新增数据）
// ══════════════════════════════════════════════════════════════════════════════

#[tauri::command]
pub async fn db_incremental_migrate(
    src_id: String,
    src_schema: String,
    src_table: String,
    dst_id: String,
    dst_schema: String,
    dst_table: String,
    pk_col: String,
    last_value: String,
    batch_size: u64,
    app: tauri::AppHandle,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
    ss_pool: State<'_, SsPool>,
) -> Result<serde_json::Value, String> {
    validate_ident(&pk_col)?;
    if batch_size == 0 || batch_size > 10_000 {
        return Err("batch_size 必须在 1-10000 之间".into());
    }
    validate_ident(&src_table)?;
    validate_ident(&dst_table)?;
    if !src_schema.is_empty() {
        validate_ident(&src_schema)?;
    }
    if !dst_schema.is_empty() {
        validate_ident(&dst_schema)?;
    }
    // 同主迁移使用一致性快照、严格类型前置检查和单事务。原实现把整数
    // 解码成 NULL 并 INSERT IGNORE，既丢值又将冲突行计入迁移成功。
    let src_conn_type = storage
        .lock()
        .unwrap()
        .load()?
        .into_iter()
        .find(|config| config.id == src_id)
        .map(|config| config.conn_type)
        .ok_or_else(|| format!("连接不存在: {src_id}"))?;
    let where_clause =
        db_migration::incremental::where_clause(&src_conn_type, &pk_col, &last_value);
    let result = db_migrate_table(
        src_id,
        src_schema,
        src_table,
        dst_id,
        dst_schema,
        dst_table,
        "append".into(),
        batch_size,
        Some(MigrateOptions {
            content: Some("data".into()),
            use_transaction: Some(true),
            where_clause,
            ..Default::default()
        }),
        app.clone(),
        storage,
        duck_pool,
        registry,
        ss_pool,
    )
    .await?;
    let _ = app.emit(
        "incremental_migrate_progress",
        serde_json::json!({ "rows": result.migrated_rows, "batchRows": result.migrated_rows }),
    );
    Ok(serde_json::json!({ "rowsMigrated": result.migrated_rows }))
}

// ══════════════════════════════════════════════════════════════════════════════
// M2 — 数据字典导出
// ══════════════════════════════════════════════════════════════════════════════

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictTable {
    pub name: String,
    pub comment: String,
    pub columns: Vec<DictColumn>,
    pub indexes: Vec<DictIndex>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictColumn {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub key_type: String,
    pub default_val: String,
    pub extra: String,
    pub comment: String,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictIndex {
    pub name: String,
    pub columns: String,
    pub unique: bool,
    pub index_type: String,
}

const PG_DICTIONARY_INDEX_SQL: &str = "SELECT i.relname, array_to_string(array_agg(pg_get_indexdef(i.oid, ia.ord::int, true) ORDER BY ia.ord), ', '), \
                                      ix.indisunique, am.amname \
                               FROM pg_index ix \
                               JOIN pg_class t ON t.oid = ix.indrelid \
                               JOIN pg_class i ON i.oid = ix.indexrelid \
                               JOIN pg_am am ON am.oid = i.relam \
                               JOIN pg_namespace n ON n.oid = t.relnamespace \
                               CROSS JOIN LATERAL unnest(ix.indkey) WITH ORDINALITY AS ia(attnum, ord) \
                               WHERE t.relname = $1 AND n.nspname = $2 \
                               GROUP BY i.oid, i.relname, ix.indisunique, am.amname ORDER BY i.relname";

#[cfg(test)]
mod dictionary_index_tests {
    #[tokio::test]
    #[ignore = "requires isolated DBTERM_DRAFT_PG_URL"]
    async fn postgres_dictionary_keeps_expression_and_mixed_indexes() {
        use sqlx::{Connection, Row};
        let url = std::env::var("DBTERM_DRAFT_PG_URL").unwrap();
        let mut db = sqlx::PgConnection::connect(&url).await.unwrap();
        let schema = format!("dictionary_{}", uuid::Uuid::new_v4().simple());
        sqlx::raw_sql(&format!("CREATE SCHEMA {schema}; CREATE TABLE {schema}.items(id integer, name text); CREATE INDEX expr_only ON {schema}.items(lower(name)); CREATE INDEX mixed ON {schema}.items(id, (upper(name)))")).execute(&mut db).await.unwrap();
        let result = sqlx::query(super::PG_DICTIONARY_INDEX_SQL)
            .bind("items")
            .bind(&schema)
            .fetch_all(&mut db)
            .await;
        sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
            .execute(&mut db)
            .await
            .unwrap();
        let rows = result.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get::<String, _>(0), "expr_only");
        assert!(rows[0].get::<String, _>(1).contains("lower(name)"));
        assert!(rows[1].get::<String, _>(1).contains("upper(name)"));
        assert!(rows[1].get::<String, _>(1).starts_with("id, "));
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// H1 — 实例仪表盘：周期性指标采样
// ──────────────────────────────────────────────────────────────────────────────

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceMetrics {
    pub queries: u64,
    pub connections: u64,
    pub threads_running: u64,
    pub uptime_s: u64,
    pub buf_pool_hit: f64, // 0.0‥1.0, MySQL only; PG returns -1
    pub db_type: String,
}

// ──────────────────────────────────────────────────────────────────────────────
// M1 — ER 关系图数据：表 / 列 / 外键
// ──────────────────────────────────────────────────────────────────────────────

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErColumn {
    pub name: String,
    pub data_type: String,
    pub is_pk: bool,
    pub is_nullable: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErTable {
    pub name: String,
    pub columns: Vec<ErColumn>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErFk {
    pub from_table: String,
    pub from_col: String,
    pub to_table: String,
    pub to_col: String,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErData {
    pub tables: Vec<ErTable>,
    pub fks: Vec<ErFk>,
}

// ──────────────────────────────────────────────────────────────────────────────
// J4 — 数据全文检索（参数化 LIKE，绝不拼字符串值到 SQL）
// ──────────────────────────────────────────────────────────────────────────────

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub table_name: String,
    pub column_name: String,
    pub row_preview: Vec<String>,
}

#[cfg(test)]
mod copy_publication_atomicity_tests {
    use super::*;
    #[tokio::test]
    #[ignore = "requires disposable MySQL DBTERM_TEST_MYSQL_PORT"]
    async fn real_mysql_copy_is_invisible_until_complete_and_preserves_raw_ddl() {
        let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let config: ConnConfig = serde_json::from_value(serde_json::json!({
            "id":"copy-disposable", "name":"test", "type":"mysql", "host":"127.0.0.1", "port":port,
            "username":"root", "useSsl":false,"createdAt":0,"updatedAt":0
        }))
        .unwrap();
        let db = format!("dbterm_copy_{}", uuid::Uuid::new_v4().simple());
        let (mut conn, _) = mysql_connect(&config, None).await.unwrap();
        sqlx::query(&format!(
            "CREATE DATABASE {} DEFAULT CHARSET=latin1",
            q_mysql(&db)
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        let raw = include_str!("fixtures/mc_pos_settlement_company.sql").trim_end();
        let source_name = "mc_pos_settlement_company";
        let source = mysql_qualified(&db, source_name);
        sqlx::query(&mysql_apply_ddl(raw, source_name, &source).unwrap())
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!(
            "INSERT INTO {source} (plan_code,plan_name) VALUES ('A','方案'),('B','')"
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        let current_raw = mysql_read_ddl(&mut conn, &source).await.unwrap();
        for with_data in [false, true] {
            let dest_name = if with_data {
                "full_copy"
            } else {
                "structure_copy"
            };
            let dest = mysql_qualified(&db, dest_name);
            let db_for_check = db.clone();
            let host_config = config.clone();
            let checked = std::sync::atomic::AtomicBool::new(false);
            let before = |stage: &str| {
                checked.store(true, std::sync::atomic::Ordering::SeqCst);
                assert_ne!(
                    stage, dest,
                    "copy must write private stage, never final table"
                );
                let host_config = host_config.clone();
                let db_for_check = db_for_check.clone();
                let dest_name = dest_name.to_string();
                std::thread::spawn(move || {
                    tokio::runtime::Runtime::new().unwrap().block_on(async move {
                        let (mut c, _) = mysql_connect(&host_config, None).await.unwrap();
                        let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?")
                            .bind(db_for_check).bind(dest_name).fetch_one(&mut c).await.unwrap();
                        assert_eq!(exists, 0, "final destination must not be visible before publication");
                    });
                }).join().unwrap();
            };
            mysql_copy_table_atomic(
                &config,
                None,
                &db,
                source_name,
                dest_name,
                with_data,
                &before,
            )
            .await
            .unwrap();
            assert!(
                checked.load(std::sync::atomic::Ordering::SeqCst),
                "publication checkpoint must be exercised"
            );
            let after = mysql_read_ddl(&mut conn, &dest).await.unwrap();
            assert_eq!(
                mysql_apply_ddl(&after, dest_name, "same").unwrap(),
                mysql_apply_ddl(&current_raw, source_name, "same").unwrap()
            );
            let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {dest}"))
                .fetch_one(&mut conn)
                .await
                .unwrap();
            assert_eq!(n, if with_data { 2 } else { 0 });
            assert!(mysql_copy_table_atomic(
                &config,
                None,
                &db,
                source_name,
                dest_name,
                true,
                &|_| {}
            )
            .await
            .is_err());
            let n_after: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {dest}"))
                .fetch_one(&mut conn)
                .await
                .unwrap();
            assert_eq!(n_after, n, "existing destination must be untouched");
        }
        let typed = mysql_qualified(&db, "typed_source");
        sqlx::query(&format!("CREATE TABLE {typed} (id int PRIMARY KEY, payload varbinary(16), amount double, flag bit(9), empty_value blob, invisible_value varchar(8) INVISIBLE, instant timestamp(6), derived int GENERATED ALWAYS AS (id+1) STORED) ENGINE=InnoDB"))
            .execute(&mut conn).await.unwrap();
        sqlx::query("SET time_zone = '+08:00'")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(&format!("INSERT INTO {typed} (id,payload,amount,flag,empty_value,invisible_value,instant) VALUES (1,X'ff00',1.25,b'100000001',X'','hidden','2026-11-14 12:34:56.123456'),(2,NULL,-2.5,b'000000001',NULL,'two',NULL)"))
            .execute(&mut conn).await.unwrap();
        sqlx::query("SET time_zone = '+00:00'")
            .execute(&mut conn)
            .await
            .unwrap();
        mysql_copy_table_atomic(
            &config,
            None,
            &db,
            "typed_source",
            "typed_copy",
            true,
            &|_| {},
        )
        .await
        .unwrap();
        let cols = [
            "id",
            "payload",
            "amount",
            "flag",
            "empty_value",
            "invisible_value",
            "instant",
            "derived",
        ]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
        assert_eq!(
            mysql_raw_content_digest(&mut conn, &typed, &cols)
                .await
                .unwrap(),
            mysql_raw_content_digest(&mut conn, &mysql_qualified(&db, "typed_copy"), &cols)
                .await
                .unwrap()
        );
        let config_for_tamper = config.clone();
        let tamper = |stage: &str| {
            let stage = stage.to_string();
            let config_for_tamper = config_for_tamper.clone();
            std::thread::spawn(move || {
                tokio::runtime::Runtime::new()
                    .unwrap()
                    .block_on(async move {
                        let (mut c, _) = mysql_connect(&config_for_tamper, None).await.unwrap();
                        sqlx::query(&format!("UPDATE {stage} SET plan_name='tampered'"))
                            .execute(&mut c)
                            .await
                            .unwrap();
                    })
            })
            .join()
            .unwrap();
        };
        let error = mysql_copy_table_atomic(
            &config,
            None,
            &db,
            source_name,
            "tampered_copy",
            true,
            &tamper,
        )
        .await
        .unwrap_err();
        assert!(error.contains("内容"), "{error}");
        let absent: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME='tampered_copy'")
            .bind(&db).fetch_one(&mut conn).await.unwrap();
        assert_eq!(absent, 0, "tampered stage must not publish");
        sqlx::query(&format!("DROP DATABASE {}", q_mysql(&db)))
            .execute(&mut conn)
            .await
            .unwrap();
    }
}

#[cfg(test)]
mod connection_policy_audit_tests {
    use super::*;
    #[test]
    fn credential_store_failure_never_becomes_empty_authentication() {
        let cfg = DbConnCfg {
            ssh_auth_type: "password".into(),
            ..Default::default()
        };
        assert!(cfg
            .tunnel_password_with("r20", |_| Err("sensitive backend failure".into()))
            .is_err());
    }
    #[test]
    fn irrelevant_agent_credentials_are_not_read() {
        for kind in ["agent", "none"] {
            let cfg = DbConnCfg {
                ssh_auth_type: kind.into(),
                ..Default::default()
            };
            assert!(cfg
                .tunnel_password_with("r20", |_| panic!("unused credential lookup"))
                .unwrap()
                .is_empty());
        }
    }
    fn fixture(raw: &str) -> ConnConfig {
        serde_json::from_value(serde_json::json!({"id":"r20-fixture","name":"fixture","type":"mysql","host":"127.0.0.1","port":1,"useSsl":false,"extraJson":raw,"createdAt":0,"updatedAt":0})).unwrap()
    }
    #[tokio::test]
    async fn malformed_tunnel_policy_never_becomes_direct_connection() {
        for raw in [
            r#"{"sshTunnel":true,"sshPort":"bad"}"#,
            r#"{"sshTunnel":true,"sshPassword":42}"#,
        ] {
            let c = fixture(raw);
            let mysql = mysql_connect(&c, None)
                .await
                .err()
                .expect("malformed MySQL policy accepted");
            assert!(
                mysql.contains("配置格式错误"),
                "must reject before networking: {mysql}"
            );
            let pg = pg_connect(&c, None)
                .await
                .err()
                .expect("malformed pg_connect policy accepted");
            assert!(
                pg.contains("配置格式错误"),
                "must reject before networking: {pg}"
            );
        }
    }
    #[test]
    fn malformed_policy_objects_reject_without_losing_valid_defaults() {
        for raw in ["[]", "null", "{", r#"{"sshTunnel":"true"}"#] {
            assert!(DbConnCfg::from_config(&fixture(raw)).is_err());
        }
        for raw in ["", "  ", "{}"] {
            assert!(DbConnCfg::from_config(&fixture(raw)).is_ok());
        }
    }
}

#[cfg(test)]
#[path = "sqlite_extra_performance_tests.rs"]
mod sqlite_extra_performance_tests;
