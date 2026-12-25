use std::time::Instant;

use crate::{
    commands::query::mysql_connect,
    models::{ConnConfig, QueryResult},
};
use sqlparser::dialect::MySqlDialect;

use super::{FinishOutcome, TxConn};

pub(super) fn validate_manual_tx_sql(sql: &str) -> Result<(), String> {
    // These comments contain executable MySQL/MariaDB statements but generic parsers skip them.
    if sql.contains("/*!") || sql.contains("/*M!") {
        return Err("手动事务中不支持可执行版本注释；已拒绝执行，请先明确提交或回滚".into());
    }
    super::validate_with_dialect(sql, &MySqlDialect {}, true)
}

pub(super) async fn begin(
    config: &mut ConnConfig,
    password: Option<&str>,
    database: Option<&str>,
    preamble: &[String],
    read_only: bool,
) -> Result<(TxConn, Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>), String> {
    if let Some(db) = database.filter(|s| !s.is_empty()) {
        config.database = Some(db.to_string());
    }
    let (mut conn, tunnel) = mysql_connect(config, password).await?;
    if let Some(db) = config.database.as_deref().filter(|s| !s.is_empty()) {
        exec_text(&mut conn, &format!("USE `{}`", db.replace('`', "``")))
            .await
            .map_err(|error| format!("切换数据库失败: {error}"))?;
    }
    for stmt in preamble {
        let text = crate::commands::query::strip_leading_comments(stmt)
            .trim()
            .trim_end_matches(';')
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_uppercase();
        if !is_transaction_preamble(&text) {
            return Err("事务前置语句不在安全白名单中；仅支持 SET / USE / SELECT / 临时表 DDL / 指定临时审计表写入 / COMMIT / ROLLBACK".to_string());
        }
        exec_text(&mut conn, stmt)
            .await
            .map_err(|error| format!("事务前置语句失败: {error}"))?;
    }
    let begin = if read_only {
        "START TRANSACTION READ ONLY"
    } else {
        "BEGIN"
    };
    exec_text(&mut conn, begin)
        .await
        .map_err(|error| format!("BEGIN 失败: {error}"))?;
    Ok((TxConn::MySql(conn), tunnel))
}

pub(in crate::commands::db_tx) fn is_transaction_preamble(text: &str) -> bool {
    let normalized = text
        .trim()
        .trim_end_matches(';')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_uppercase();
    let text = normalized.as_str();
    let safe_cleanup = matches!(
        text,
        "COMMIT" | "COMMIT WORK" | "ROLLBACK" | "ROLLBACK WORK"
    );
    let safe_session_setup = text.starts_with("SET ") || text.starts_with("USE ");
    let safe_read = text.starts_with("SELECT ") || text == "SELECT";
    let temporary_table =
        text.starts_with("CREATE TEMPORARY TABLE ") || text.starts_with("DROP TEMPORARY TABLE ");
    let temporary_stage_insert = text.starts_with("INSERT INTO TMP_PAYMENT_HISTORY_EXPECTED ")
        || text.starts_with("INSERT INTO TMP_PAYMENT_HISTORY_EXPECTED(");
    safe_cleanup || safe_session_setup || safe_read || temporary_table || temporary_stage_insert
}

pub(super) async fn execute(
    conn: &mut sqlx::mysql::MySqlConnection,
    sql: &str,
) -> Result<QueryResult, String> {
    execute_inner(conn, sql, None).await
}

pub(super) async fn execute_with_sink(
    conn: &mut sqlx::mysql::MySqlConnection,
    sql: &str,
    rows_sink: &mut crate::commands::query::QueryRowSink,
) -> Result<QueryResult, String> {
    execute_inner(conn, sql, Some(rows_sink)).await
}

async fn execute_inner(
    conn: &mut sqlx::mysql::MySqlConnection,
    sql: &str,
    mut rows_sink: Option<&mut crate::commands::query::QueryRowSink>,
) -> Result<QueryResult, String> {
    let tagged = super::tag(sql);
    let started = Instant::now();
    if !crate::commands::query::is_query_stmt(sql) {
        let affected = if crate::commands::query::needs_text_protocol(sql) {
            use sqlx::Executor;
            conn.execute(sqlx::raw_sql(&tagged))
                .await
                .map(|r| r.rows_affected())
                .map_err(|e| e.to_string())?
        } else {
            sqlx::query(&tagged)
                .execute(&mut *conn)
                .await
                .map(|r| r.rows_affected())
                .map_err(|e| e.to_string())?
        };
        return Ok(QueryResult {
            columns: vec![],
            rows: vec![],
            rows_affected: affected,
            execution_time_ms: started.elapsed().as_millis() as u64,
            truncated: false,
            is_select: false,
        });
    }
    let rows_sent_before = rows_sink.as_deref().map_or(0, |sink| sink.rows_sent());
    let (mut columns, rows) = crate::commands::query::collect_query_rows_with_sink(
        sqlx::query(&tagged).fetch(&mut *conn),
        crate::commands::query::mysql_cell,
        rows_sink.as_deref_mut(),
    )
    .await?;
    if columns.is_empty() {
        use sqlx::{Column, Executor};
        columns = (&mut *conn)
            .describe(&tagged)
            .await
            .map(|d| d.columns().iter().map(|c| c.name().to_string()).collect())
            .unwrap_or_default();
    }
    let row_count = rows_sink.as_deref().map_or(rows.len() as u64, |sink| {
        sink.rows_sent().saturating_sub(rows_sent_before)
    });
    Ok(QueryResult {
        columns,
        rows,
        rows_affected: row_count,
        execution_time_ms: started.elapsed().as_millis() as u64,
        truncated: false,
        is_select: true,
    })
}

pub(super) async fn finish(
    conn: &mut sqlx::mysql::MySqlConnection,
    commit: bool,
) -> Result<FinishOutcome, String> {
    use sqlx::Executor;
    conn.execute(sqlx::raw_sql(if commit { "COMMIT" } else { "ROLLBACK" }))
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())?;
    Ok(FinishOutcome::Finished)
}

async fn exec_text(conn: &mut sqlx::mysql::MySqlConnection, sql: &str) -> Result<(), String> {
    use sqlx::Executor;
    conn.execute(sqlx::raw_sql(sql))
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}
