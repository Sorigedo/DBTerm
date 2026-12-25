use std::time::Instant;

use crate::{
    commands::query::pg_connect,
    models::{ConnConfig, QueryResult},
};
use sqlparser::dialect::PostgreSqlDialect;

use super::{FinishOutcome, TxConn};

pub(super) fn validate_manual_tx_sql(sql: &str) -> Result<(), String> {
    super::validate_with_dialect(sql, &PostgreSqlDialect {}, false)
}

pub(super) async fn begin(
    config: &ConnConfig,
    password: Option<&str>,
    database: Option<&str>,
    preamble: &[String],
    read_only: bool,
) -> Result<(TxConn, Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>), String> {
    if !preamble.is_empty() {
        return Err("当前数据库不支持事务前置语句".to_string());
    }
    let (mut conn, tunnel) = pg_connect(config, password).await?;
    if let Some(schema) = database.filter(|s| !s.is_empty()) {
        let safe_schema = schema.replace('"', "\"\"");
        sqlx::query(&format!("SET search_path TO \"{safe_schema}\""))
            .execute(&mut conn)
            .await
            .map_err(|e| format!("切换 schema 失败: {e}"))?;
    }
    let begin = if read_only {
        "BEGIN READ ONLY"
    } else {
        "BEGIN"
    };
    sqlx::query(begin)
        .execute(&mut conn)
        .await
        .map_err(|e| format!("BEGIN 失败: {e}"))?;
    Ok((TxConn::Pg(conn), tunnel))
}

pub(in crate::commands::db_tx) async fn execute(
    conn: &mut sqlx::postgres::PgConnection,
    sql: &str,
) -> Result<QueryResult, String> {
    execute_inner(conn, sql, None).await
}

pub(super) async fn execute_with_sink(
    conn: &mut sqlx::postgres::PgConnection,
    sql: &str,
    rows_sink: &mut crate::commands::query::QueryRowSink,
) -> Result<QueryResult, String> {
    execute_inner(conn, sql, Some(rows_sink)).await
}

async fn execute_inner(
    conn: &mut sqlx::postgres::PgConnection,
    sql: &str,
    mut rows_sink: Option<&mut crate::commands::query::QueryRowSink>,
) -> Result<QueryResult, String> {
    let tagged = super::tag(sql);
    let started = Instant::now();
    if !crate::commands::query::is_query_stmt(sql) {
        let affected = sqlx::query(&tagged)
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
        sqlx::query(&tagged).fetch(&mut *conn),
        crate::commands::query::pg_cell,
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
    Ok(QueryResult {
        columns,
        rows,
        rows_affected: 0,
        execution_time_ms: started.elapsed().as_millis() as u64,
        truncated: false,
        is_select: true,
    })
}

pub(in crate::commands::db_tx) async fn finish(
    conn: &mut sqlx::postgres::PgConnection,
    commit: bool,
) -> Result<FinishOutcome, String> {
    if commit {
        if let Err(error) = sqlx::query("SELECT 1").execute(&mut *conn).await {
            if error
                .as_database_error()
                .and_then(|e| e.code())
                .is_some_and(|code| code == "25P02")
            {
                sqlx::query("ROLLBACK")
                    .execute(&mut *conn)
                    .await
                    .map_err(|e| format!("失败事务回滚未确认: {e}"))?;
                return Ok(FinishOutcome::RolledBack);
            }
            return Err(error.to_string());
        }
    }
    sqlx::query(if commit { "COMMIT" } else { "ROLLBACK" })
        .execute(conn)
        .await
        .map_err(|e| e.to_string())?;
    Ok(FinishOutcome::Finished)
}
