use super::super::{q_dq, ConnConfig};
use sqlx::Row;

pub(super) fn count_sql(_schema: &str, table: &str) -> String {
    format!("SELECT COUNT(*) FROM {}", q_dq(table))
}

pub(super) async fn get_table_count(
    config: &ConnConfig,
    schema: &str,
    table: &str,
) -> Result<i64, String> {
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions};

    let url = crate::commands::query::sqlite_url(config)?;
    let options = url
        .parse::<SqliteConnectOptions>()
        .map_err(|error| error.to_string())?
        .read_only(true);
    let mut conn = options.connect().await.map_err(|error| error.to_string())?;
    let row = sqlx::query(&count_sql(schema, table))
        .fetch_one(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    Ok(row.try_get::<i64, _>(0).unwrap_or(0))
}
