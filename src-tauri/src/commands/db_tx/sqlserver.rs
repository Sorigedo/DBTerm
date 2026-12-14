use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;

use crate::{
    commands::sqlserver::{get_entry, query_on_entry, SsEntry, SsPool},
    models::{ConnConfig, QueryResult},
};
use sqlparser::{ast::Statement, dialect::MsSqlDialect};

use super::{FinishOutcome, TxConn};

pub(super) fn validate_manual_tx_sql(sql: &str) -> Result<(), String> {
    let statement = super::parse_single_statement(sql, &MsSqlDialect {})?;
    super::reject_transaction_boundary(&statement)?;
    // EXEC/EXECUTE can run dynamic SQL or a procedure that changes transaction state.
    if matches!(statement, Statement::Execute { .. }) {
        return super::reject_implicit_commit_statement(&statement);
    }
    super::reject_implicit_commit_statement(&statement)
}

pub(super) async fn begin(
    id: &str,
    config: &ConnConfig,
    password: Option<&str>,
    preamble: &[String],
) -> Result<(TxConn, Option<Arc<crate::db_tunnel::DbTunnel>>), String> {
    if !preamble.is_empty() {
        return Err("当前数据库不支持事务前置语句".to_string());
    }
    let dedicated_pool: SsPool = Arc::new(AsyncMutex::new(std::collections::HashMap::new()));
    let entry = get_entry(id, &dedicated_pool, config, password).await?;
    query_on_entry(&entry, "BEGIN TRANSACTION")
        .await
        .map_err(|e| format!("BEGIN TRANSACTION 失败: {e}"))?;
    Ok((TxConn::SqlServer(entry), None))
}

pub(super) async fn execute(
    entry: &Arc<AsyncMutex<SsEntry>>,
    sql: &str,
) -> Result<QueryResult, String> {
    query_on_entry(entry, sql).await
}

pub(super) async fn finish(
    entry: &Arc<AsyncMutex<SsEntry>>,
    commit: bool,
) -> Result<FinishOutcome, String> {
    query_on_entry(
        entry,
        &format!("{} TRANSACTION", if commit { "COMMIT" } else { "ROLLBACK" }),
    )
    .await?;
    Ok(FinishOutcome::Finished)
}
