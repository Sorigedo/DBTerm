use crate::models::ConnConfig;

pub(super) async fn run_query<F>(
    select_sql: &str,
    config: &ConnConfig,
    on_row: &mut F,
) -> Result<Vec<String>, String>
where
    F: FnMut(Vec<String>, Vec<Option<String>>, Option<Vec<String>>) -> Result<(), String>,
{
    use futures::TryStreamExt;
    use sqlx::{
        sqlite::{SqliteConnectOptions, SqliteConnection},
        Column, ConnectOptions, Connection, Row,
    };
    use std::str::FromStr;

    let url = crate::commands::query::sqlite_url(config)?;
    let options = SqliteConnectOptions::from_str(&url)
        .map_err(|e| format!("SQLite URL 解析失败: {e}"))?
        .log_statements(log::LevelFilter::Off);
    let mut conn = SqliteConnection::connect_with(&options)
        .await
        .map_err(|e| format!("SQLite 连接失败: {e}"))?;
    let mut stream = sqlx::query(select_sql).fetch(&mut conn);
    let mut columns = Vec::new();
    while let Some(row) = stream
        .try_next()
        .await
        .map_err(|e| format!("查询失败: {e}"))?
    {
        if columns.is_empty() {
            columns = row
                .columns()
                .iter()
                .map(|column| column.name().to_string())
                .collect();
        }
        on_row(columns.clone(), row_to_strings(&row), None)?;
    }
    Ok(columns)
}

fn row_to_strings(row: &sqlx::sqlite::SqliteRow) -> Vec<Option<String>> {
    use sqlx::Row;
    (0..row.columns().len())
        .map(|index| {
            if let Ok(value) = row.try_get::<Option<String>, _>(index) {
                return value;
            }
            if let Ok(value) = row.try_get::<Option<i64>, _>(index) {
                return value.map(|number| number.to_string());
            }
            if let Ok(value) = row.try_get::<Option<f64>, _>(index) {
                return value.map(|number| number.to_string());
            }
            if let Ok(value) = row.try_get::<Option<Vec<u8>>, _>(index) {
                return value.map(|bytes| format!("0x{}", hex::encode(bytes)));
            }
            None
        })
        .collect()
}
