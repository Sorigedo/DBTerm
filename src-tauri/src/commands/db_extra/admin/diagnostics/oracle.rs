use super::super::super::*;

pub(super) async fn explain(
    config: ConnConfig,
    password: Option<String>,
    sql_text: String,
    registry: &DriverRegistry,
) -> Result<Vec<ExplainRow>, String> {
    // OR1.5: 两步 EXPLAIN PLAN（EXPLAIN PLAN FOR + DBMS_XPLAN.DISPLAY）
    let lines =
        crate::commands::oracle::oracle_explain_plan_impl(config, sql_text, password, registry)
            .await?;
    Ok(lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| {
            let is_danger =
                line.contains("TABLE ACCESS FULL") || line.contains("INDEX FAST FULL SCAN");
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
