use crate::{commands::driver::DriverRegistry, models::ConnConfig};

pub(super) async fn run_query<F>(
    config: &ConnConfig,
    password: Option<&str>,
    select_sql: &str,
    registry: &DriverRegistry,
    on_row: &mut F,
) -> Result<Vec<String>, String>
where
    F: FnMut(Vec<String>, Vec<Option<String>>, Option<Vec<String>>) -> Result<(), String>,
{
    let result = crate::commands::oracle::execute_query_impl(
        config.clone(),
        select_sql.to_string(),
        password.map(str::to_string),
        registry,
    )
    .await
    .map_err(|e| format!("Oracle 查询失败: {e}"))?;
    let columns = result.columns;
    for row in result.rows {
        on_row(columns.clone(), row, None)?;
    }
    Ok(columns)
}
