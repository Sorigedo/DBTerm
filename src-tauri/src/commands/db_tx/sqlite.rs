use std::str::FromStr;
use std::time::Instant;

use crate::{
    commands::query::sqlite_url,
    models::{ConnConfig, QueryResult},
};
use sqlparser::dialect::SQLiteDialect;

use super::{FinishOutcome, TxConn};

pub(super) fn validate_manual_tx_sql(sql: &str) -> Result<(), String> {
    super::validate_with_dialect(sql, &SQLiteDialect {}, false)
}

pub(super) async fn begin(
    config: &ConnConfig,
    preamble: &[String],
    read_only: bool,
) -> Result<(TxConn, Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>), String> {
    if !preamble.is_empty() {
        return Err("当前数据库不支持事务前置语句".to_string());
    }
    use sqlx::{
        sqlite::{SqliteConnectOptions, SqliteConnection},
        ConnectOptions, Connection,
    };
    let url = sqlite_url(config)?;
    let options = SqliteConnectOptions::from_str(&url)
        .map_err(|e| format!("SQLite URL 解析失败: {e}"))?
        .log_statements(log::LevelFilter::Off);
    let mut conn = SqliteConnection::connect_with(&options)
        .await
        .map_err(|e| format!("SQLite 连接失败: {e}"))?;
    if read_only {
        sqlx::query("PRAGMA query_only=ON")
            .execute(&mut conn)
            .await
            .map_err(|e| format!("设置只读失败: {e}"))?;
        sqlx::query("BEGIN")
            .execute(&mut conn)
            .await
            .map_err(|e| format!("BEGIN 失败: {e}"))?;
    } else {
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut conn)
            .await
            .map_err(|e| format!("BEGIN IMMEDIATE 失败: {e}"))?;
    }
    Ok((TxConn::Sqlite(conn), None))
}

pub(in crate::commands::db_tx) async fn execute(
    conn: &mut sqlx::sqlite::SqliteConnection,
    sql: &str,
) -> Result<QueryResult, String> {
    execute_inner(conn, sql, None).await
}

pub(super) async fn execute_with_sink(
    conn: &mut sqlx::sqlite::SqliteConnection,
    sql: &str,
    rows_sink: &mut crate::commands::query::QueryRowSink,
) -> Result<QueryResult, String> {
    execute_inner(conn, sql, Some(rows_sink)).await
}

async fn execute_inner(
    conn: &mut sqlx::sqlite::SqliteConnection,
    sql: &str,
    mut rows_sink: Option<&mut crate::commands::query::QueryRowSink>,
) -> Result<QueryResult, String> {
    let started = Instant::now();
    if !crate::commands::query::is_query_stmt(sql) {
        let affected = sqlx::query(sql)
            .execute(&mut *conn)
            .await
            .map(|r| r.rows_affected())
            .map_err(|e| e.to_string())?;
        return Ok(QueryResult {
            columns: vec![],
            rows: vec![],
            rows_affected: affected,
            execution_time_ms: started.elapsed().as_millis() as u64,
            truncated: false,
            is_select: false,
        });
    }
    let (mut columns, rows) = crate::commands::query::collect_query_rows_with_sink(
        sqlx::query(sql).fetch(&mut *conn),
        crate::commands::query::sqlite_cell,
        rows_sink.as_deref_mut(),
    )
    .await?;
    if columns.is_empty() {
        use sqlx::{Column, Executor};
        columns = (&mut *conn)
            .describe(sql)
            .await
            .map(|d| d.columns().iter().map(|c| c.name().to_string()).collect())
            .unwrap_or_default();
    }
    Ok(QueryResult {
        columns,
        rows,
        rows_affected: 0,
        execution_time_ms: started.elapsed().as_millis() as u64,
        truncated: false,
        is_select: true,
    })
}

pub(super) async fn finish(
    conn: &mut sqlx::sqlite::SqliteConnection,
    commit: bool,
) -> Result<FinishOutcome, String> {
    sqlx::query(if commit { "COMMIT" } else { "ROLLBACK" })
        .execute(conn)
        .await
        .map_err(|e| e.to_string())?;
    Ok(FinishOutcome::Finished)
}
