use super::super::super::tag_sql;
use super::super::super::*;

pub(super) async fn table_sizes(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<TableSizeEntry>, String> {
    use sqlx::Row;

    let schema_name = if schema.is_empty() { "public" } else { schema };
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let rows = sqlx::query(
        "SELECT relname, \
                n_live_tup, \
                pg_relation_size(c.oid), \
                pg_indexes_size(c.oid) \
         FROM pg_class c \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relkind = 'r' \
         ORDER BY (pg_relation_size(c.oid) + pg_indexes_size(c.oid)) DESC",
    )
    .bind(schema_name)
    .fetch_all(&mut conn)
    .await
    .map_err(|error| format!("获取表大小失败: {error}"))?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let table_name = row.try_get::<String, _>(0).ok()?;
            let table_rows = row.try_get::<i64, _>(1).unwrap_or(0).max(0) as u64;
            let data_bytes = row.try_get::<i64, _>(2).unwrap_or(0).max(0) as u64;
            let index_bytes = row.try_get::<i64, _>(3).unwrap_or(0).max(0) as u64;
            Some(TableSizeEntry {
                table_name,
                table_rows,
                data_bytes,
                index_bytes,
                total_bytes: data_bytes + index_bytes,
            })
        })
        .collect())
}

pub(super) async fn show_variables(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<Vec<VarEntry>, String> {
    use sqlx::Row;

    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let rows = sqlx::query("SELECT name, COALESCE(setting, '') FROM pg_settings ORDER BY name")
        .fetch_all(&mut conn)
        .await
        .map_err(|error| format!("查询变量失败: {error}"))?;
    Ok(rows
        .iter()
        .map(|row| VarEntry {
            name: row.try_get::<String, _>(0).unwrap_or_default(),
            value: row.try_get::<String, _>(1).unwrap_or_default(),
        })
        .collect())
}

pub(super) async fn instance_info(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<InstanceInfo, String> {
    use sqlx::Row;

    let schema_name = if schema.is_empty() { "public" } else { schema };
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let version_row = sqlx::query(
        "SELECT version(), \
                EXTRACT(EPOCH FROM (now() - pg_postmaster_start_time()))::bigint, \
                pg_encoding_to_char(encoding), \
                current_setting('TimeZone'), \
                current_setting('max_connections')::bigint \
         FROM pg_database WHERE datname = current_database()",
    )
    .fetch_one(&mut conn)
    .await
    .map_err(|error| format!("获取实例信息失败: {error}"))?;
    let version_full = version_row.try_get::<String, _>(0).unwrap_or_default();
    let version = version_full
        .split_whitespace()
        .nth(1)
        .unwrap_or(&version_full)
        .to_string();
    let uptime_secs = version_row.try_get::<i64, _>(1).unwrap_or(0).max(0) as u64;
    let charset = version_row.try_get::<String, _>(2).unwrap_or_default();
    let timezone = version_row.try_get::<String, _>(3).unwrap_or_default();
    let max_conn = version_row.try_get::<i64, _>(4).unwrap_or(0).max(0) as u64;

    let current_row = sqlx::query("SELECT COUNT(*) FROM pg_stat_activity")
        .fetch_one(&mut conn)
        .await
        .map_err(|_| "获取连接数失败".to_string())?;
    let curr_conn = current_row.try_get::<i64, _>(0).unwrap_or(0).max(0) as u64;

    let size_row = sqlx::query(
        "SELECT SUM(pg_relation_size(c.oid) + pg_indexes_size(c.oid)) \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relkind = 'r'",
    )
    .bind(schema_name)
    .fetch_one(&mut conn)
    .await
    .map_err(|_| "获取库大小失败".to_string())?;
    let db_size_bytes = size_row
        .try_get::<Option<i64>, _>(0)
        .ok()
        .flatten()
        .unwrap_or(0)
        .max(0) as u64;

    Ok(InstanceInfo {
        version,
        version_full,
        uptime_secs,
        charset,
        timezone,
        max_conn,
        curr_conn,
        db_size_bytes,
    })
}

pub(super) async fn create_database(
    config: &ConnConfig,
    password: Option<&str>,
    db_name: &str,
    charset: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let mut sql = format!("CREATE DATABASE {}", q_dq(db_name));
    if !charset.is_empty() {
        validate_ident(charset)?;
        sql.push_str(&format!(" ENCODING = '{charset}'"));
    }
    sqlx::query(&tag_sql(&sql))
        .execute(&mut conn)
        .await
        .map_err(|error| format!("创建数据库失败: {error}"))?;
    Ok(())
}

pub(super) async fn drop_database(
    config: &ConnConfig,
    password: Option<&str>,
    db_name: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    sqlx::query(&tag_sql(&format!(
        "DROP DATABASE IF EXISTS {}",
        q_dq(db_name)
    )))
    .execute(&mut conn)
    .await
    .map_err(|error| format!("删除数据库失败: {error}"))?;
    Ok(())
}
