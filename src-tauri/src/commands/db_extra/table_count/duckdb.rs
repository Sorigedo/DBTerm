use super::super::{dispatch_duck_query, q_dq, ConnConfig, DuckPool};
use crate::commands::driver::DriverRegistry;

pub(super) fn count_sql(schema: &str, table: &str) -> String {
    let target = if schema.is_empty() {
        q_dq(table)
    } else {
        format!("{}.{}", q_dq(schema), q_dq(table))
    };
    format!("SELECT COUNT(*) FROM {target}")
}

pub(super) fn decode_count(value: Option<&str>) -> i64 {
    value.and_then(|value| value.parse().ok()).unwrap_or(0)
}

pub(super) async fn get_table_count(
    config: &ConnConfig,
    schema: &str,
    table: &str,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<i64, String> {
    let result = dispatch_duck_query(
        &config.id,
        config,
        &count_sql(schema, table),
        duck_pool,
        registry,
    )
    .await?;
    let count = result
        .rows
        .first()
        .and_then(|row| row.first())
        .and_then(|value| value.as_deref());
    Ok(decode_count(count))
}
