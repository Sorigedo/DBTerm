use crate::models::ConnConfig;

pub(super) async fn run_query<F>(
    config: &ConnConfig,
    password: Option<&str>,
    select_sql: &str,
    on_row: &mut F,
) -> Result<Vec<String>, String>
where
    F: FnMut(Vec<String>, Vec<Option<String>>, Option<Vec<String>>) -> Result<(), String>,
{
    let result = crate::commands::clickhouse_tcp::query(config, password, select_sql)
        .await
        .map_err(|e| format!("ClickHouse 查询失败: {e}"))?;
    let columns = result.columns;
    for row in result.rows {
        on_row(columns.clone(), row, None)?;
    }
    Ok(columns)
}
