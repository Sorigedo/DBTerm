use super::super::super::*;

pub(in crate::commands::db_extra) struct SqliteStreamSource {
    pub(in crate::commands::db_extra) conn: sqlx::sqlite::SqliteConnection,
    pub(in crate::commands::db_extra) source_ref: String,
    pub(in crate::commands::db_extra) column_names: Vec<String>,
    pub(in crate::commands::db_extra) column_types: Vec<String>,
}

pub(in crate::commands::db_extra) fn mirror_prune_missing_sql(
    target: &str,
    key_table: &str,
    join_predicate: &str,
) -> String {
    format!(
        "DELETE FROM {target} WHERE NOT EXISTS (SELECT 1 FROM {key_table} t WHERE {join_predicate})"
    )
}

fn mirror_values_clause(row_count: usize, column_count: usize) -> String {
    let placeholders = (0..column_count)
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(", ");
    (0..row_count)
        .map(|_| format!("({placeholders})"))
        .collect::<Vec<_>>()
        .join(", ")
}

async fn execute_rows_one_by_one(
    conn: &mut sqlx::SqliteConnection,
    sql: &str,
    rows: &[Vec<Option<String>>],
) -> Result<(), sqlx::Error> {
    for row in rows {
        let mut query = sqlx::query(sql);
        for value in row {
            query = query.bind(value.as_deref());
        }
        query.execute(&mut *conn).await?;
    }
    Ok(())
}

pub(in crate::commands::db_extra) async fn open_stream_source(
    config: &ConnConfig,
    schema: &str,
    table: &str,
) -> Result<SqliteStreamSource, String> {
    use crate::commands::query::sqlite_url;
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions, Row};
    use std::str::FromStr;

    let url = sqlite_url(config)?;
    let mut conn = SqliteConnectOptions::from_str(&url)
        .map_err(|error| format!("SQLite URL 解析失败: {error}"))?
        .read_only(true)
        .busy_timeout(std::time::Duration::from_secs(30))
        .log_statements(log::LevelFilter::Off)
        .connect()
        .await
        .map_err(|error| format!("SQLite 连接失败: {error}"))?;
    let source_ref = if schema.is_empty() {
        q_dq(table)
    } else {
        format!("{}.{}", q_dq(schema), q_dq(table))
    };
    let pragma = sqlx::query(&format!("PRAGMA table_info({source_ref})"))
        .fetch_all(&mut conn)
        .await
        .map_err(|error| format!("读取源表结构失败: {error}"))?;
    let column_names = pragma
        .iter()
        .filter_map(|row| row.try_get::<String, _>("name").ok())
        .collect::<Vec<_>>();
    let column_types = pragma
        .iter()
        .filter_map(|row| row.try_get::<String, _>("type").ok())
        .collect::<Vec<_>>();
    if column_names.is_empty() {
        return Err("无法确定源表列，迁移中止".into());
    }
    Ok(SqliteStreamSource {
        conn,
        source_ref,
        column_names,
        column_types,
    })
}

pub(in crate::commands::db_extra) async fn recover_stream_result(
    result: Result<MigrateResult, String>,
    config: &ConnConfig,
    backup: Option<String>,
    target: Option<String>,
    target_name: &str,
) -> Result<MigrateResult, String> {
    let (backup, target) = match (backup, target) {
        (Some(backup), Some(target)) => (backup, target),
        _ => return result,
    };
    use crate::commands::query::sqlite_url;
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions};
    use std::str::FromStr;
    if let Ok(url) = sqlite_url(config) {
        if let Ok(options) = SqliteConnectOptions::from_str(&url) {
            if let Ok(mut conn) = options
                .log_statements(log::LevelFilter::Off)
                .connect()
                .await
            {
                if result.is_ok() {
                    let _ = sqlx::query(&format!("DROP TABLE IF EXISTS {backup}"))
                        .execute(&mut conn)
                        .await;
                } else {
                    let _ = sqlx::query(&format!("DROP TABLE IF EXISTS {target}"))
                        .execute(&mut conn)
                        .await;
                    let _ = sqlx::query(&format!(
                        "ALTER TABLE {backup} RENAME TO {}",
                        q_dq(target_name)
                    ))
                    .execute(&mut conn)
                    .await;
                }
            }
        }
    }
    result
}

pub(in crate::commands::db_extra) fn sqlite_row_to_strings(
    row: &sqlx::sqlite::SqliteRow,
) -> Vec<Option<String>> {
    use sqlx::Row;
    let n = row.columns().len();
    (0..n)
        .map(|i| {
            if let Ok(v) = row.try_get::<Option<String>, _>(i) {
                return v;
            }
            if let Ok(v) = row.try_get::<Option<i64>, _>(i) {
                return v.map(|n| n.to_string());
            }
            if let Ok(v) = row.try_get::<Option<f64>, _>(i) {
                return v.map(|n| n.to_string());
            }
            if let Ok(v) = row.try_get::<Option<Vec<u8>>, _>(i) {
                // 0x 前缀与其他函数保持一致，sql_escape_value 依赖此前缀识别 hex 字面量
                return v.map(|b| format!("0x{}", hex::encode(b)));
            }
            None
        })
        .collect()
}

pub(in crate::commands::db_extra) fn stream_rows<'a>(
    conn: &'a mut sqlx::sqlite::SqliteConnection,
    sql: &'a str,
) -> futures::stream::BoxStream<'a, Result<Vec<Option<String>>, sqlx::Error>> {
    use futures::{StreamExt, TryStreamExt};
    sqlx::query(sql)
        .fetch(conn)
        .map_ok(|row| sqlite_row_to_strings(&row))
        .boxed()
}

pub(in crate::commands::db_extra) fn map_sqlite_type(mysql_type: &str) -> &'static str {
    let upper = mysql_type.to_uppercase();
    let base = upper.split('(').next().unwrap_or("").trim();
    match base {
        "INT" | "TINYINT" | "SMALLINT" | "MEDIUMINT" | "BIGINT" | "INT2" | "INT4" | "INT8"
        | "INTEGER" | "BOOLEAN" | "BOOL" => "INTEGER",
        "FLOAT" | "DOUBLE" | "FLOAT4" | "FLOAT8" | "REAL" | "DOUBLE PRECISION" => "REAL",
        "DECIMAL" | "NUMERIC" => "NUMERIC",
        "BYTEA" | "BINARY" | "VARBINARY" | "TINYBLOB" | "BLOB" | "MEDIUMBLOB" | "LONGBLOB" => {
            "BLOB"
        }
        _ => "TEXT",
    }
}

pub(in crate::commands::db_extra) async fn create_sqlite_table_mapped(
    conn: &mut sqlx::sqlite::SqliteConnection,
    tbl: &str,
    col_names: &[String],
    col_types: &[String],
    src_type: &ConnType,
) -> Result<(), String> {
    let cols: Vec<String> = col_names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let raw_type = col_types.get(i).map(|s| s.as_str()).unwrap_or("");
            let sqlite_type = match src_type {
                ConnType::Sqlite => {
                    if raw_type.is_empty() {
                        "TEXT"
                    } else {
                        raw_type
                    }
                }
                _ => map_sqlite_type(raw_type),
            };
            format!("  {} {}", q_dq(name), sqlite_type)
        })
        .collect();
    let sql = format!("CREATE TABLE {} (\n{}\n)", tbl, cols.join(",\n"));
    sqlx::query(&sql)
        .execute(conn)
        .await
        .map_err(|e| format!("创建 SQLite 目标表失败: {e}"))?;
    Ok(())
}

pub(in crate::commands::db_extra) async fn migrate_mirror_shadow(
    src_config: &ConnConfig,
    src_id: &str,
    src_schema: &str,
    src_table: &str,
    dst_config: &ConnConfig,
    _dst_pwd: Option<&str>,
    dst_id: &str,
    _dst_schema: &str,
    dst_table: &str,
    strategy: &str,
    target_exists: bool,
    sel_cols: Option<&[String]>,
    col_names: &[String],
    col_types: &[String],
    all_rows: &[Vec<Option<String>>],
    batch: usize,
    total_rows: u64,
    emit_progress: &(dyn Fn(&str, u64, u64) + Send + Sync),
    start: std::time::Instant,
) -> Result<MigrateResult, String> {
    use sqlx::Row;

    use crate::commands::query::sqlite_url;
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions};
    use std::str::FromStr;
    let url = sqlite_url(dst_config)?;
    let opts2 = SqliteConnectOptions::from_str(&url)
        .map_err(|e| format!("SQLite URL 解析失败: {e}"))?
        .busy_timeout(std::time::Duration::from_secs(30))
        .log_statements(log::LevelFilter::Off);
    let mut conn = opts2
        .connect()
        .await
        .map_err(|e| format!("SQLite 连接失败: {e}"))?;
    let dst_q = q_dq(dst_table);
    let src_qq = if src_schema.is_empty() {
        q_dq(src_table)
    } else {
        format!("{}.{}", q_dq(src_schema), q_dq(src_table))
    };
    let col_list = col_names
        .iter()
        .map(|c| q_dq(c))
        .collect::<Vec<_>>()
        .join(", ");
    let n_cols = col_names.len();
    let row_ph = (0..n_cols).map(|_| "?").collect::<Vec<_>>().join(", ");
    let same_conn = sel_cols.is_none() && src_id == dst_id;
    let mut migrated_rows: u64 = 0;
    let mut errors: Vec<String> = vec![];

    if strategy == "shadow" {
        let shadow = format!("{dst_table}__dbterm_shadow");
        validate_ident(&shadow)?;
        let shadow_q = q_dq(&shadow);
        let _ = sqlx::query(&format!("DROP TABLE IF EXISTS {shadow_q}"))
            .execute(&mut conn)
            .await;
        if same_conn {
            sqlx::query(&format!(
                "CREATE TABLE {shadow_q} AS SELECT * FROM {src_qq} WHERE 0"
            ))
            .execute(&mut conn)
            .await
            .map_err(|e| format!("创建影子表失败: {e}"))?;
        } else {
            create_sqlite_table_mapped(
                &mut conn,
                &shadow_q,
                col_names,
                col_types,
                &src_config.conn_type,
            )
            .await?;
        }
        let max_batch_rows = ((999 / n_cols.max(1)).max(1)).min(batch.max(1));
        for chunk in super::super::bounded_migration_row_chunks(
            all_rows,
            max_batch_rows,
            super::super::MAX_MIGRATION_SQL_BATCH_BYTES,
        ) {
            let values = mirror_values_clause(chunk.len(), n_cols);
            let sql = format!("INSERT INTO {shadow_q} ({col_list}) VALUES {values}");
            let mut query = sqlx::query(&sql);
            for row in chunk {
                for value in row {
                    query = query.bind(value.as_deref());
                }
            }
            if let Err(error) = query.execute(&mut conn).await {
                let _ = sqlx::query(&format!("DROP TABLE IF EXISTS {shadow_q}"))
                    .execute(&mut conn)
                    .await;
                return Err(format!("影子表写入失败: {error}"));
            }
            migrated_rows += chunk.len() as u64;
            emit_progress("migrating", total_rows, migrated_rows);
        }
        let mut swap_err: Option<String> = None;
        if let Err(e) = sqlx::query("BEGIN").execute(&mut conn).await {
            swap_err = Some(e.to_string());
        }
        if swap_err.is_none() && target_exists {
            if let Err(e) = sqlx::query(&format!("DROP TABLE {dst_q}"))
                .execute(&mut conn)
                .await
            {
                swap_err = Some(e.to_string());
            }
        }
        if swap_err.is_none() {
            if let Err(e) = sqlx::query(&format!("ALTER TABLE {shadow_q} RENAME TO {dst_q}"))
                .execute(&mut conn)
                .await
            {
                swap_err = Some(e.to_string());
            }
        }
        if swap_err.is_none() {
            if let Err(e) = sqlx::query("COMMIT").execute(&mut conn).await {
                swap_err = Some(e.to_string());
            }
        }
        if let Some(e) = swap_err {
            let _ = sqlx::query("ROLLBACK").execute(&mut conn).await;
            let _ = sqlx::query(&format!("DROP TABLE IF EXISTS {shadow_q}"))
                .execute(&mut conn)
                .await;
            return Err(format!("原子切换失败: {e}"));
        }
    } else {
        // 镜像同步
        if !target_exists {
            if same_conn {
                sqlx::query(&format!(
                    "CREATE TABLE {dst_q} AS SELECT * FROM {src_qq} WHERE 0"
                ))
                .execute(&mut conn)
                .await
                .map_err(|e| format!("创建目标表失败: {e}"))?;
            } else {
                create_sqlite_table_mapped(
                    &mut conn,
                    &dst_q,
                    col_names,
                    col_types,
                    &src_config.conn_type,
                )
                .await?;
            }
        }
        let pk: Vec<String> = sqlx::query(&format!("PRAGMA table_info({dst_q})"))
            .fetch_all(&mut conn)
            .await
            .ok()
            .map(|rs| {
                let mut v: Vec<(i64, String)> = rs
                    .iter()
                    .filter_map(|r| {
                        let o = r.try_get::<i64, _>("pk").ok()?;
                        if o > 0 {
                            Some((o, r.try_get::<String, _>("name").ok()?))
                        } else {
                            None
                        }
                    })
                    .collect();
                v.sort_by_key(|(o, _)| *o);
                v.into_iter().map(|(_, n)| n).collect()
            })
            .unwrap_or_default();
        if pk.is_empty() {
            return Err("镜像同步要求目标表有主键（用于识别并删除源中已删除的行）".into());
        }
        let pk_idx: Vec<usize> = match pk
            .iter()
            .map(|p| col_names.iter().position(|c| c == p))
            .collect()
        {
            Some(v) => v,
            None => return Err("镜像同步要求迁移列包含全部主键列".into()),
        };
        let pk_set: std::collections::HashSet<&String> = pk.iter().collect();
        let conflict_target = pk.iter().map(|c| q_dq(c)).collect::<Vec<_>>().join(", ");
        let sets = col_names
            .iter()
            .filter(|c| !pk_set.contains(*c))
            .map(|c| {
                let qc = q_dq(c);
                format!("{qc}=excluded.{qc}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let suffix = if sets.is_empty() {
            format!(" ON CONFLICT ({conflict_target}) DO NOTHING")
        } else {
            format!(" ON CONFLICT ({conflict_target}) DO UPDATE SET {sets}")
        };
        let upsert_sql = format!("INSERT INTO {dst_q} ({col_list}) VALUES ({row_ph}){suffix}");
        let requires_row_writes: i64 = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='trigger' AND lower(tbl_name)=lower(?) UNION ALL SELECT 1 FROM pragma_foreign_key_list(?))",
        )
        .bind(dst_table)
        .bind(dst_table)
        .fetch_one(&mut conn)
        .await
        .unwrap_or(1);
        let max_batch_rows = ((999 / n_cols.max(1)).max(1)).min(batch.max(1));
        for chunk in super::super::bounded_migration_row_chunks(
            all_rows,
            max_batch_rows,
            super::super::MAX_MIGRATION_SQL_BATCH_BYTES,
        ) {
            if requires_row_writes != 0 {
                execute_rows_one_by_one(&mut conn, &upsert_sql, chunk)
                    .await
                    .map_err(|e| format!("镜像写入失败: {e}"))?;
            } else {
                let values = mirror_values_clause(chunk.len(), n_cols);
                let batch_sql = format!("INSERT INTO {dst_q} ({col_list}) VALUES {values}{suffix}");
                let mut query = sqlx::query(&batch_sql);
                for row in chunk {
                    for value in row {
                        query = query.bind(value.as_deref());
                    }
                }
                match query.execute(&mut conn).await {
                    Ok(_) => {}
                    Err(sqlx::Error::Database(_)) => {
                        execute_rows_one_by_one(&mut conn, &upsert_sql, chunk)
                            .await
                            .map_err(|e| format!("镜像写入失败: {e}"))?;
                    }
                    Err(error) => return Err(format!("镜像写入失败: {error}")),
                }
            }
            migrated_rows += chunk.len() as u64;
            emit_progress("migrating", total_rows, migrated_rows);
        }
        if all_rows.is_empty() {
            if let Err(e) = sqlx::query(&format!("DELETE FROM {dst_q}"))
                .execute(&mut conn)
                .await
            {
                errors.push(format!("删除孤立行失败: {e}"));
            }
        } else {
            let pk_cols_q = pk.iter().map(|c| q_dq(c)).collect::<Vec<_>>().join(", ");
            let tmp = "_dbterm_mirror_pk";
            let _ = sqlx::query(&format!("DROP TABLE IF EXISTS {tmp}"))
                .execute(&mut conn)
                .await;
            if let Err(e) = sqlx::query(&format!(
                "CREATE TEMP TABLE {tmp} AS SELECT {pk_cols_q} FROM {dst_q} WHERE 0"
            ))
            .execute(&mut conn)
            .await
            {
                errors.push(format!("创建主键临时表失败，跳过删除孤立行: {e}"));
            } else {
                let mut ok = true;
                let max_pk_rows = ((999 / pk.len().max(1)).max(1)).min(batch.max(1));
                for chunk in super::super::bounded_migration_row_chunks(
                    all_rows,
                    max_pk_rows,
                    super::super::MAX_MIGRATION_SQL_BATCH_BYTES,
                ) {
                    let values = mirror_values_clause(chunk.len(), pk.len());
                    let sql = format!("INSERT INTO {tmp} ({pk_cols_q}) VALUES {values}");
                    let mut query = sqlx::query(&sql);
                    for row in chunk {
                        for &i in &pk_idx {
                            query = query.bind(row[i].as_deref());
                        }
                    }
                    if let Err(error) = query.execute(&mut conn).await {
                        errors.push(format!("收集源主键失败: {error}"));
                        ok = false;
                        break;
                    }
                }
                if ok {
                    // SQLite 子查询用表名限定外层列，避免依赖 DELETE 别名（旧版本不支持）
                    let on = pk
                        .iter()
                        .map(|c| {
                            let qc = q_dq(c);
                            format!("t.{qc}={dst_q}.{qc}")
                        })
                        .collect::<Vec<_>>()
                        .join(" AND ");
                    let del = super::sqlite::mirror_prune_missing_sql(&dst_q, tmp, &on);
                    if let Err(e) = sqlx::query(&del).execute(&mut conn).await {
                        errors.push(format!("删除孤立行失败: {e}"));
                    }
                }
                let _ = sqlx::query(&format!("DROP TABLE IF EXISTS {tmp}"))
                    .execute(&mut conn)
                    .await;
            }
        }
    }
    emit_progress("done", total_rows, migrated_rows);
    return Ok(MigrateResult {
        total_rows,
        migrated_rows,
        skipped_rows: 0,
        failed_rows: 0,
        elapsed_ms: start.elapsed().as_millis() as u64,
        errors,
    });
}

pub(in crate::commands::db_extra) async fn migrate_shadow_stream(
    src_config: &ConnConfig,
    src_id: &str,
    src_schema: &str,
    src_table: &str,
    dst_config: &ConnConfig,
    dst_id: &str,
    dst_table: &str,
    target_exists: bool,
    selected_columns: Option<&[String]>,
    col_names: &[String],
    col_types: &[String],
    batch: usize,
    total_estimate: u64,
    mut rows: futures::stream::BoxStream<'_, Result<Vec<Option<String>>, sqlx::Error>>,
    emit_progress: &(dyn Fn(&str, u64, u64) + Send + Sync),
    start: std::time::Instant,
) -> Result<MigrateResult, String> {
    use futures::TryStreamExt;
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions};
    use std::str::FromStr;

    let url = crate::commands::query::sqlite_url(dst_config)?;
    let mut conn = SqliteConnectOptions::from_str(&url)
        .map_err(|error| format!("SQLite URL 解析失败: {error}"))?
        .busy_timeout(std::time::Duration::from_secs(30))
        .log_statements(log::LevelFilter::Off)
        .connect()
        .await
        .map_err(|error| format!("SQLite 连接失败: {error}"))?;
    let shadow_name = format!("{dst_table}__dbterm_shadow");
    validate_ident(&shadow_name)?;
    let shadow = q_dq(&shadow_name);
    let target = q_dq(dst_table);
    let source = if src_schema.is_empty() {
        q_dq(src_table)
    } else {
        format!("{}.{}", q_dq(src_schema), q_dq(src_table))
    };
    let columns = col_names
        .iter()
        .map(|column| q_dq(column))
        .collect::<Vec<_>>()
        .join(", ");
    let same_conn = selected_columns.is_none() && src_id == dst_id;
    let _ = sqlx::query(&format!("DROP TABLE IF EXISTS {shadow}"))
        .execute(&mut conn)
        .await;
    if same_conn {
        sqlx::query(&format!(
            "CREATE TABLE {shadow} AS SELECT * FROM {source} WHERE 0"
        ))
        .execute(&mut conn)
        .await
        .map_err(|error| format!("创建影子表失败: {error}"))?;
    } else {
        create_sqlite_table_mapped(
            &mut conn,
            &shadow,
            col_names,
            col_types,
            &src_config.conn_type,
        )
        .await?;
    }

    let max_batch_rows = ((999 / col_names.len().max(1)).max(1)).min(batch.max(1));
    let mut migrated_rows = 0u64;
    let mut source_error = None;
    let mut source_done = false;
    const MAX_STREAM_BATCH_BYTES: usize = 8 * 1024 * 1024;
    loop {
        let mut chunk = Vec::with_capacity(max_batch_rows);
        let mut chunk_bytes = 0usize;
        while chunk.len() < max_batch_rows
            && (chunk.is_empty() || chunk_bytes < MAX_STREAM_BATCH_BYTES)
        {
            match rows.try_next().await {
                Ok(Some(row)) => {
                    if row.len() != col_names.len() {
                        source_error = Some("源行字段数与影子表列数不一致".to_string());
                        break;
                    }
                    chunk_bytes = chunk_bytes.saturating_add(
                        row.iter()
                            .map(|value| {
                                std::mem::size_of::<Option<String>>()
                                    + value.as_ref().map_or(0, String::len)
                            })
                            .sum::<usize>(),
                    );
                    chunk.push(row);
                }
                Ok(None) => {
                    source_done = true;
                    break;
                }
                Err(error) => {
                    source_error = Some(format!("读取源数据失败: {error}"));
                    break;
                }
            }
        }
        if source_error.is_some() {
            break;
        }
        if !chunk.is_empty() {
            let values = mirror_values_clause(chunk.len(), col_names.len());
            let insert = format!("INSERT INTO {shadow} ({columns}) VALUES {values}");
            let mut query = sqlx::query(&insert);
            for row in &chunk {
                for value in row {
                    query = query.bind(value.as_deref());
                }
            }
            if let Err(error) = query.execute(&mut conn).await {
                source_error = Some(format!("影子表写入失败: {error}"));
                break;
            }
        }
        migrated_rows += chunk.len() as u64;
        emit_progress("migrating", total_estimate, migrated_rows);
        if source_done {
            break;
        }
    }
    if let Some(error) = source_error {
        let _ = sqlx::query(&format!("DROP TABLE IF EXISTS {shadow}"))
            .execute(&mut conn)
            .await;
        return Err(error);
    }

    let mut swap_error = None;
    if let Err(error) = sqlx::query("BEGIN").execute(&mut conn).await {
        swap_error = Some(error.to_string());
    }
    if swap_error.is_none() && target_exists {
        if let Err(error) = sqlx::query(&format!("DROP TABLE {target}"))
            .execute(&mut conn)
            .await
        {
            swap_error = Some(error.to_string());
        }
    }
    if swap_error.is_none() {
        if let Err(error) = sqlx::query(&format!("ALTER TABLE {shadow} RENAME TO {target}"))
            .execute(&mut conn)
            .await
        {
            swap_error = Some(error.to_string());
        }
    }
    if swap_error.is_none() {
        if let Err(error) = sqlx::query("COMMIT").execute(&mut conn).await {
            swap_error = Some(error.to_string());
        }
    }
    if let Some(error) = swap_error {
        let _ = sqlx::query("ROLLBACK").execute(&mut conn).await;
        let _ = sqlx::query(&format!("DROP TABLE IF EXISTS {shadow}"))
            .execute(&mut conn)
            .await;
        return Err(format!("原子切换失败: {error}"));
    }
    emit_progress("done", migrated_rows, migrated_rows);
    Ok(MigrateResult {
        total_rows: migrated_rows,
        migrated_rows,
        skipped_rows: 0,
        failed_rows: 0,
        elapsed_ms: start.elapsed().as_millis() as u64,
        errors: Vec::new(),
    })
}

pub(in crate::commands::db_extra) async fn target_table_exists(
    config: &ConnConfig,
    table: &str,
) -> Result<bool, String> {
    use crate::commands::query::sqlite_url;
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions};
    use std::str::FromStr;
    let url = sqlite_url(config)?;
    let options = SqliteConnectOptions::from_str(&url)
        .map_err(|e| format!("SQLite URL 解析失败: {e}"))?
        .busy_timeout(std::time::Duration::from_secs(10))
        .log_statements(log::LevelFilter::Off);
    let mut conn = options
        .connect()
        .await
        .map_err(|e| format!("SQLite 连接失败: {e}"))?;
    Ok(
        sqlx::query(&format!("SELECT 1 FROM {} LIMIT 1", q_dq(table)))
            .fetch_optional(&mut conn)
            .await
            .is_ok(),
    )
}

fn buffered_select_sql(
    schema: &str,
    table: &str,
    selected_columns: Option<&[String]>,
    where_sql: &str,
    limit_sql: &str,
) -> String {
    let source = if schema.is_empty() {
        q_dq(table)
    } else {
        format!("{}.{}", q_dq(schema), q_dq(table))
    };
    let projection = selected_columns
        .map(|columns| {
            columns
                .iter()
                .map(|column| q_dq(column))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_else(|| "*".to_string());
    format!("SELECT {projection} FROM {source}{where_sql}{limit_sql}")
}

pub(in crate::commands::db_extra) fn stream_select_sql(
    source: &str,
    column_names: &[String],
    where_sql: &str,
    limit_sql: &str,
) -> String {
    let projection = column_names
        .iter()
        .map(|column| q_dq(column))
        .collect::<Vec<_>>()
        .join(", ");
    format!("SELECT {projection} FROM {source}{where_sql}{limit_sql}")
}

pub(in crate::commands::db_extra) async fn read_buffered_source(
    config: &ConnConfig,
    schema: &str,
    table: &str,
    selected_columns: Option<&[String]>,
    where_sql: &str,
    limit_sql: &str,
) -> Result<
    (
        Vec<String>,
        Vec<Vec<Option<String>>>,
        Vec<String>,
        Vec<String>,
    ),
    String,
> {
    use crate::commands::query::sqlite_url;
    use sqlx::{sqlite::SqliteConnectOptions, Column, ConnectOptions, Row};
    use std::str::FromStr;

    let url = sqlite_url(config)?;
    let options = SqliteConnectOptions::from_str(&url)
        .map_err(|error| format!("SQLite URL 解析失败: {error}"))?
        .read_only(true)
        .busy_timeout(std::time::Duration::from_secs(10))
        .log_statements(log::LevelFilter::Off);
    let mut conn = options
        .connect()
        .await
        .map_err(|error| format!("SQLite 连接失败: {error}"))?;
    let mut meta_names = Vec::new();
    let mut col_types = Vec::new();
    if let Ok(pragma_rows) = sqlx::query(&format!(
        "PRAGMA {}.table_info({})",
        if schema.is_empty() {
            "main".to_string()
        } else {
            q_dq(schema)
        },
        q_dq(table)
    ))
    .fetch_all(&mut conn)
    .await
    {
        meta_names = pragma_rows
            .iter()
            .filter_map(|row| row.try_get::<String, _>(1).ok())
            .collect();
        col_types = pragma_rows
            .iter()
            .filter_map(|row| row.try_get::<String, _>(2).ok())
            .collect();
    }
    let sql = buffered_select_sql(schema, table, selected_columns, where_sql, limit_sql);
    let rows = sqlx::query(&sql)
        .fetch_all(&mut conn)
        .await
        .map_err(|error| format!("读取源数据失败: {error}"))?;
    let columns = rows
        .first()
        .map(|row| {
            row.columns()
                .iter()
                .map(|column| column.name().to_string())
                .collect()
        })
        .unwrap_or_default();
    let values = rows.iter().map(sqlite_row_to_strings).collect();
    Ok((columns, values, meta_names, col_types))
}

pub(in crate::commands::db_extra) async fn create_target_structure(
    config: &ConnConfig,
    table: &str,
    backup_first: bool,
    timestamp: u128,
    col_names: &[String],
    col_types: &[String],
    source_type: &ConnType,
) -> Result<(), String> {
    use crate::commands::query::sqlite_url;
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions};
    use std::str::FromStr;

    let url = sqlite_url(config)?;
    let options = SqliteConnectOptions::from_str(&url)
        .map_err(|error| format!("SQLite URL 解析失败: {error}"))?
        .busy_timeout(std::time::Duration::from_secs(10))
        .log_statements(log::LevelFilter::Off);
    let mut conn = options
        .connect()
        .await
        .map_err(|error| format!("SQLite 连接失败: {error}"))?;
    let target = q_dq(table);
    if backup_first {
        let backup_name = format!("__mig_bak_{table}_{timestamp}");
        let backup = q_dq(&backup_name);
        let _ = sqlx::query(&format!("DROP TABLE IF EXISTS {backup}"))
            .execute(&mut conn)
            .await;
        sqlx::query(&format!("ALTER TABLE {target} RENAME TO {backup}"))
            .execute(&mut conn)
            .await
            .map_err(|error| format!("备份旧表失败: {error}"))?;
        if let Err(error) =
            create_sqlite_table_mapped(&mut conn, &target, col_names, col_types, source_type).await
        {
            let _ = sqlx::query(&format!("ALTER TABLE {backup} RENAME TO {}", q_dq(table)))
                .execute(&mut conn)
                .await;
            return Err(error);
        }
        let _ = sqlx::query(&format!("DROP TABLE IF EXISTS {backup}"))
            .execute(&mut conn)
            .await;
    } else {
        create_sqlite_table_mapped(&mut conn, &target, col_names, col_types, source_type).await?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(in crate::commands::db_extra) async fn write_buffered_target(
    config: &ConnConfig,
    table: &str,
    col_names: &[String],
    rows: &[Vec<Option<String>>],
    batch_size: usize,
    conflict: &str,
    use_transaction: bool,
    disable_fk: bool,
    clear_before_insert: bool,
    skip_errors: bool,
    total_rows: u64,
    emit: &(dyn Fn(&str, u64, u64) + Send + Sync),
) -> Result<(u64, u64, Vec<String>), String> {
    use crate::commands::query::sqlite_url;
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions};
    use std::str::FromStr;

    let url = sqlite_url(config)?;
    let options = SqliteConnectOptions::from_str(&url)
        .map_err(|error| format!("SQLite URL 解析失败: {error}"))?
        .busy_timeout(std::time::Duration::from_secs(30))
        .log_statements(log::LevelFilter::Off);
    let mut conn = options
        .connect()
        .await
        .map_err(|error| format!("SQLite 连接失败: {error}"))?;
    let target = q_dq(table);
    let columns = col_names
        .iter()
        .map(|column| q_dq(column))
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = (0..col_names.len())
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(", ");
    let verb = match conflict {
        "ignore" => "INSERT OR IGNORE INTO",
        "upsert" => "INSERT OR REPLACE INTO",
        _ => "INSERT INTO",
    };
    if disable_fk {
        let _ = sqlx::query("PRAGMA foreign_keys=OFF")
            .execute(&mut conn)
            .await;
    }
    if use_transaction {
        sqlx::query("BEGIN")
            .execute(&mut conn)
            .await
            .map_err(|error| format!("开启事务失败: {error}"))?;
    }
    if clear_before_insert {
        if let Err(error) = sqlx::query(&format!("DELETE FROM {target}"))
            .execute(&mut conn)
            .await
        {
            if use_transaction {
                let _ = sqlx::query("ROLLBACK").execute(&mut conn).await;
            }
            if disable_fk {
                let _ = sqlx::query("PRAGMA foreign_keys=ON")
                    .execute(&mut conn)
                    .await;
            }
            return Err(format!("清空目标表失败: {error}"));
        }
    }

    let mut migrated = 0;
    let mut failed = 0;
    let mut errors = Vec::new();
    for chunk in rows.chunks(batch_size.max(1)) {
        for row in chunk {
            let sql = format!("{verb} {target} ({columns}) VALUES ({placeholders})");
            let mut query = sqlx::query(&sql);
            for value in row {
                query = query.bind(value.as_deref());
            }
            match query.execute(&mut conn).await {
                Ok(_) => migrated += 1,
                Err(error) if skip_errors && !use_transaction => {
                    failed += 1;
                    if errors.len() < 50 {
                        errors.push(format!("行写入失败: {error}"));
                    }
                }
                Err(error) => {
                    if use_transaction {
                        let _ = sqlx::query("ROLLBACK").execute(&mut conn).await;
                    }
                    if disable_fk {
                        let _ = sqlx::query("PRAGMA foreign_keys=ON")
                            .execute(&mut conn)
                            .await;
                    }
                    return Err(format!("SQLite 写入失败: {error}"));
                }
            }
        }
        emit("migrating", total_rows, migrated);
    }
    if use_transaction {
        sqlx::query("COMMIT")
            .execute(&mut conn)
            .await
            .map_err(|error| format!("提交事务失败: {error}"))?;
    }
    if disable_fk {
        let _ = sqlx::query("PRAGMA foreign_keys=ON")
            .execute(&mut conn)
            .await;
    }
    Ok((migrated, failed, errors))
}

#[allow(clippy::too_many_arguments)]
pub(in crate::commands::db_extra) async fn open_stream_target(
    config: &ConnConfig,
    _schema: &str,
    table: &str,
    strategy: &str,
    do_structure: bool,
    clear_before_insert: bool,
    disable_fk: bool,
    use_transaction: bool,
    col_names: &[String],
    col_types: &[String],
    can_like: bool,
    source_like_ref: &str,
    source_type: &ConnType,
) -> Result<Option<DstSetup>, String> {
    use crate::commands::query::sqlite_url;
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions};
    use std::str::FromStr;

    let url = sqlite_url(config)?;
    let mut conn = SqliteConnectOptions::from_str(&url)
        .map_err(|error| format!("SQLite URL 解析失败: {error}"))?
        .busy_timeout(std::time::Duration::from_secs(30))
        .log_statements(log::LevelFilter::Off)
        .connect()
        .await
        .map_err(|error| format!("SQLite 连接失败: {error}"))?;
    let target = q_dq(table);
    let exists = sqlx::query(&format!("SELECT 1 FROM {target} LIMIT 1"))
        .fetch_optional(&mut conn)
        .await
        .is_ok();
    if strategy == "skip" && exists {
        return Ok(None);
    }
    if (strategy == "truncate" || (strategy == "append" && !do_structure)) && !exists {
        return Err(format!(
            "目标表不存在，{}策略要求目标表已存在",
            if strategy == "truncate" {
                "截断"
            } else {
                "追加"
            }
        ));
    }

    let need_ddl = do_structure && (strategy == "replace" || (strategy == "skip" && !exists));
    let mut backup_ref = None;
    if need_ddl {
        if strategy == "replace" && exists {
            let timestamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            let backup_name = format!("__mig_bak_{table}_{timestamp}");
            let backup = q_dq(&backup_name);
            let backup_exists: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
            )
            .bind(&backup_name)
            .fetch_one(&mut conn)
            .await
            .map_err(|error| format!("无法确认迁移备份名是否空闲，未触碰原表: {error}"))?;
            if backup_exists {
                return Err(format!(
                    "迁移备份表 {backup} 已存在；为保护旧数据，拒绝删除或覆盖"
                ));
            }
            sqlx::query(&format!(
                "ALTER TABLE {target} RENAME TO {}",
                q_dq(&backup_name)
            ))
            .execute(&mut conn)
            .await
            .map_err(|error| format!("备份旧表失败: {error}"))?;
            backup_ref = Some(backup);
        }
        let create_result = if can_like {
            sqlx::query(&format!(
                "CREATE TABLE {target} AS SELECT * FROM {source_like_ref} WHERE 0"
            ))
            .execute(&mut conn)
            .await
            .map(|_| ())
            .map_err(|error| format!("创建目标表失败: {error}"))
        } else {
            create_sqlite_table_mapped(&mut conn, &target, col_names, col_types, source_type).await
        };
        if let Err(error) = create_result {
            if let Some(backup) = &backup_ref {
                let _ = sqlx::query(&format!("ALTER TABLE {backup} RENAME TO {}", q_dq(table)))
                    .execute(&mut conn)
                    .await;
            }
            return Err(error);
        }
    }
    if disable_fk {
        let _ = sqlx::query("PRAGMA foreign_keys=OFF")
            .execute(&mut conn)
            .await;
    }
    if use_transaction {
        sqlx::query("BEGIN")
            .execute(&mut conn)
            .await
            .map_err(|error| format!("开启事务失败: {error}"))?;
    }
    if clear_before_insert {
        sqlx::query(&format!("DELETE FROM {target}"))
            .execute(&mut conn)
            .await
            .map_err(|error| format!("清空目标表失败: {error}"))?;
    }
    let requires_row_writes: bool = sqlx::query_scalar(
        r#"WITH target(name) AS (SELECT replace(substr(?, 2, length(?) - 2), '""', '"')) SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='trigger' AND lower(tbl_name)=lower((SELECT name FROM target)) UNION ALL SELECT 1 FROM pragma_foreign_key_list((SELECT name FROM target)))"#,
    )
    .bind(&target)
    .bind(&target)
    .fetch_one(&mut conn)
    .await
    .unwrap_or(true);
    Ok(Some(DstSetup {
        dst: StreamDst::Lite(conn),
        dst_q: target.clone(),
        pg_pk: vec![],
        bak_q: backup_ref,
        orig_q: Some(target),
        publication: None,
        pg_created_oid: None,
        verify_all_rows: false,
        requires_row_writes,
        mysql_numeric_columns: vec![],
    }))
}

pub(in crate::commands::db_extra) async fn write_stream_chunk(
    conn: &mut sqlx::sqlite::SqliteConnection,
    target: &str,
    col_names: &[String],
    conflict: &str,
    skip_errors: bool,
    requires_row_writes: bool,
    chunk: &[Vec<Option<String>>],
) -> Result<(u64, u64), String> {
    let columns = col_names
        .iter()
        .map(|column| q_dq(column))
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = (0..col_names.len())
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(", ");
    let verb = match conflict {
        "ignore" => "INSERT OR IGNORE INTO",
        "upsert" => "INSERT OR REPLACE INTO",
        _ => "INSERT INTO",
    };
    if !requires_row_writes && !skip_errors && !chunk.is_empty() {
        let max_rows = (999 / col_names.len().max(1)).max(1);
        let mut succeeded = 0;
        for rows in chunk.chunks(max_rows) {
            let values = mirror_values_clause(rows.len(), col_names.len());
            let sql = format!("{verb} {target} ({columns}) VALUES {values}");
            let mut query = sqlx::query(&sql);
            for row in rows {
                for value in row {
                    query = query.bind(value.as_deref());
                }
            }
            sqlx::query("SAVEPOINT dbterm_stream_batch")
                .execute(&mut *conn)
                .await
                .map_err(|error| format!("建立批次回滚点失败: {error}"))?;
            match query.execute(&mut *conn).await {
                Ok(_) => {
                    sqlx::query("RELEASE SAVEPOINT dbterm_stream_batch")
                        .execute(&mut *conn)
                        .await
                        .map_err(|error| format!("释放批次回滚点失败: {error}"))?;
                    succeeded += rows.len() as u64;
                    continue;
                }
                Err(_) => {
                    sqlx::query("ROLLBACK TO SAVEPOINT dbterm_stream_batch")
                        .execute(&mut *conn)
                        .await
                        .map_err(|error| format!("回滚失败批次失败: {error}"))?;
                    sqlx::query("RELEASE SAVEPOINT dbterm_stream_batch")
                        .execute(&mut *conn)
                        .await
                        .map_err(|error| format!("释放批次回滚点失败: {error}"))?;
                }
            }
            for row in rows {
                let sql = format!("{verb} {target} ({columns}) VALUES ({placeholders})");
                let mut query = sqlx::query(&sql);
                for value in row {
                    query = query.bind(value.as_deref());
                }
                query
                    .execute(&mut *conn)
                    .await
                    .map_err(|error| format!("SQLite 写入失败: {error}"))?;
                succeeded += 1;
            }
        }
        return Ok((succeeded, 0));
    }
    let (mut succeeded, mut failed) = (0, 0);
    for row in chunk {
        let sql = format!("{verb} {target} ({columns}) VALUES ({placeholders})");
        let mut query = sqlx::query(&sql);
        for value in row {
            query = query.bind(value.as_deref());
        }
        match query.execute(&mut *conn).await {
            Ok(_) => succeeded += 1,
            Err(_) if skip_errors => failed += 1,
            Err(error) => return Err(format!("SQLite 写入失败: {error}")),
        }
    }
    Ok((succeeded, failed))
}

pub(in crate::commands::db_extra) async fn finish_stream_target(
    conn: &mut sqlx::sqlite::SqliteConnection,
    use_transaction: bool,
    disable_fk: bool,
) -> Result<(), String> {
    if use_transaction {
        sqlx::query("COMMIT")
            .execute(&mut *conn)
            .await
            .map_err(|error| format!("提交事务失败: {error}"))?;
    }
    if disable_fk {
        let _ = sqlx::query("PRAGMA foreign_keys=ON")
            .execute(&mut *conn)
            .await;
    }
    Ok(())
}

pub(in crate::commands::db_extra) async fn rollback_stream_target(
    conn: &mut sqlx::sqlite::SqliteConnection,
    use_transaction: bool,
    disable_fk: bool,
) {
    if use_transaction {
        let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
    }
    if disable_fk {
        let _ = sqlx::query("PRAGMA foreign_keys=ON")
            .execute(&mut *conn)
            .await;
    }
}

#[cfg(test)]
mod migration_source_sql_tests {
    use super::{
        buffered_select_sql, mirror_prune_missing_sql, mirror_values_clause, stream_select_sql,
    };

    #[test]
    fn sqlite_mirror_multirow_values_preserve_column_order() {
        assert_eq!(mirror_values_clause(2, 3), "(?, ?, ?), (?, ?, ?)");
    }

    #[test]
    fn sqlite_buffered_source_projection_is_byte_exact() {
        assert_eq!(
            buffered_select_sql(
                "archive\"db",
                "order\"items",
                Some(&["id".into(), "display name".into()]),
                " WHERE active = 1",
                " LIMIT 17",
            ),
            "SELECT \"id\", \"display name\" FROM \"archive\"\"db\".\"order\"\"items\" WHERE active = 1 LIMIT 17"
        );
        assert_eq!(
            buffered_select_sql("", "orders", None, "", ""),
            "SELECT * FROM \"orders\""
        );
    }

    #[test]
    fn sqlite_mirror_prunes_only_rows_absent_from_staged_primary_keys() {
        assert_eq!(
            mirror_prune_missing_sql(
                "\"orders\"",
                "_dbterm_mirror_pk",
                "t.id=\"orders\".id",
            ),
            "DELETE FROM \"orders\" WHERE NOT EXISTS (SELECT 1 FROM _dbterm_mirror_pk t WHERE t.id=\"orders\".id)"
        );
    }

    #[test]
    fn sqlite_stream_select_projection_is_byte_exact() {
        assert_eq!(
            stream_select_sql(
                "\"archive\".\"orders\"",
                &["id".into(), "display name".into()],
                " WHERE active = 1",
                " LIMIT 5",
            ),
            "SELECT \"id\", \"display name\" FROM \"archive\".\"orders\" WHERE active = 1 LIMIT 5"
        );
    }

    #[tokio::test]
    async fn sqlite_stream_batch_writes_and_preserves_triggered_rows() {
        use super::write_stream_chunk;
        use sqlx::{Connection, Row};

        let mut conn = sqlx::SqliteConnection::connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE target (id INTEGER PRIMARY KEY, value TEXT)")
            .execute(&mut conn)
            .await
            .unwrap();
        let columns = vec!["id".to_string(), "value".to_string()];
        let rows = vec![
            vec![Some("1".into()), Some("one".into())],
            vec![Some("2".into()), Some("two".into())],
        ];
        assert_eq!(
            write_stream_chunk(
                &mut conn,
                "\"target\"",
                &columns,
                "error",
                false,
                false,
                &rows
            )
            .await
            .unwrap(),
            (2, 0)
        );

        sqlx::query("CREATE TABLE audit (id INTEGER)")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("CREATE TRIGGER target_audit AFTER INSERT ON target BEGIN INSERT INTO audit VALUES (new.id); END")
            .execute(&mut conn)
            .await
            .unwrap();
        let triggered_rows = vec![
            vec![Some("3".into()), Some("three".into())],
            vec![Some("4".into()), Some("four".into())],
        ];
        assert_eq!(
            write_stream_chunk(
                &mut conn,
                "\"target\"",
                &columns,
                "error",
                false,
                true,
                &triggered_rows,
            )
            .await
            .unwrap(),
            (2, 0)
        );
        let audit: Vec<i64> = sqlx::query("SELECT id FROM audit ORDER BY id")
            .fetch_all(&mut conn)
            .await
            .unwrap()
            .iter()
            .map(|row| row.try_get(0).unwrap())
            .collect();
        assert_eq!(audit, vec![3, 4]);

        sqlx::query("CREATE TABLE checked_target (id INTEGER PRIMARY KEY, value TEXT CHECK (value <> 'bad'))")
            .execute(&mut conn)
            .await
            .unwrap();
        let invalid_chunk = vec![
            vec![Some("5".into()), Some("good".into())],
            vec![Some("6".into()), Some("bad".into())],
        ];
        assert!(write_stream_chunk(
            &mut conn,
            "\"checked_target\"",
            &columns,
            "error",
            false,
            true,
            &invalid_chunk,
        )
        .await
        .is_err());
        let kept_prior_success: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM checked_target WHERE id=5")
                .fetch_one(&mut conn)
                .await
                .unwrap();
        assert_eq!(kept_prior_success, 1);
    }
}

#[cfg(test)]
mod shadow_stream_tests {
    use super::{migrate_mirror_shadow, migrate_shadow_stream};
    use crate::models::ConnConfig;
    use futures::StreamExt;
    use sqlx::{ConnectOptions, Connection, Row};

    fn test_config(id: &str, path: &std::path::Path) -> ConnConfig {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": id,
            "type": "sqlite",
            "host": null,
            "port": null,
            "username": null,
            "database": null,
            "filePath": path.to_string_lossy(),
            "useSsl": false,
            "createdAt": 0,
            "updatedAt": 0
        }))
        .unwrap()
    }

    async fn prepare(path: &std::path::Path) -> sqlx::sqlite::SqliteConnection {
        let mut conn = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .connect()
            .await
            .unwrap();
        sqlx::query("CREATE TABLE orders (id INTEGER PRIMARY KEY, value TEXT)")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO orders VALUES (9, 'old')")
            .execute(&mut conn)
            .await
            .unwrap();
        conn
    }

    fn test_path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("dbterm-shadow-{}.sqlite", uuid::Uuid::new_v4()))
    }

    async fn cleanup(verify: sqlx::SqliteConnection, path: &std::path::Path) {
        verify.close().await.unwrap();
        // Windows may still hold the file while the migration connection's worker exits.
        for attempt in 0..=50 {
            match std::fs::remove_file(path) {
                Ok(()) => return,
                Err(err) if cfg!(windows) && err.raw_os_error() == Some(32) && attempt < 50 => {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                Err(err) => panic!("删除临时数据库 {} 失败: {err}", path.display()),
            }
        }
    }

    #[tokio::test]
    async fn buffered_shadow_batches_publish_all_rows_after_success() {
        let path = test_path();
        let mut verify = prepare(&path).await;
        let target_config = test_config("buffered-shadow-target", &path);
        let source_config = test_config("buffered-shadow-source", &path);
        let rows = vec![
            vec![Some("1".into()), Some("first".into())],
            vec![Some("2".into()), Some("second".into())],
            vec![Some("3".into()), Some("third".into())],
        ];
        let emit = |_: &str, _: u64, _: u64| {};
        let result = migrate_mirror_shadow(
            &source_config,
            "buffered-shadow-source",
            "",
            "orders",
            &target_config,
            None,
            "buffered-shadow-target",
            "",
            "orders",
            "shadow",
            true,
            None,
            &["id".into(), "value".into()],
            &["INTEGER".into(), "TEXT".into()],
            &rows,
            100,
            rows.len() as u64,
            &emit,
            std::time::Instant::now(),
        )
        .await
        .unwrap();

        assert_eq!(result.migrated_rows, 3);
        let actual: Vec<(i64, String)> = sqlx::query_as("SELECT id, value FROM orders ORDER BY id")
            .fetch_all(&mut verify)
            .await
            .unwrap();
        assert_eq!(
            actual,
            vec![
                (1, "first".into()),
                (2, "second".into()),
                (3, "third".into()),
            ]
        );
        let old_exists: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='orders__dbterm_shadow'",
        )
        .fetch_one(&mut verify)
        .await
        .unwrap();
        assert_eq!(old_exists, 0);
        cleanup(verify, &path).await;
    }

    #[tokio::test]
    async fn streamed_rows_publish_only_after_complete_source_and_replace_old_table() {
        let path = test_path();
        let mut verify = prepare(&path).await;
        let target_config = test_config("shadow-stream-target", &path);
        let source_config = test_config("shadow-stream-source", &path);
        let values: Vec<Result<Vec<Option<String>>, sqlx::Error>> = vec![
            Ok(vec![Some("1".into()), Some("first".into())]),
            Ok(vec![Some("2".into()), Some("second".into())]),
        ];
        let rows = futures::stream::iter(values).boxed();
        let emit = |_: &str, _: u64, _: u64| {};
        let result = migrate_shadow_stream(
            &source_config,
            "shadow-stream-source",
            "",
            "orders",
            &target_config,
            "shadow-stream-target",
            "orders",
            true,
            None,
            &["id".into(), "value".into()],
            &["INTEGER".into(), "TEXT".into()],
            1,
            0,
            rows,
            &emit,
            std::time::Instant::now(),
        )
        .await
        .unwrap();
        assert_eq!(result.total_rows, 2);
        let actual = sqlx::query("SELECT id, value FROM orders ORDER BY id")
            .fetch_all(&mut verify)
            .await
            .unwrap()
            .iter()
            .map(|row| (row.get::<i64, _>(0), row.get::<String, _>(1)))
            .collect::<Vec<_>>();
        assert_eq!(actual, vec![(1, "first".into()), (2, "second".into())]);
        cleanup(verify, &path).await;
    }

    #[tokio::test]
    async fn source_stream_error_keeps_old_table_and_removes_shadow_table() {
        let path = test_path();
        let mut verify = prepare(&path).await;
        let target_config = test_config("shadow-stream-target-error", &path);
        let source_config = test_config("shadow-stream-source-error", &path);
        let values: Vec<Result<Vec<Option<String>>, sqlx::Error>> = vec![
            Ok(vec![Some("1".into()), Some("new".into())]),
            Err(sqlx::Error::Protocol(
                "simulated source read failure".into(),
            )),
        ];
        let rows = futures::stream::iter(values).boxed();
        let emit = |_: &str, _: u64, _: u64| {};
        let result = migrate_shadow_stream(
            &source_config,
            "shadow-stream-source-error",
            "",
            "orders",
            &target_config,
            "shadow-stream-target-error",
            "orders",
            true,
            None,
            &["id".into(), "value".into()],
            &["INTEGER".into(), "TEXT".into()],
            1,
            0,
            rows,
            &emit,
            std::time::Instant::now(),
        )
        .await;
        let error = result
            .err()
            .expect("source stream error should fail migration");
        assert!(error.contains("读取源数据失败"));
        let actual: (i64, String) = sqlx::query_as("SELECT id, value FROM orders")
            .fetch_one(&mut verify)
            .await
            .unwrap();
        assert_eq!(actual, (9, "old".into()));
        let shadow_exists: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='orders__dbterm_shadow'",
        )
        .fetch_one(&mut verify)
        .await
        .unwrap();
        assert_eq!(shadow_exists, 0);
        cleanup(verify, &path).await;
    }
}
