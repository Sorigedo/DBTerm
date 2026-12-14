use super::super::*;

pub async fn insert_rows(
    id: String,
    schema: String,
    table: String,
    columns: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    ss_pool: State<'_, SsPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<u64, String> {
    if columns.is_empty() {
        return Err("列名列表不能为空".to_string());
    }
    if rows.is_empty() {
        return Ok(0);
    }
    validate_ident(&table)?;
    if !schema.is_empty() {
        validate_ident(&schema)?;
    }
    for col in &columns {
        validate_ident(col)?;
    }

    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    let engine = super::engine_for(&config.conn_type);
    if !super::supports(engine, super::TableOperation::Insert) {
        return Err("此连接类型不支持行插入操作".into());
    }
    match engine {
        super::TableEngine::Mysql => {
            mysql_insert_rows(
                &config,
                password.as_deref(),
                &schema,
                &table,
                &columns,
                &rows,
            )
            .await
        }
        super::TableEngine::Postgres => {
            pg_insert_rows(
                &config,
                password.as_deref(),
                &schema,
                &table,
                &columns,
                &rows,
            )
            .await
        }
        super::TableEngine::Sqlite => {
            sqlite_insert_rows_impl(&config, &schema, &table, &columns, &rows).await
        }
        super::TableEngine::Oracle => {
            super::super::super::oracle::insert_rows_impl(
                config, password, schema, table, columns, rows, &*registry,
            )
            .await
        }
        super::TableEngine::Duckdb => {
            duck_insert_rows_impl(
                &id, &config, &schema, &table, &columns, &rows, &duck_pool, &*registry,
            )
            .await
        }
        super::TableEngine::SqlServer => {
            ss_insert_rows_impl(&id, &config, &schema, &table, &columns, &rows, &ss_pool).await
        }
        super::TableEngine::ClickHouse | super::TableEngine::Other => {
            Err("此连接类型不支持行插入操作".into())
        }
    }
}

pub async fn mysql_insert_rows(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
) -> Result<u64, String> {
    use sqlx::{Connection, Row};
    let n_cols = columns.len();
    if n_cols == 0 || n_cols > 65_535 || rows.iter().any(|row| row.len() != n_cols) {
        return Err("插入列数无效或行数据列数不一致，未执行写入".into());
    }
    if rows.is_empty() {
        return Ok(0);
    }
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let target = if schema.is_empty() {
        q_mysql(table)
    } else {
        format!("{}.{}", q_mysql(schema), q_mysql(table))
    };
    let mut tx = conn
        .begin()
        .await
        .map_err(|e| format!("开启插入事务失败: {e}"))?;
    super::super::super::query::mysql_require_atomic_table(&mut *tx, schema, table).await?;
    let col_list = columns
        .iter()
        .map(|c| q_mysql(c))
        .collect::<Vec<_>>()
        .join(", ");
    let row_placeholders = (0..n_cols).map(|_| "?").collect::<Vec<_>>().join(", ");
    let mut total = 0;
    for chunk in rows.chunks((65_535 / n_cols).min(200)) {
        let all_placeholders = chunk
            .iter()
            .map(|_| format!("({row_placeholders})"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = tag_sql(&format!(
            "INSERT INTO {target} ({col_list}) VALUES {all_placeholders}"
        ));
        let mut q = sqlx::query(&sql);
        for row in chunk {
            for val in row {
                q = q.bind(val.as_deref());
            }
        }
        match q.execute(&mut *tx).await {
            Ok(res) => total += res.rows_affected(),
            Err(e) => {
                tx.rollback()
                    .await
                    .map_err(|r| format!("插入失败: {e}；回滚未确认: {r}"))?;
                return Err(format!("插入失败，整批已回滚: {e}"));
            }
        }
        let warning_row = sqlx::Executor::fetch_one(&mut *tx, "SHOW COUNT(*) WARNINGS")
            .await
            .map_err(|e| format!("核验插入警告失败，事务未提交: {e}"))?;
        let warnings: u64 = warning_row
            .try_get(0)
            .map_err(|e| format!("解析插入警告失败，事务未提交: {e}"))?;
        if warnings > 0 {
            tx.rollback()
                .await
                .map_err(|e| format!("写入出现警告，回滚未确认: {e}"))?;
            return Err("写入出现数据库警告，可能存在值转换，整批已回滚".into());
        }
    }
    tx.commit()
        .await
        .map_err(|e| format!("插入提交未获确认，结果未知，请核对目标，禁止自动重试: {e}"))?;
    Ok(total)
}

pub async fn pg_insert_rows(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
) -> Result<u64, String> {
    use sqlx::Connection;
    let n_cols = columns.len();
    if n_cols == 0 || n_cols > 65_535 || rows.iter().any(|row| row.len() != n_cols) {
        return Err("插入列数无效或行数据列数不一致，未执行写入".into());
    }
    if rows.is_empty() {
        return Ok(0);
    }
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let schema_name = if schema.is_empty() { "public" } else { schema };
    let target = format!("{}.{}", q_dq(schema_name), q_dq(table));
    let col_list = columns
        .iter()
        .map(|c| q_dq(c))
        .collect::<Vec<_>>()
        .join(", ");
    let mut tx = conn
        .begin()
        .await
        .map_err(|e| format!("开启插入事务失败: {e}"))?;
    let types = super::super::pg_write_types::target_types(&mut tx, schema_name, table).await?;
    let types = columns
        .iter()
        .map(|name| {
            types
                .get(name)
                .cloned()
                .ok_or_else(|| format!("目标字段不存在: {name}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut total: u64 = 0;
    for chunk in rows.chunks((65_535 / n_cols).min(200)) {
        let mut idx = 1usize;
        let all_ph = chunk
            .iter()
            .map(|_| {
                let row_ph = types
                    .iter()
                    .map(|kind| {
                        let s = format!("CAST(${idx}::text AS {kind})");
                        idx += 1;
                        s
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({row_ph})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let sql = tag_sql(&format!(
            "INSERT INTO {target} ({col_list}) VALUES {all_ph}"
        ));
        let mut q = sqlx::query(&sql);
        for row in chunk {
            for val in row {
                q = q.bind(val.as_deref());
            }
        }
        match q.execute(&mut *tx).await {
            Ok(res) => total += res.rows_affected(),
            Err(e) => {
                tx.rollback()
                    .await
                    .map_err(|r| format!("插入失败: {e}；回滚未确认: {r}"))?;
                return Err(format!("插入失败，整批已回滚: {e}"));
            }
        }
    }
    tx.commit()
        .await
        .map_err(|e| format!("插入提交未获确认，结果未知，请核对目标，禁止自动重试: {e}"))?;
    Ok(total)
}

pub async fn sqlite_insert_rows_impl(
    config: &ConnConfig,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
) -> Result<u64, String> {
    let n_cols = columns.len();
    if n_cols == 0 || rows.iter().any(|row| row.len() != n_cols) {
        return Err("插入列数无效或行数据列数不一致，未执行写入".into());
    }
    if rows.is_empty() {
        return Ok(0);
    }
    let url = super::super::super::query::sqlite_url(config)?;
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .map_err(|e| format!("SQLite 连接失败: {e}"))?;
    let target = if schema.is_empty() || schema == "main" {
        q_dq(table)
    } else {
        format!("{}.{}", q_dq(schema), q_dq(table))
    };
    let col_list = columns
        .iter()
        .map(|c| q_dq(c))
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = (0..n_cols).map(|_| "?").collect::<Vec<_>>().join(", ");
    let sql = format!("INSERT INTO {target} ({col_list}) VALUES ({placeholders})");
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("开启插入事务失败: {e}"))?;
    let mut total: u64 = 0;
    for row in rows {
        let mut q = sqlx::query(&sql);
        for val in row {
            q = q.bind(val.as_deref());
        }
        match q.execute(&mut *tx).await {
            Ok(res) => total += res.rows_affected(),
            Err(e) => {
                tx.rollback()
                    .await
                    .map_err(|r| format!("插入失败: {e}；回滚未确认: {r}"))?;
                return Err(format!("插入失败，整批已回滚: {e}"));
            }
        }
    }
    tx.commit()
        .await
        .map_err(|e| format!("插入提交未获确认，结果未知，请核对目标，禁止自动重试: {e}"))?;
    Ok(total)
}

pub fn validate_native_insert_rows(
    columns: &[String],
    rows: &[Vec<Option<String>>],
) -> Result<(), String> {
    if columns.is_empty() {
        return Err("列名列表不能为空".into());
    }
    if let Some((index, row)) = rows
        .iter()
        .enumerate()
        .find(|(_, row)| row.len() != columns.len())
    {
        return Err(format!(
            "第 {} 行字段数量 {} 与列数 {} 不一致，未执行写入",
            index + 1,
            row.len(),
            columns.len()
        ));
    }
    Ok(())
}

pub fn run_atomic_native_batch(
    begin: &str,
    statements: impl Iterator<Item = String>,
    mut execute: impl FnMut(&str) -> Result<u64, String>,
) -> Result<u64, String> {
    execute(begin).map_err(|e| format!("开始批量事务失败: {e}"))?;
    let mut total = 0;
    for sql in statements {
        match execute(&sql) {
            Ok(count) => total += count,
            Err(error) => {
                return match execute("ROLLBACK") {
                    Ok(_) => Err(format!("批量操作失败，已回滚: {error}")),
                    Err(rollback) => Err(format!(
                        "批量操作失败: {error}；回滚失败，事务结果未知: {rollback}"
                    )),
                }
            }
        }
    }
    execute("COMMIT").map_err(|e| {
        format!("批量操作提交失败，提交结果未知；请核实数据库状态，勿重复提交: {e}")
    })?;
    Ok(total)
}

pub async fn duck_insert_rows_impl(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<u64, String> {
    validate_native_insert_rows(columns, rows)?;
    if rows.is_empty() {
        return Ok(0);
    }
    use super::super::super::duckdb::{get_duck_lib_path_pub, get_or_open_pub, run_query_sync_pub};
    let library = get_duck_lib_path_pub(registry).await?;
    let handle = get_or_open_pub(id, config, duck_pool, &library).await?;
    let table = table.to_string();
    let schema = schema.to_string();
    let columns = columns.to_vec();
    let rows = rows.to_vec();
    tokio::task::spawn_blocking(move || {
        let guard = handle.blocking_lock();
        let col_list = columns
            .iter()
            .map(|c| q_dq(c))
            .collect::<Vec<_>>()
            .join(", ");
        let target = if schema.is_empty() {
            q_dq(&table)
        } else {
            format!("{}.{}", q_dq(&schema), q_dq(&table))
        };
        let statements = rows.iter().map(|row| {
            let val_list = row
                .iter()
                .map(|v| match v {
                    None => "NULL".to_string(),
                    Some(s) => format!("'{}'", s.replace('\'', "''")),
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("INSERT INTO {target} ({col_list}) VALUES ({val_list})")
        });
        run_atomic_native_batch("BEGIN", statements, |sql| {
            run_query_sync_pub(&guard, sql, 0).map(|r| r.rows_affected)
        })
    })
    .await
    .map_err(|e| format!("DuckDB 批量插入线程失败: {e}"))?
}

pub async fn run_atomic_ss_batch<S>(
    session: &mut S,
    statements: impl Iterator<Item = String>,
    mut execute: impl for<'a> FnMut(
        &'a mut S,
        &'a str,
    ) -> futures::future::BoxFuture<'a, Result<u64, String>>,
) -> Result<u64, String> {
    execute(session, "SET XACT_ABORT ON; BEGIN TRANSACTION")
        .await
        .map_err(|e| format!("开始批量操作事务失败: {e}"))?;
    let mut total = 0;
    for sql in statements {
        match execute(session, &sql).await {
            Ok(count) => total += count,
            Err(error) => {
                return match execute(session, "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION").await {
                    Ok(_) => Err(format!("批量操作失败，已回滚: {error}")),
                    Err(rollback) => Err(format!(
                        "批量操作失败: {error}；回滚失败，事务结果未知: {rollback}"
                    )),
                }
            }
        }
    }
    execute(session, "COMMIT TRANSACTION").await.map_err(|e| {
        format!("批量操作提交失败，提交结果未知；请核实数据库状态，勿重复提交: {e}")
    })?;
    Ok(total)
}

pub fn execute_ss_batch_statement<'a>(
    entry: &'a mut super::super::super::sqlserver::SsEntry,
    sql: &'a str,
) -> futures::future::BoxFuture<'a, Result<u64, String>> {
    Box::pin(async move {
        super::super::super::sqlserver::query_on_locked_entry(entry, sql)
            .await
            .map(|r| r.rows_affected)
    })
}

pub async fn ss_insert_rows_impl(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
    _ss_pool: &SsPool,
) -> Result<u64, String> {
    validate_native_insert_rows(columns, rows)?;
    if rows.is_empty() {
        return Ok(0);
    }
    use super::super::super::sqlserver::{get_entry, resolve_table_target, table_write_config};
    let dedicated: SsPool =
        std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
    let password = crate::keychain::get_password(id)?;
    let effective = table_write_config(config, schema);
    let handle = get_entry(id, &dedicated, &effective, password.as_deref()).await?;
    let mut entry = handle.lock().await;
    let target = resolve_table_target(&mut entry, table).await?;
    let col_list = columns
        .iter()
        .map(|c| format!("[{}]", c.replace(']', "]]")))
        .collect::<Vec<_>>()
        .join(", ");
    let statements = rows.iter().map(|row| {
        let val_list = row
            .iter()
            .map(|v| match v {
                None => "NULL".to_string(),
                Some(s) => format!("N'{}'", s.replace('\'', "''")),
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("INSERT INTO {target} ({col_list}) VALUES ({val_list})")
    });
    run_atomic_ss_batch(&mut *entry, statements, execute_ss_batch_statement).await
}
