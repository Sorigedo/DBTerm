use super::super::*;

fn ss_use_prefix(schema: &str) -> String {
    if schema.is_empty() {
        String::new()
    } else {
        format!("USE [{}]; ", schema.replace(']', "]]"))
    }
}

fn ss_bracket(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

pub async fn sqlite_exec_ddl(config: &ConnConfig, sql: &str) -> Result<(), String> {
    use crate::commands::query::sqlite_url;
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions};
    use std::str::FromStr;
    let url = sqlite_url(config)?;
    let mut conn = SqliteConnectOptions::from_str(&url)
        .map_err(|e| format!("SQLite URL 解析失败: {e}"))?
        .connect()
        .await
        .map_err(|e| format!("SQLite 连接失败: {e}"))?;
    sqlx::query(sql)
        .execute(&mut conn)
        .await
        .map_err(|e| format!("执行失败: {e}"))?;
    Ok(())
}

pub async fn truncate_table_impl(
    id: String,
    schema: String,
    table: String,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<(), String> {
    validate_ident(&table)?;
    if !schema.is_empty() {
        validate_ident(&schema)?;
    }

    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    let engine = super::engine_for(&config.conn_type);
    if !super::supports(engine, super::TableOperation::Truncate) {
        return Err("此连接类型不支持 TRUNCATE 操作".into());
    }
    match engine {
        super::TableEngine::Mysql => {
            let (mut conn, _t) = mysql_connect(&config, password.as_deref()).await?;
            let target = if schema.is_empty() {
                q_mysql(&table)
            } else {
                format!("{}.{}", q_mysql(&schema), q_mysql(&table))
            };
            sqlx::query(&tag_sql(&format!("TRUNCATE TABLE {target}")))
                .execute(&mut conn)
                .await
                .map_err(|e| format!("截断表失败: {e}"))?;
            Ok(())
        }
        super::TableEngine::Postgres => {
            let (mut conn, _t) = pg_connect(&config, password.as_deref()).await?;
            let schema_name = if schema.is_empty() { "public" } else { &schema };
            let target = format!("{}.{}", q_dq(schema_name), q_dq(&table));
            sqlx::query(&tag_sql(&format!("TRUNCATE TABLE {target}")))
                .execute(&mut conn)
                .await
                .map_err(|e| format!("截断表失败: {e}"))?;
            Ok(())
        }
        super::TableEngine::SqlServer => {
            let sql = format!(
                "{}TRUNCATE TABLE {}",
                ss_use_prefix(&schema),
                ss_bracket(&table)
            );
            dispatch_ss_query(&id, &config, &sql, &ss_pool)
                .await
                .map(|_| ())
        }
        super::TableEngine::Oracle => {
            let tgt = if schema.is_empty() {
                q_dq(&table)
            } else {
                format!("{}.{}", q_dq(&schema), q_dq(&table))
            };
            super::super::super::oracle::execute_query_impl(
                config,
                format!("TRUNCATE TABLE {tgt}"),
                password,
                &*registry,
            )
            .await
            .map(|_| ())
        }
        super::TableEngine::Duckdb => {
            let tgt = if schema.is_empty() {
                q_dq(&table)
            } else {
                format!("{}.{}", q_dq(&schema), q_dq(&table))
            };
            dispatch_duck_query(
                &id,
                &config,
                &format!("TRUNCATE {tgt}"),
                &duck_pool,
                &registry,
            )
            .await
            .map(|_| ())
        }
        super::TableEngine::Sqlite => {
            sqlite_exec_ddl(&config, &format!("DELETE FROM {}", q_dq(&table))).await
        } // SQLite 无 TRUNCATE
        super::TableEngine::ClickHouse => {
            // ClickHouse 的 schema 即数据库名；标识符用反引号
            let tgt = if schema.is_empty() {
                q_mysql(&table)
            } else {
                format!("{}.{}", q_mysql(&schema), q_mysql(&table))
            };
            super::super::super::query::dispatch_query(
                &config,
                password.as_deref(),
                &format!("TRUNCATE TABLE {tgt}"),
                None,
            )
            .await
            .map(|_| ())
        }
        super::TableEngine::Other => Err("此连接类型不支持 TRUNCATE 操作".into()),
    }
}

pub async fn drop_table_impl(
    id: String,
    schema: String,
    table: String,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<(), String> {
    validate_ident(&table)?;
    if !schema.is_empty() {
        validate_ident(&schema)?;
    }

    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    let engine = super::engine_for(&config.conn_type);
    if !super::supports(engine, super::TableOperation::Drop) {
        return Err("此连接类型不支持 DROP TABLE 操作".into());
    }
    match engine {
        super::TableEngine::Mysql => {
            let (mut conn, _t) = mysql_connect(&config, password.as_deref()).await?;
            let target = if schema.is_empty() {
                q_mysql(&table)
            } else {
                format!("{}.{}", q_mysql(&schema), q_mysql(&table))
            };
            sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {target}")))
                .execute(&mut conn)
                .await
                .map_err(|e| format!("删除表失败: {e}"))?;
            Ok(())
        }
        super::TableEngine::Postgres => {
            let (mut conn, _t) = pg_connect(&config, password.as_deref()).await?;
            let schema_name = if schema.is_empty() { "public" } else { &schema };
            let target = format!("{}.{}", q_dq(schema_name), q_dq(&table));
            sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {target}")))
                .execute(&mut conn)
                .await
                .map_err(|e| format!("删除表失败: {e}"))?;
            Ok(())
        }
        super::TableEngine::SqlServer => {
            // SQL Server 2016+ 支持 DROP TABLE IF EXISTS
            let sql = format!(
                "{}DROP TABLE IF EXISTS {}",
                ss_use_prefix(&schema),
                ss_bracket(&table)
            );
            dispatch_ss_query(&id, &config, &sql, &ss_pool)
                .await
                .map(|_| ())
        }
        super::TableEngine::Oracle => {
            let tgt = if schema.is_empty() {
                q_dq(&table)
            } else {
                format!("{}.{}", q_dq(&schema), q_dq(&table))
            };
            super::super::super::oracle::execute_query_impl(
                config,
                format!("DROP TABLE {tgt}"),
                password,
                &*registry,
            )
            .await
            .map(|_| ())
        }
        super::TableEngine::Duckdb => {
            let tgt = if schema.is_empty() {
                q_dq(&table)
            } else {
                format!("{}.{}", q_dq(&schema), q_dq(&table))
            };
            dispatch_duck_query(
                &id,
                &config,
                &format!("DROP TABLE IF EXISTS {tgt}"),
                &duck_pool,
                &registry,
            )
            .await
            .map(|_| ())
        }
        super::TableEngine::Sqlite => {
            sqlite_exec_ddl(&config, &format!("DROP TABLE IF EXISTS {}", q_dq(&table))).await
        }
        super::TableEngine::ClickHouse => {
            // ClickHouse 的 schema 即数据库名；标识符用反引号
            let tgt = if schema.is_empty() {
                q_mysql(&table)
            } else {
                format!("{}.{}", q_mysql(&schema), q_mysql(&table))
            };
            super::super::super::query::dispatch_query(
                &config,
                password.as_deref(),
                &format!("DROP TABLE IF EXISTS {tgt}"),
                None,
            )
            .await
            .map(|_| ())
        }
        super::TableEngine::Other => Err("此连接类型不支持 DROP TABLE 操作".into()),
    }
}

pub async fn rename_table_impl(
    id: String,
    schema: String,
    old_name: String,
    new_name: String,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<(), String> {
    validate_ident(&old_name)?;
    validate_ident(&new_name)?;
    if !schema.is_empty() {
        validate_ident(&schema)?;
    }

    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    let engine = super::engine_for(&config.conn_type);
    if !super::supports(engine, super::TableOperation::Rename) {
        return Err("此连接类型不支持重命名表操作".into());
    }
    match engine {
        super::TableEngine::Mysql => {
            let (mut conn, _t) = mysql_connect(&config, password.as_deref()).await?;
            let src = if schema.is_empty() {
                q_mysql(&old_name)
            } else {
                format!("{}.{}", q_mysql(&schema), q_mysql(&old_name))
            };
            let dst = if schema.is_empty() {
                q_mysql(&new_name)
            } else {
                format!("{}.{}", q_mysql(&schema), q_mysql(&new_name))
            };
            sqlx::query(&tag_sql(&format!("RENAME TABLE {src} TO {dst}")))
                .execute(&mut conn)
                .await
                .map_err(|e| format!("重命名表失败: {e}"))?;
            Ok(())
        }
        super::TableEngine::Postgres => {
            let (mut conn, _t) = pg_connect(&config, password.as_deref()).await?;
            let schema_name = if schema.is_empty() { "public" } else { &schema };
            let src = format!("{}.{}", q_dq(schema_name), q_dq(&old_name));
            sqlx::query(&tag_sql(&format!(
                "ALTER TABLE {src} RENAME TO {}",
                q_dq(&new_name)
            )))
            .execute(&mut conn)
            .await
            .map_err(|e| format!("重命名表失败: {e}"))?;
            Ok(())
        }
        super::TableEngine::SqlServer => {
            // SQL Server 用 sp_rename（新名不带 schema 限定）
            let old_esc = old_name.replace('\'', "''");
            let new_esc = new_name.replace('\'', "''");
            let sql = format!(
                "{}EXEC sp_rename '{old_esc}', '{new_esc}'",
                ss_use_prefix(&schema)
            );
            dispatch_ss_query(&id, &config, &sql, &ss_pool)
                .await
                .map(|_| ())
        }
        super::TableEngine::Oracle => {
            let src = if schema.is_empty() {
                q_dq(&old_name)
            } else {
                format!("{}.{}", q_dq(&schema), q_dq(&old_name))
            };
            super::super::super::oracle::execute_query_impl(
                config,
                format!("ALTER TABLE {src} RENAME TO {}", q_dq(&new_name)),
                password,
                &*registry,
            )
            .await
            .map(|_| ())
        }
        super::TableEngine::Duckdb => {
            let src = if schema.is_empty() {
                q_dq(&old_name)
            } else {
                format!("{}.{}", q_dq(&schema), q_dq(&old_name))
            };
            dispatch_duck_query(
                &id,
                &config,
                &format!("ALTER TABLE {src} RENAME TO {}", q_dq(&new_name)),
                &duck_pool,
                &registry,
            )
            .await
            .map(|_| ())
        }
        super::TableEngine::Sqlite => {
            sqlite_exec_ddl(
                &config,
                &format!(
                    "ALTER TABLE {} RENAME TO {}",
                    q_dq(&old_name),
                    q_dq(&new_name)
                ),
            )
            .await
        }
        super::TableEngine::ClickHouse => {
            // ClickHouse 的 schema 即数据库名；标识符用反引号
            let src = if schema.is_empty() {
                q_mysql(&old_name)
            } else {
                format!("{}.{}", q_mysql(&schema), q_mysql(&old_name))
            };
            let dst = if schema.is_empty() {
                q_mysql(&new_name)
            } else {
                format!("{}.{}", q_mysql(&schema), q_mysql(&new_name))
            };
            super::super::super::query::dispatch_query(
                &config,
                password.as_deref(),
                &format!("RENAME TABLE {src} TO {dst}"),
                None,
            )
            .await
            .map(|_| ())
        }
        super::TableEngine::Other => Err("此连接类型不支持重命名表操作".into()),
    }
}
