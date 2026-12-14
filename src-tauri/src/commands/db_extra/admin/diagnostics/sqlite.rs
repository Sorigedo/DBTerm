use super::super::super::*;

pub(super) async fn explain(
    config: &ConnConfig,
    sql_text: &str,
) -> Result<Vec<ExplainRow>, String> {
    use crate::commands::query::sqlite_url;
    use sqlx::{sqlite::SqliteConnection, Connection, Row};
    let url = sqlite_url(config)?;
    let mut conn = SqliteConnection::connect(&url)
        .await
        .map_err(|e| format!("打开 SQLite 失败: {e}"))?;
    let eqp_sql = format!("EXPLAIN QUERY PLAN {}", sql_text.trim());
    let rows = sqlx::query(&eqp_sql)
        .fetch_all(&mut conn)
        .await
        .map_err(|e| format!("EXPLAIN QUERY PLAN 执行失败: {e}"))?;
    Ok(rows
        .iter()
        .map(|r| {
            let id: i64 = r.try_get(0).unwrap_or(0);
            let parent: i64 = r.try_get(1).unwrap_or(0);
            let detail: String = r.try_get(3).unwrap_or_default();
            // 全表扫描：SCAN 且没有 USING (INDEX|COVERING)
            let is_scan = detail.contains("SCAN") && !detail.contains("USING");
            // SQLite 自动建临时索引：性能差，需关注
            let is_auto = detail.contains("AUTO INDEX");
            let is_danger = is_scan || is_auto;
            ExplainRow {
                id: Some(id.to_string()),
                select_type: Some(parent.to_string()), // 复用 select_type 存 parent id
                table: None,
                partitions: None,
                access_type: None,
                possible_keys: None,
                key: None,
                key_len: None,
                r#ref: None,
                rows: None,
                filtered: None,
                extra: Some(detail),
                is_danger,
            }
        })
        .collect())
}
