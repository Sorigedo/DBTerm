use crate::{commands::db_extra::pg_connect, models::ConnConfig};

pub(super) fn query() -> &'static str {
    "SELECT column_name FROM information_schema.columns WHERE table_schema=$1 AND table_name=$2 AND is_generated='NEVER' ORDER BY ordinal_position"
}

pub(super) async fn discover(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<Vec<String>, String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    sqlx::query_scalar(query())
        .bind(if schema.is_empty() { "public" } else { schema })
        .bind(table)
        .fetch_all(&mut conn)
        .await
        .map_err(|e| format!("读取导出列失败: {e}"))
}
