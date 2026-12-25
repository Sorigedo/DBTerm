use std::sync::Arc;
use std::time::Instant;

use crate::{
    commands::oracle::{
        oracle_begin_tx, oracle_commit_tx, oracle_exec_in_tx, oracle_rollback_tx, OracleTxPool,
    },
    models::{ConnConfig, QueryResult},
};
use sqlparser::dialect::GenericDialect;

use super::{DriverRegistry, FinishOutcome, TxConn};

pub(super) fn validate_manual_tx_sql(sql: &str) -> Result<(), String> {
    // Oracle DDL implicitly commits the current transaction.
    super::validate_with_dialect(sql, &GenericDialect {}, true)
}

pub(super) async fn begin(
    id: &str,
    config: ConnConfig,
    password: Option<String>,
    preamble: &[String],
    selected_schema: Option<String>,
    registry: &DriverRegistry,
    oracle_tx_pool: &OracleTxPool,
) -> Result<(TxConn, Option<Arc<crate::db_tunnel::DbTunnel>>), String> {
    if !preamble.is_empty() {
        return Err("当前数据库不支持事务前置语句".to_string());
    }
    oracle_begin_tx(
        id.to_string(),
        config,
        password,
        registry,
        oracle_tx_pool,
        selected_schema,
    )
    .await?;
    Ok((TxConn::Oracle(id.to_string()), None))
}

pub(super) async fn execute(
    conn_id: &str,
    sql: String,
    oracle_tx_pool: &OracleTxPool,
) -> Result<QueryResult, String> {
    oracle_exec_in_tx(conn_id, sql, oracle_tx_pool, Instant::now()).await
}

pub(super) async fn execute_with_sink(
    conn_id: &str,
    sql: String,
    oracle_tx_pool: &OracleTxPool,
    rows_sink: &mut crate::commands::query::QueryRowSink,
) -> Result<QueryResult, String> {
    crate::commands::oracle::oracle_exec_in_tx_with_sink(
        conn_id,
        sql,
        oracle_tx_pool,
        Instant::now(),
        rows_sink,
    )
    .await
}

pub(super) async fn finish(
    conn_id: &str,
    commit: bool,
    oracle_tx_pool: &OracleTxPool,
) -> Result<FinishOutcome, String> {
    if commit {
        oracle_commit_tx(conn_id, oracle_tx_pool).await?;
    } else {
        oracle_rollback_tx(conn_id, oracle_tx_pool).await?;
    }
    Ok(FinishOutcome::Finished)
}

pub(super) async fn rollback(conn_id: &str, oracle_tx_pool: &OracleTxPool) -> Result<(), String> {
    oracle_rollback_tx(conn_id, oracle_tx_pool).await
}
