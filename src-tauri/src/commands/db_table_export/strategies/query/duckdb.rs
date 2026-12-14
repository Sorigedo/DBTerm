use crate::{
    commands::{driver::DriverRegistry, duckdb::DuckPool},
    models::ConnConfig,
};

pub(super) async fn run_query<F>(
    id: &str,
    config: &ConnConfig,
    select_sql: &str,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
    on_row: &mut F,
) -> Result<Vec<String>, String>
where
    F: FnMut(Vec<String>, Vec<Option<String>>, Option<Vec<String>>) -> Result<(), String>,
{
    let result =
        crate::commands::duckdb::dispatch_duck_query(id, config, select_sql, duck_pool, registry)
            .await
            .map_err(|e| format!("DuckDB 查询失败: {e}"))?;
    let columns = result.columns;
    for row in result.rows {
        on_row(columns.clone(), row, None)?;
    }
    Ok(columns)
}
