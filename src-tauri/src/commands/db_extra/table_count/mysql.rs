use super::super::{mysql_connect, q_mysql, ConnConfig};
use sqlx::Row;

pub(super) fn count_sql(schema: &str, table: &str) -> String {
    let target = if schema.is_empty() {
        q_mysql(table)
    } else {
        format!("{}.{}", q_mysql(schema), q_mysql(table))
    };
    format!("SELECT COUNT(*) FROM {target}")
}

pub(super) async fn get_table_count(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<i64, String> {
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let row = sqlx::query(&count_sql(schema, table))
        .fetch_one(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    Ok(row.try_get::<i64, _>(0).unwrap_or(0))
}
