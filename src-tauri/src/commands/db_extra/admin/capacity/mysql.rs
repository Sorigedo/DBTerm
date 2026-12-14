use super::super::super::tag_sql;
use super::super::super::*;

pub(super) async fn table_sizes(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<TableSizeEntry>, String> {
    use sqlx::Row;

    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let schema_sql = if schema.is_empty() {
        "DATABASE()".to_string()
    } else {
        format!("'{}'", schema.replace('\'', "''"))
    };
    let sql = format!(
        "SELECT TABLE_NAME, \
                IFNULL(TABLE_ROWS, 0), \
                IFNULL(DATA_LENGTH, 0), \
                IFNULL(INDEX_LENGTH, 0) \
         FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = {schema_sql} AND TABLE_TYPE = 'BASE TABLE' \
         ORDER BY (DATA_LENGTH + INDEX_LENGTH) DESC"
    );
    let rows = sqlx::query(&sql)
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
    kind: &str,
) -> Result<Vec<VarEntry>, String> {
    use sqlx::Row;

    let sql = match kind {
        "variables" => "SHOW SESSION VARIABLES",
        "status" => "SHOW SESSION STATUS",
        "global_variables" => "SHOW GLOBAL VARIABLES",
        "global_status" => "SHOW GLOBAL STATUS",
        _ => return Err("此连接类型不支持变量查看".into()),
    };
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let rows = sqlx::query(sql)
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

    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let version_row = sqlx::query("SELECT @@version, @@version_comment, @@global.uptime, @@character_set_server, @@time_zone, @@max_connections")
        .fetch_one(&mut conn)
        .await
        .map_err(|error| format!("获取实例信息失败: {error}"))?;
    let version = version_row.try_get::<String, _>(0).unwrap_or_default();
    let version_full = format!(
        "{} - {}",
        &version,
        version_row.try_get::<String, _>(1).unwrap_or_default()
    );
    let uptime_secs = version_row.try_get::<i64, _>(2).unwrap_or(0).max(0) as u64;
    let charset = version_row.try_get::<String, _>(3).unwrap_or_default();
    let timezone = version_row.try_get::<String, _>(4).unwrap_or_default();
    let max_conn = version_row.try_get::<i64, _>(5).unwrap_or(0).max(0) as u64;

    let current_row = sqlx::query("SELECT COUNT(*) FROM information_schema.PROCESSLIST")
        .fetch_one(&mut conn)
        .await
        .map_err(|error| format!("获取连接数失败: {error}"))?;
    let curr_conn = current_row.try_get::<i64, _>(0).unwrap_or(0).max(0) as u64;

    let schema_sql = if schema.is_empty() {
        "DATABASE()".to_string()
    } else {
        format!("'{}'", schema.replace('\'', "''"))
    };
    let size_sql = format!(
        "SELECT SUM(DATA_LENGTH + INDEX_LENGTH) FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = {schema_sql} AND TABLE_TYPE = 'BASE TABLE'"
    );
    let size_row = sqlx::query(&size_sql)
        .fetch_one(&mut conn)
        .await
        .map_err(|error| format!("获取库大小失败: {error}"))?;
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
    collate: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let mut sql = format!("CREATE DATABASE {}", q_mysql(db_name));
    if !charset.is_empty() {
        validate_ident(charset)?;
        sql.push_str(&format!(" CHARACTER SET {charset}"));
        if !collate.is_empty() {
            validate_ident(collate)?;
            sql.push_str(&format!(" COLLATE {collate}"));
        }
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
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    sqlx::query(&tag_sql(&format!(
        "DROP DATABASE IF EXISTS {}",
        q_mysql(db_name)
    )))
    .execute(&mut conn)
    .await
    .map_err(|error| format!("删除数据库失败: {error}"))?;
    Ok(())
}
