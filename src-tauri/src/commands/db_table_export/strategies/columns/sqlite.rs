use crate::{commands::query::sqlite_url, models::ConnConfig};

pub(super) fn query() -> &'static str {
    "SELECT name FROM pragma_table_xinfo(?) WHERE hidden=0 ORDER BY cid"
}

pub(super) async fn discover(config: &ConnConfig, table: &str) -> Result<Vec<String>, String> {
    use sqlx::{ConnectOptions, Connection};
    use std::str::FromStr;

    let opts = sqlx::sqlite::SqliteConnectOptions::from_str(&sqlite_url(config)?)
        .map_err(|e| e.to_string())?
        .log_statements(log::LevelFilter::Off);
    let mut conn = sqlx::sqlite::SqliteConnection::connect_with(&opts)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query_scalar(query())
        .bind(table)
        .fetch_all(&mut conn)
        .await
        .map_err(|e| format!("读取导出列失败: {e}"))
}
