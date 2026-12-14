pub(super) async fn run_query<F>(
    mysql_conn: Option<&mut sqlx::mysql::MySqlConnection>,
    format: &str,
    where_prefix: &str,
    where_clause: Option<&str>,
    on_row: &mut F,
) -> Result<Vec<String>, String>
where
    F: FnMut(Vec<String>, Vec<Option<String>>, Option<Vec<String>>) -> Result<(), String>,
{
    use futures::TryStreamExt;
    use sqlx::{Column, Row};

    let conn = mysql_conn.ok_or("MySQL 导出会话不存在")?;
    let projection = if format == "sql" {
        crate::commands::db_export::mysql_export_projection(conn, where_prefix).await?
    } else {
        "*".to_string()
    };
    let filter = where_clause
        .filter(|w| !w.trim().is_empty())
        .map(|w| format!(" WHERE {w}"))
        .unwrap_or_default();
    let sql = super::super::super::super::tag_sql(&format!(
        "SELECT {projection} FROM {where_prefix}{filter}"
    ));
    let mut stream = sqlx::query(&sql).fetch(conn);
    let mut columns = Vec::new();
    while let Some(row) = stream
        .try_next()
        .await
        .map_err(|e| format!("查询失败: {e}"))?
    {
        if columns.is_empty() {
            columns = row.columns().iter().map(|c| c.name().to_string()).collect();
        }
        if format == "sql" {
            on_row(
                columns.clone(),
                Vec::new(),
                Some(crate::commands::db_export::mysql_sql_values(&row)?),
            )?;
        } else {
            on_row(
                columns.clone(),
                crate::commands::db_export::mysql_export_values_checked(&row)?,
                None,
            )?;
        }
    }
    Ok(columns)
}
