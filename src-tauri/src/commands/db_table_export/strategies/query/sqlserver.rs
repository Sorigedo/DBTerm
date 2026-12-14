use crate::{commands::sqlserver::SsPool, models::ConnConfig};

pub(super) async fn run_query<F>(
    id: &str,
    config: &ConnConfig,
    select_sql: &str,
    ss_pool: &SsPool,
    on_row: &mut F,
) -> Result<Vec<String>, String>
where
    F: FnMut(Vec<String>, Vec<Option<String>>, Option<Vec<String>>) -> Result<(), String>,
{
    let result = crate::commands::sqlserver::dispatch_ss_query(id, config, select_sql, ss_pool)
        .await
        .map_err(|e| format!("SQL Server 查询失败: {e}"))?;
    let columns = result.columns;
    for row in result.rows {
        on_row(columns.clone(), row, None)?;
    }
    Ok(columns)
}
