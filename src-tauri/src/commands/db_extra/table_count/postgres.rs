use super::super::{pg_connect, q_dq, ConnConfig};
use sqlx::Row;

pub(super) fn count_sql(schema: &str, table: &str) -> String {
    let schema_name = if schema.is_empty() { "public" } else { schema };
    format!("SELECT COUNT(*) FROM {}.{}", q_dq(schema_name), q_dq(table))
}

pub(super) async fn get_table_count(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<i64, String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let row = sqlx::query(&count_sql(schema, table))
        .fetch_one(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    Ok(row.try_get::<i64, _>(0).unwrap_or(0))
}
