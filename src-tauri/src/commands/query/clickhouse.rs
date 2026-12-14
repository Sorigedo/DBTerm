use super::*;

pub(super) async fn tables_meta(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<TableMetaInfo>, String> {
    let s_esc = schema.replace('\'', "''");
    let sql = format!(
        "SELECT name, engine, comment, \
                toString(coalesce(total_rows, 0)) AS rows, \
                toString(coalesce(total_bytes, 0)) AS bytes, \
                toString(metadata_modification_time) AS modified, \
                if(engine LIKE '%View', 'VIEW', 'BASE TABLE') AS tbl_type \
         FROM system.tables WHERE database = '{s_esc}' ORDER BY name"
    );
    let result = super::super::clickhouse::query(config, password, &sql).await?;
    let cell = |row: &[Option<String>], index: usize| {
        row.get(index).and_then(|value| value.clone()).unwrap_or_default()
    };
    Ok(result.rows.iter().map(|row| {
        let modified = cell(row, 5);
        TableMetaInfo {
            name: cell(row, 0), comment: cell(row, 2),
            row_count: cell(row, 3).parse::<i64>().unwrap_or(0),
            data_length: cell(row, 4).parse::<i64>().unwrap_or(0), index_length: 0,
            auto_increment: None, engine: cell(row, 1), charset: "UTF-8".to_string(),
            updated_at: if modified.starts_with("1970") || modified.is_empty() { None } else { Some(modified) },
            created_at: None, table_type: cell(row, 6),
        }
    }).collect())
}
