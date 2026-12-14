use super::*;

pub(super) async fn tables_meta(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<Vec<TableMetaInfo>, String> {
    use super::super::duckdb::{get_or_open_pub, run_query_sync_pub};
    let lib_path = super::super::duckdb::get_duck_lib_path_pub(registry).await?;
    let conn = get_or_open_pub(id, config, duck_pool, &lib_path).await?;
    let (catalog_name, schema_name) = schema.split_once('\u{1f}')
        .map(|(catalog, schema)| (catalog, schema))
        .unwrap_or((if schema.is_empty() { "memory" } else { schema }, "main"));
    let c_esc = catalog_name.replace('\'', "''");
    let s_esc = schema_name.replace('\'', "''");
    let sql_tables = format!(
        "SELECT t.table_name, COALESCE(dt.estimated_size, 0), 'BASE TABLE' \
         FROM information_schema.tables t \
         LEFT JOIN duckdb_tables() dt ON dt.database_name = t.table_catalog AND dt.schema_name = t.table_schema AND dt.table_name = t.table_name \
         WHERE t.table_catalog = '{}' AND t.table_schema = '{}' AND t.table_type = 'BASE TABLE' \
         ORDER BY t.table_name", c_esc, s_esc
    );
    let sql_views = format!(
        "SELECT table_name, 0, 'VIEW' \
         FROM information_schema.tables \
         WHERE table_catalog = '{}' AND table_schema = '{}' AND table_type = 'VIEW' \
         ORDER BY table_name", c_esc, s_esc
    );
    let conn2 = conn.clone();
    let (tables_res, views_res) = tokio::join!(
        tokio::task::spawn_blocking(move || {
            let guard = conn.blocking_lock();
            run_query_sync_pub(&guard, &sql_tables, 5000)
        }),
        tokio::task::spawn_blocking(move || {
            let guard = conn2.blocking_lock();
            run_query_sync_pub(&guard, &sql_views, 5000)
        })
    );
    let mut out = Vec::new();
    for result in [tables_res.map_err(|e| e.to_string())?, views_res.map_err(|e| e.to_string())?] {
        for row in result?.rows {
            let name = row.get(0).and_then(|value| value.clone()).unwrap_or_default();
            let data_length = row.get(1).and_then(|value| value.clone()).unwrap_or_default().parse::<i64>().unwrap_or(0);
            let table_type = row.get(2).and_then(|value| value.clone()).unwrap_or_default();
            out.push(TableMetaInfo {
                name, comment: String::new(), row_count: 0, data_length, index_length: 0,
                auto_increment: None, engine: "DuckDB".to_string(), charset: "UTF-8".to_string(),
                updated_at: None, created_at: None, table_type,
            });
        }
    }
    Ok(out)
}
