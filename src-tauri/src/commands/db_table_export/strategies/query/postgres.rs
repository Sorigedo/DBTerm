use crate::models::ConnConfig;

pub(super) async fn run_query<F>(
    config: &ConnConfig,
    password: Option<&str>,
    tagged_sql: &str,
    on_row: &mut F,
) -> Result<Vec<String>, String>
where
    F: FnMut(Vec<String>, Vec<Option<String>>, Option<Vec<String>>) -> Result<(), String>,
{
    use futures::TryStreamExt;
    use sqlx::{Column, Row};

    let (mut conn, _tunnel) = crate::commands::db_extra::pg_connect(config, password).await?;
    let mut stream = sqlx::query(tagged_sql).fetch(&mut conn);
    let mut columns = Vec::new();
    while let Some(row) = stream
        .try_next()
        .await
        .map_err(|e| format!("查询失败: {e}"))?
    {
        if columns.is_empty() {
            columns = row.columns().iter().map(|c| c.name().to_string()).collect();
        }
        on_row(
            columns.clone(),
            super::super::postgres::row_to_strings(&row),
            None,
        )?;
    }
    Ok(columns)
}
