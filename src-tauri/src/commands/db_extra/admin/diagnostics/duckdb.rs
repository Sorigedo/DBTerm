use super::super::super::*;

pub(super) async fn explain(
    id: &str,
    config: &ConnConfig,
    sql_text: &str,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<Vec<ExplainRow>, String> {
    // DD1.6: DuckDB EXPLAIN ANALYZE，输出文本行，复用 PG 路径渲染
    let explain_sql = format!("EXPLAIN ANALYZE {}", sql_text.trim());
    let result = dispatch_duck_query(id, config, &explain_sql, duck_pool, registry).await?;
    Ok(result
        .rows
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let line = row
                .into_iter()
                .filter_map(|v| v)
                .collect::<Vec<_>>()
                .join(" ");
            let is_danger =
                line.contains("SEQ_SCAN") || line.contains("Index Scan (No Statistics)");
            ExplainRow {
                id: Some((i + 1).to_string()),
                select_type: None,
                table: None,
                partitions: None,
                access_type: None,
                possible_keys: None,
                key: None,
                key_len: None,
                r#ref: None,
                rows: None,
                filtered: None,
                extra: Some(line),
                is_danger,
            }
        })
        .collect())
}
