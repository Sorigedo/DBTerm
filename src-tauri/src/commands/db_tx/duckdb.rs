use std::{collections::HashMap, sync::Arc};

use tokio::sync::Mutex as AsyncMutex;

use crate::{
    commands::duckdb::{
        self, execute_retained, get_duck_lib_path_pub, get_or_open_pub, DuckConnState, DuckPool,
    },
    models::{ConnConfig, QueryResult},
};
use sqlparser::dialect::DuckDbDialect;

use super::{DriverRegistry, FinishOutcome, TxConn};

pub(super) fn validate_manual_tx_sql(sql: &str) -> Result<(), String> {
    super::validate_with_dialect(sql, &DuckDbDialect {}, false)
}

pub(super) async fn begin(
    id: &str,
    config: &ConnConfig,
    preamble: &[String],
    selected_schema: Option<String>,
    registry: &DriverRegistry,
) -> Result<(TxConn, Option<Arc<crate::db_tunnel::DbTunnel>>), String> {
    if !preamble.is_empty() {
        return Err("当前数据库不支持事务前置语句".to_string());
    }
    let lib_path = get_duck_lib_path_pub(registry).await?;
    let dedicated: DuckPool = Arc::new(AsyncMutex::new(HashMap::new()));
    let handle = get_or_open_pub(id, config, &dedicated, &lib_path).await?;
    if let Some(catalog) = selected_schema {
        duckdb::select_retained_catalog(Arc::clone(&handle), catalog).await?;
    }
    execute_retained(Arc::clone(&handle), "BEGIN".into(), None)
        .await
        .map_err(|e| format!("BEGIN 失败: {e}"))?;
    Ok((TxConn::Duckdb(handle), None))
}

pub(super) async fn execute(
    handle: Arc<AsyncMutex<DuckConnState>>,
    sql: String,
) -> Result<QueryResult, String> {
    execute_retained(handle, sql, None).await
}

pub(super) async fn execute_with_sink(
    handle: Arc<AsyncMutex<DuckConnState>>,
    sql: String,
    rows_sink: &mut crate::commands::query::QueryRowSink,
) -> Result<QueryResult, String> {
    duckdb::execute_retained_with_sink(handle, sql, None, rows_sink).await
}

pub(super) async fn finish(
    handle: Arc<AsyncMutex<DuckConnState>>,
    commit: bool,
) -> Result<FinishOutcome, String> {
    execute_retained(
        handle,
        if commit { "COMMIT" } else { "ROLLBACK" }.into(),
        None,
    )
    .await?;
    Ok(FinishOutcome::Finished)
}
