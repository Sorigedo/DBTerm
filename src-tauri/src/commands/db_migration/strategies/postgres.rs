use super::super::super::*;

const MIRROR_TARGET_REQUIRES_ROW_WRITES_SQL: &str = "SELECT EXISTS (SELECT 1 FROM pg_trigger t WHERE t.tgrelid=to_regclass($1) AND NOT t.tgisinternal AND t.tgenabled <> 'D' UNION ALL SELECT 1 FROM pg_constraint WHERE conrelid=to_regclass($1) AND contype='f' UNION ALL SELECT 1 FROM pg_rewrite WHERE ev_class=to_regclass($1) AND rulename <> '_RETURN')";

pub(in crate::commands::db_extra) fn commit_outcome_unknown(error: &str) -> bool {
    error.starts_with("提交事务失败:")
}

pub(in crate::commands::db_extra) struct PgStreamSource {
    pub(in crate::commands::db_extra) conn: sqlx::postgres::PgConnection,
    pub(in crate::commands::db_extra) guard: Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
    pub(in crate::commands::db_extra) source_ref: String,
    pub(in crate::commands::db_extra) column_names: Vec<String>,
    pub(in crate::commands::db_extra) column_types: Vec<String>,
    pub(in crate::commands::db_extra) total_estimate: u64,
}

pub(in crate::commands::db_extra) fn mirror_prune_missing_sql(
    target: &str,
    key_table: &str,
    join_predicate: &str,
) -> String {
    format!(
        "DELETE FROM {target} d WHERE NOT EXISTS (SELECT 1 FROM {key_table} t WHERE {join_predicate})"
    )
}

fn mirror_values_clause(row_count: usize, column_count: usize) -> String {
    let mut parameter = 1;
    (0..row_count)
        .map(|_| {
            let placeholders = (0..column_count)
                .map(|_| {
                    let placeholder = format!("${parameter}");
                    parameter += 1;
                    placeholder
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("({placeholders})")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

async fn execute_rows_one_by_one(
    conn: &mut sqlx::PgConnection,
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
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<PgStreamSource, String> {
    use sqlx::Row;
    let (mut conn, guard) = pg_connect(config, password).await?;
    let schema = if schema.is_empty() { "public" } else { schema };
    let source_ref = format!("{}.{}", q_dq(schema), q_dq(table));
    let metadata = sqlx::query("SELECT column_name, data_type FROM information_schema.columns WHERE table_schema=$1 AND table_name=$2 ORDER BY ordinal_position")
        .bind(schema)
        .bind(table)
        .fetch_all(&mut conn)
        .await
        .map_err(|error| format!("读取源表结构失败: {error}"))?;
    let column_names = metadata
        .iter()
        .filter_map(|row| row.try_get::<String, _>(0).ok())
        .collect::<Vec<_>>();
    let column_types = metadata
        .iter()
        .filter_map(|row| row.try_get::<String, _>(1).ok())
        .collect::<Vec<_>>();
    if column_names.is_empty() {
        return Err("无法确定源表列，迁移中止".into());
    }
    let total_estimate: u64 =
        sqlx::query("SELECT reltuples::bigint FROM pg_class WHERE oid = ($1)::regclass")
            .bind(&source_ref)
            .fetch_optional(&mut conn)
            .await
            .ok()
            .flatten()
            .and_then(|row| row.try_get::<i64, _>(0).ok())
            .unwrap_or(0)
            .max(0) as u64;
    Ok(PgStreamSource {
        conn,
        guard,
        source_ref,
        column_names,
        column_types,
        total_estimate,
    })
}

pub(in crate::commands::db_extra) fn to_pg_type(raw: &str) -> String {
    let (base, len) = base_and_len(raw);
    match base.as_str() {
        "VARCHAR" | "CHARACTER VARYING" | "VARCHAR2" | "NVARCHAR" | "NVARCHAR2" => {
            format!("VARCHAR({})", len.unwrap_or_else(|| "255".into()))
        }
        "CHAR" | "CHARACTER" | "NCHAR" | "BPCHAR" => {
            format!("CHAR({})", len.unwrap_or_else(|| "1".into()))
        }
        "TEXT" | "CLOB" | "NCLOB" | "NTEXT" | "LONGTEXT" | "MEDIUMTEXT" | "TINYTEXT" | "STRING"
        | "FIXEDSTRING" => "TEXT".into(),
        "TINYINT" | "SMALLINT" | "INT2" => "SMALLINT".into(),
        "MEDIUMINT" | "INT" | "INTEGER" | "INT4" => "INTEGER".into(),
        "BIGINT" | "INT8" => "BIGINT".into(),
        "DECIMAL" | "NUMERIC" | "NUMBER" => match len {
            Some(a) => format!("NUMERIC({a})"),
            None => "NUMERIC(38,10)".into(),
        },
        "REAL" | "FLOAT" | "FLOAT4" | "BINARY_FLOAT" => "REAL".into(),
        "DOUBLE" | "DOUBLE PRECISION" | "FLOAT8" | "BINARY_DOUBLE" => "DOUBLE PRECISION".into(),
        "BOOL" | "BOOLEAN" | "BIT" => "BOOLEAN".into(),
        "DATE" => "DATE".into(),
        "TIME" => "TIME".into(),
        "TIMESTAMP"
        | "TIMESTAMPTZ"
        | "DATETIME"
        | "DATETIME2"
        | "SMALLDATETIME"
        | "DATETIMEOFFSET"
        | "TIMESTAMP WITHOUT TIME ZONE"
        | "TIMESTAMP WITH TIME ZONE" => "TIMESTAMP".into(),
        "BLOB" | "BYTEA" | "BINARY" | "VARBINARY" | "IMAGE" | "TINYBLOB" | "MEDIUMBLOB"
        | "LONGBLOB" | "RAW" => "BYTEA".into(),
        "JSONB" => "JSONB".into(),
        "JSON" => "JSON".into(),
        "UUID" | "UNIQUEIDENTIFIER" => "UUID".into(),
        _ => "TEXT".into(),
    }
}

pub(in crate::commands::db_extra) async fn create_pg_table_mapped(
    conn: &mut sqlx::postgres::PgConnection,
    dst: &str,
    col_names: &[String],
    col_types: &[String],
) -> Result<(), String> {
    let cols: Vec<String> = col_names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let raw_type = col_types.get(i).map(|s| s.as_str()).unwrap_or("");
            let pg_type = if raw_type.is_empty() {
                "TEXT".to_string()
            } else {
                to_pg_type(raw_type)
            };
            format!("  {} {}", q_dq(name), pg_type)
        })
        .collect();
    let sql = tag_sql(&format!("CREATE TABLE {} (\n{}\n)", dst, cols.join(",\n")));
    sqlx::query(&sql)
        .execute(conn)
        .await
        .map_err(|e| format!("创建 PG 目标表失败: {e}"))?;
    Ok(())
}

pub(in crate::commands) async fn pg_relation_oid(
    conn: &mut sqlx::postgres::PgConnection,
    relation: &str,
) -> Result<Option<i64>, String> {
    sqlx::query_scalar("SELECT to_regclass($1)::oid::bigint")
        .bind(relation)
        .fetch_one(conn)
        .await
        .map_err(|e| format!("读取 PostgreSQL 表身份失败: {e}"))
}

pub(in crate::commands) async fn pg_restore_backup(
    conn: &mut sqlx::postgres::PgConnection,
    backup: Option<&str>,
    target: &str,
    target_name: &str,
    expected_target_oid: Option<i64>,
) -> Result<(), String> {
    sqlx::query("BEGIN")
        .execute(&mut *conn)
        .await
        .map_err(|e| {
            format!(
                "无法开启正式表恢复事务，备份保留于 {}: {e}",
                backup.unwrap_or("(无旧表备份)")
            )
        })?;
    let result: Result<(), String> = async {
    if let Some(actual_oid) = pg_relation_oid(conn, target).await? {
        if expected_target_oid != Some(actual_oid) {
            return Err(format!("未能恢复正式表：目标 {target} 已不是本次迁移创建的表，未删除该对象；旧表备份保留于 {}",
                backup.unwrap_or("(无旧表备份)")));
        }
        sqlx::query(&format!("DROP TABLE {target}")).execute(&mut *conn).await
            .map_err(|e| format!("未能清理本次迁移目标 {target}，旧表备份仍保留于 {}: {e}", backup.unwrap_or("(无旧表备份)")))?;
    }
    if let Some(backup) = backup {
        sqlx::query(&format!("ALTER TABLE {backup} RENAME TO {}", q_dq(target_name))).execute(&mut *conn).await
            .map_err(|e| format!("正式表恢复失败；旧数据仍保留于备份 {backup}: {e}"))?;
    }
    Ok(())
    }.await;
    if let Err(error) = result {
        return match sqlx::query("ROLLBACK").execute(&mut *conn).await {
            Ok(_) => Err(error),
            Err(rollback) => Err(format!(
                "{error}；恢复事务回滚未确认，备份位置 {}，请核对目标: {rollback}",
                backup.unwrap_or("(无旧表备份)")
            )),
        };
    }
    sqlx::query("COMMIT")
        .execute(&mut *conn)
        .await
        .map(|_| ())
        .map_err(|e| {
            format!(
                "恢复事务提交未获确认；请核对正式目标 {target} 和备份 {}，勿重试: {e}",
                backup.unwrap_or("(无旧表备份)")
            )
        })
}

pub(in crate::commands) async fn pg_abort_replace_setup(
    conn: &mut sqlx::postgres::PgConnection,
    backup: Option<&str>,
    target: &str,
    target_name: &str,
    expected_target_oid: Option<i64>,
    error: String,
) -> String {
    match pg_restore_backup(conn, backup, target, target_name, expected_target_oid).await {
        Ok(()) => error,
        Err(recovery) => format!("{error}；{recovery}"),
    }
}

pub(in crate::commands::db_extra) async fn recover_stream_result(
    result: Result<MigrateResult, String>,
    config: &ConnConfig,
    password: Option<&str>,
    backup: Option<String>,
    target: Option<String>,
    target_name: &str,
    created_oid: Option<i64>,
) -> Result<MigrateResult, String> {
    let (target, created_oid) = match (target, created_oid) {
        (Some(target), Some(created_oid)) => (target, created_oid),
        _ => return result,
    };
    let (mut conn, _guard) = match pg_connect(config, password).await {
        Ok(connection) => connection,
        Err(reconnect) => {
            return match result {
                Ok(mut completed) => {
                    if let Some(backup) = &backup {
                        completed.errors.push(format!(
                            "迁移已完成，但无法确认清理旧表备份 {backup}: {reconnect}"
                        ));
                    }
                    Ok(completed)
                }
                Err(error) => Err(match &backup {
                    Some(backup) => format!(
                        "{error}；无法连接目标以恢复旧表，备份仍保留于 {backup}: {reconnect}"
                    ),
                    None => format!("{error}；无法连接目标清理本次创建的表 {target}: {reconnect}"),
                }),
            }
        }
    };
    match result {
        Ok(mut completed) => {
            if let Some(backup) = &backup {
                if let Err(error) = sqlx::query(&format!("DROP TABLE {backup}"))
                    .execute(&mut conn)
                    .await
                {
                    completed.errors.push(format!(
                        "迁移已完成，但旧表备份清理失败，仍保留于 {backup}: {error}"
                    ));
                }
            }
            Ok(completed)
        }
        Err(error) if commit_outcome_unknown(&error) => Err(match &backup {
            Some(backup) => format!("{error}；结果未确认，未自动删除或恢复任何表；请核对正式目标 {target} 与旧表备份 {backup}，勿重试迁移"),
            None => format!("{error}；结果未确认，未自动删除目标 {target}；请核对目标状态，勿重试迁移"),
        }),
        Err(error) => Err(match pg_restore_backup(
            &mut conn,
            backup.as_deref(),
            &target,
            target_name,
            Some(created_oid),
        )
        .await
        {
            Ok(()) => error,
            Err(recovery) => format!("{error}；{recovery}"),
        }),
    }
}

pub(in crate::commands::db_extra) async fn migrate_mirror_shadow(
    src_id: &str,
    src_schema: &str,
    src_table: &str,
    dst_config: &ConnConfig,
    dst_pwd: Option<&str>,
    dst_id: &str,
    dst_schema: &str,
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

    let (mut conn, _t) = pg_connect(dst_config, dst_pwd).await?;
    let ds = if dst_schema.is_empty() {
        "public".to_string()
    } else {
        dst_schema.to_string()
    };
    let dst = format!("{}.{}", q_dq(&ds), q_dq(dst_table));
    let ss = if src_schema.is_empty() {
        "public".to_string()
    } else {
        src_schema.to_string()
    };
    let src_q = format!("{}.{}", q_dq(&ss), q_dq(src_table));
    let col_list = col_names
        .iter()
        .map(|c| q_dq(c))
        .collect::<Vec<_>>()
        .join(", ");
    let n_cols = col_names.len();
    let same_conn = sel_cols.is_none() && src_id == dst_id; // PG 跨库无法 LIKE 引用源表
    let mut migrated_rows: u64 = 0;
    let mut errors: Vec<String> = vec![];

    if strategy == "shadow" {
        let shadow = format!("{dst_table}__dbterm_shadow");
        validate_ident(&shadow)?;
        let shadow_q = format!("{}.{}", q_dq(&ds), q_dq(&shadow));
        let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {shadow_q}")))
            .execute(&mut conn)
            .await;
        if same_conn {
            sqlx::query(&tag_sql(&format!(
                "CREATE TABLE {shadow_q} (LIKE {src_q} INCLUDING ALL)"
            )))
            .execute(&mut conn)
            .await
            .map_err(|e| format!("创建影子表失败: {e}"))?;
        } else {
            create_pg_table_mapped(&mut conn, &shadow_q, col_names, col_types).await?;
        }
        let max_batch_rows = ((65_535 / n_cols.max(1)).max(1)).min(batch.max(1));
        for chunk in super::super::bounded_migration_row_chunks(
            all_rows,
            max_batch_rows,
            super::super::MAX_MIGRATION_SQL_BATCH_BYTES,
        ) {
            let values = mirror_values_clause(chunk.len(), n_cols);
            let sql = tag_sql(&format!(
                "INSERT INTO {shadow_q} ({col_list}) VALUES {values}"
            ));
            let mut query = sqlx::query(&sql);
            for row in chunk {
                for value in row {
                    query = query.bind(value.as_deref());
                }
            }
            if let Err(error) = query.execute(&mut conn).await {
                let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {shadow_q}")))
                    .execute(&mut conn)
                    .await;
                return Err(format!("影子表写入失败: {error}"));
            }
            migrated_rows += chunk.len() as u64;
            emit_progress("migrating", total_rows, migrated_rows);
        }
        // 事务内原子切换
        let old = format!("{dst_table}__dbterm_old");
        validate_ident(&old)?;
        let old_q = format!("{}.{}", q_dq(&ds), q_dq(&old));
        let mut swap_err: Option<String> = None;
        if let Err(e) = sqlx::query("BEGIN").execute(&mut conn).await {
            swap_err = Some(e.to_string());
        }
        if swap_err.is_none() && target_exists {
            if let Err(e) = sqlx::query(&tag_sql(&format!(
                "ALTER TABLE {dst} RENAME TO {}",
                q_dq(&old)
            )))
            .execute(&mut conn)
            .await
            {
                swap_err = Some(e.to_string());
            }
        }
        if swap_err.is_none() {
            if let Err(e) = sqlx::query(&tag_sql(&format!(
                "ALTER TABLE {shadow_q} RENAME TO {}",
                q_dq(dst_table)
            )))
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
            let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {shadow_q}")))
                .execute(&mut conn)
                .await;
            return Err(format!("原子切换失败: {e}"));
        }
        if target_exists {
            let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {old_q}")))
                .execute(&mut conn)
                .await;
        }
    } else {
        // 镜像同步
        if !target_exists {
            if same_conn {
                sqlx::query(&tag_sql(&format!(
                    "CREATE TABLE {dst} (LIKE {src_q} INCLUDING ALL)"
                )))
                .execute(&mut conn)
                .await
                .map_err(|e| format!("创建目标表失败: {e}"))?;
            } else {
                create_pg_table_mapped(&mut conn, &dst, col_names, col_types).await?;
            }
        }
        let pk: Vec<String> = sqlx::query(
                    "SELECT kcu.column_name FROM information_schema.table_constraints tc \
                     JOIN information_schema.key_column_usage kcu ON tc.constraint_name=kcu.constraint_name AND tc.table_schema=kcu.table_schema \
                     WHERE tc.constraint_type='PRIMARY KEY' AND tc.table_schema=$1 AND tc.table_name=$2 ORDER BY kcu.ordinal_position"
                ).bind(&ds).bind(dst_table).fetch_all(&mut conn).await.ok()
                 .map(|rs| rs.iter().filter_map(|r| r.try_get::<String, _>(0).ok()).collect())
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
                format!("{qc}=EXCLUDED.{qc}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let suffix = if sets.is_empty() {
            format!(" ON CONFLICT ({conflict_target}) DO NOTHING")
        } else {
            format!(" ON CONFLICT ({conflict_target}) DO UPDATE SET {sets}")
        };
        let ph = (1..=n_cols)
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let upsert_sql = tag_sql(&format!(
            "INSERT INTO {dst} ({col_list}) VALUES ({ph}){suffix}"
        ));
        let requires_row_writes: bool = sqlx::query_scalar(MIRROR_TARGET_REQUIRES_ROW_WRITES_SQL)
            .bind(&dst)
            .fetch_one(&mut conn)
            .await
            .unwrap_or(true);
        let max_batch_rows = ((65_535 / n_cols.max(1)).max(1)).min(batch.max(1));
        for chunk in super::super::bounded_migration_row_chunks(
            all_rows,
            max_batch_rows,
            super::super::MAX_MIGRATION_SQL_BATCH_BYTES,
        ) {
            if requires_row_writes {
                execute_rows_one_by_one(&mut conn, &upsert_sql, chunk)
                    .await
                    .map_err(|e| format!("镜像写入失败: {e}"))?;
            } else {
                let values = mirror_values_clause(chunk.len(), n_cols);
                let batch_sql = tag_sql(&format!(
                    "INSERT INTO {dst} ({col_list}) VALUES {values}{suffix}"
                ));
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
            if let Err(e) = sqlx::query(&tag_sql(&format!("DELETE FROM {dst}")))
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
            if let Err(e) = sqlx::query(&tag_sql(&format!(
                "CREATE TEMP TABLE {tmp} AS SELECT {pk_cols_q} FROM {dst} WHERE false"
            )))
            .execute(&mut conn)
            .await
            {
                errors.push(format!("创建主键临时表失败，跳过删除孤立行: {e}"));
            } else {
                let mut ok = true;
                let max_pk_rows = ((65_535 / pk.len().max(1)).max(1)).min(batch.max(1));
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
                    let on = pk
                        .iter()
                        .map(|c| {
                            let qc = q_dq(c);
                            format!("t.{qc}=d.{qc}")
                        })
                        .collect::<Vec<_>>()
                        .join(" AND ");
                    let del = tag_sql(&super::postgres::mirror_prune_missing_sql(&dst, tmp, &on));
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
    src_id: &str,
    src_schema: &str,
    src_table: &str,
    dst_config: &ConnConfig,
    dst_pwd: Option<&str>,
    dst_id: &str,
    dst_schema: &str,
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

    let (mut conn, _tunnel) = pg_connect(dst_config, dst_pwd).await?;
    let ds = if dst_schema.is_empty() {
        "public"
    } else {
        dst_schema
    };
    let dst = format!("{}.{}", q_dq(ds), q_dq(dst_table));
    let shadow_name = format!("{dst_table}__dbterm_shadow");
    validate_ident(&shadow_name)?;
    let shadow = format!("{}.{}", q_dq(ds), q_dq(&shadow_name));
    let ss = if src_schema.is_empty() {
        "public"
    } else {
        src_schema
    };
    let src = format!("{}.{}", q_dq(ss), q_dq(src_table));
    let same_conn = selected_columns.is_none() && src_id == dst_id;
    let columns = col_names
        .iter()
        .map(|column| q_dq(column))
        .collect::<Vec<_>>()
        .join(", ");

    let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {shadow}")))
        .execute(&mut conn)
        .await;
    let create = if same_conn {
        format!("CREATE TABLE {shadow} (LIKE {src} INCLUDING ALL)")
    } else {
        create_pg_table_mapped(&mut conn, &shadow, col_names, col_types).await?;
        String::new()
    };
    if !create.is_empty() {
        sqlx::query(&tag_sql(&create))
            .execute(&mut conn)
            .await
            .map_err(|error| format!("创建影子表失败: {error}"))?;
    }

    let max_batch_rows = ((65_535 / col_names.len().max(1)).max(1)).min(batch.max(1));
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
            let insert = tag_sql(&format!("INSERT INTO {shadow} ({columns}) VALUES {values}"));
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
        let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {shadow}")))
            .execute(&mut conn)
            .await;
        return Err(error);
    }

    let old_name = format!("{dst_table}__dbterm_old");
    validate_ident(&old_name)?;
    let old = format!("{}.{}", q_dq(ds), q_dq(&old_name));
    let mut swap_error = None;
    if let Err(error) = sqlx::query("BEGIN").execute(&mut conn).await {
        swap_error = Some(error.to_string());
    }
    if swap_error.is_none() && target_exists {
        if let Err(error) = sqlx::query(&tag_sql(&format!(
            "ALTER TABLE {dst} RENAME TO {}",
            q_dq(&old_name)
        )))
        .execute(&mut conn)
        .await
        {
            swap_error = Some(error.to_string());
        }
    }
    if swap_error.is_none() {
        if let Err(error) = sqlx::query(&tag_sql(&format!(
            "ALTER TABLE {shadow} RENAME TO {}",
            q_dq(dst_table)
        )))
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
        let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {shadow}")))
            .execute(&mut conn)
            .await;
        return Err(format!("原子切换失败: {error}"));
    }
    if target_exists {
        let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {old}")))
            .execute(&mut conn)
            .await;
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
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<bool, String> {
    let (mut conn, _guard) = super::super::super::pg_connect(config, password).await?;
    let schema = if schema.is_empty() { "public" } else { schema };
    let target = format!("{}.{}", q_dq(schema), q_dq(table));
    Ok(
        sqlx::query(&tag_sql(&format!("SELECT 1 FROM {target} LIMIT 1")))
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
    let schema = if schema.is_empty() { "public" } else { schema };
    let source = format!("{}.{}", q_dq(schema), q_dq(table));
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
    tag_sql(&format!(
        "SELECT {projection} FROM {source}{where_sql}{limit_sql}"
    ))
}

pub(in crate::commands::db_extra) fn pg_row_to_strings(
    row: &sqlx::postgres::PgRow,
) -> Vec<Option<String>> {
    use sqlx::Row;
    (0..row.columns().len())
        .map(|i| {
            if matches!(row.try_get::<Option<String>, _>(i), Ok(None)) {
                return None;
            }
            None.or_else(|| row.try_get::<bool, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<i16, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<i32, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<i64, _>(i).ok().map(|v| v.to_string()))
                .or_else(|| row.try_get::<f32, _>(i).ok().map(fmt_f32))
                .or_else(|| row.try_get::<f64, _>(i).ok().map(fmt_f64))
                .or_else(|| {
                    row.try_get::<chrono::NaiveDate, _>(i)
                        .ok()
                        .map(|v| v.to_string())
                })
                .or_else(|| {
                    row.try_get::<chrono::NaiveDateTime, _>(i)
                        .ok()
                        .map(|v| v.to_string())
                })
                .or_else(|| {
                    row.try_get::<chrono::NaiveTime, _>(i)
                        .ok()
                        .map(|v| v.to_string())
                })
                .or_else(|| {
                    row.try_get::<chrono::DateTime<chrono::Utc>, _>(i)
                        .ok()
                        .map(|v| v.to_string())
                })
                .or_else(|| row.try_get::<String, _>(i).ok())
                .or_else(|| {
                    row.try_get::<Vec<u8>, _>(i)
                        .ok()
                        .map(|b| format!("0x{}", hex::encode(b)))
                })
                .or(Some("(bin)".to_string()))
        })
        .collect()
}

pub(in crate::commands::db_extra) fn stream_rows<'a>(
    conn: &'a mut sqlx::postgres::PgConnection,
    sql: &'a str,
) -> futures::stream::BoxStream<'a, Result<Vec<Option<String>>, sqlx::Error>> {
    use futures::{StreamExt, TryStreamExt};
    sqlx::query(sql)
        .fetch(conn)
        .map_ok(|row| pg_row_to_strings(&row))
        .boxed()
}

pub(crate) fn fmt_f32(value: f32) -> String {
    if value.is_nan() {
        "NaN".into()
    } else if value == f32::INFINITY {
        "Infinity".into()
    } else if value == f32::NEG_INFINITY {
        "-Infinity".into()
    } else {
        value.to_string()
    }
}

pub(crate) fn fmt_f64(value: f64) -> String {
    if value.is_nan() {
        "NaN".into()
    } else if value == f64::INFINITY {
        "Infinity".into()
    } else if value == f64::NEG_INFINITY {
        "-Infinity".into()
    } else {
        value.to_string()
    }
}

pub(in crate::commands::db_extra) async fn read_buffered_source(
    config: &ConnConfig,
    password: Option<&str>,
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
    use sqlx::{Column, Row};
    let (mut conn, _guard) = pg_connect(config, password).await?;
    let schema = if schema.is_empty() { "public" } else { schema };
    let mut meta_names = Vec::new();
    let mut col_types = Vec::new();
    if let Ok(name_rows) = sqlx::query(
        "SELECT column_name, data_type FROM information_schema.columns WHERE table_schema=$1 AND table_name=$2 ORDER BY ordinal_position"
    )
    .bind(schema)
    .bind(table)
    .fetch_all(&mut conn)
    .await
    {
        meta_names = name_rows.iter().filter_map(|row| row.try_get::<String, _>(0).ok()).collect();
        col_types = name_rows.iter().filter_map(|row| row.try_get::<String, _>(1).ok()).collect();
    }
    let sql = tag_sql(&buffered_select_sql(
        schema,
        table,
        selected_columns,
        where_sql,
        limit_sql,
    ));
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
    let values = rows.iter().map(pg_row_to_strings).collect();
    Ok((columns, values, meta_names, col_types))
}

pub(in crate::commands::db_extra) async fn create_target_structure(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    backup_first: bool,
    timestamp: u128,
    col_names: &[String],
    col_types: &[String],
) -> Result<(), String> {
    let (mut conn, _guard) = pg_connect(config, password).await?;
    let schema = if schema.is_empty() { "public" } else { schema };
    let target = format!("{}.{}", q_dq(schema), q_dq(table));
    if backup_first {
        let backup_name = format!("__mig_bak_{table}_{timestamp}");
        let backup = format!("{}.{}", q_dq(schema), q_dq(&backup_name));
        let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {backup}")))
            .execute(&mut conn)
            .await;
        sqlx::query(&tag_sql(&format!(
            "ALTER TABLE {target} RENAME TO {}",
            q_dq(&backup_name)
        )))
        .execute(&mut conn)
        .await
        .map_err(|error| format!("备份旧表失败: {error}"))?;
        if let Err(error) = create_pg_table_mapped(&mut conn, &target, col_names, col_types).await {
            let _ = sqlx::query(&tag_sql(&format!(
                "ALTER TABLE {backup} RENAME TO {}",
                q_dq(table)
            )))
            .execute(&mut conn)
            .await;
            return Err(error);
        }
        let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {backup}")))
            .execute(&mut conn)
            .await;
    } else {
        create_pg_table_mapped(&mut conn, &target, col_names, col_types).await?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(in crate::commands::db_extra) async fn write_buffered_target(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    col_names: &[String],
    rows: &[Vec<Option<String>>],
    batch_size: usize,
    conflict: &str,
    use_transaction: bool,
    clear_before_insert: bool,
    skip_errors: bool,
    total_rows: u64,
    emit: &(dyn Fn(&str, u64, u64) + Send + Sync),
) -> Result<(u64, u64, Vec<String>), String> {
    use sqlx::Row;
    let (mut conn, _guard) = pg_connect(config, password).await?;
    let schema = if schema.is_empty() { "public" } else { schema };
    let target = format!("{}.{}", q_dq(schema), q_dq(table));
    let columns = col_names
        .iter()
        .map(|column| q_dq(column))
        .collect::<Vec<_>>()
        .join(", ");
    let (suffix, mut errors) = match conflict {
        "ignore" => (" ON CONFLICT DO NOTHING".to_string(), Vec::new()),
        "upsert" => {
            let primary_key: Vec<String> = sqlx::query(
                "SELECT kcu.column_name FROM information_schema.table_constraints tc \
                 JOIN information_schema.key_column_usage kcu ON tc.constraint_name=kcu.constraint_name AND tc.table_schema=kcu.table_schema \
                 WHERE tc.constraint_type='PRIMARY KEY' AND tc.table_schema=$1 AND tc.table_name=$2",
            )
            .bind(schema)
            .bind(table)
            .fetch_all(&mut conn)
            .await
            .ok()
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.try_get::<String, _>(0).ok())
                    .collect()
            })
            .unwrap_or_default();
            if primary_key.is_empty() {
                (
                    " ON CONFLICT DO NOTHING".to_string(),
                    vec!["目标表无主键，UPSERT 退化为忽略冲突".to_string()],
                )
            } else {
                let pk_set: std::collections::HashSet<&String> = primary_key.iter().collect();
                let target_columns = primary_key
                    .iter()
                    .map(|column| q_dq(column))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sets = col_names
                    .iter()
                    .filter(|column| !pk_set.contains(*column))
                    .map(|column| {
                        let quoted = q_dq(column);
                        format!("{quoted}=EXCLUDED.{quoted}")
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let suffix = if sets.is_empty() {
                    format!(" ON CONFLICT ({target_columns}) DO NOTHING")
                } else {
                    format!(" ON CONFLICT ({target_columns}) DO UPDATE SET {sets}")
                };
                (suffix, Vec::new())
            }
        }
        _ => (String::new(), Vec::new()),
    };

    if use_transaction {
        sqlx::query("BEGIN")
            .execute(&mut conn)
            .await
            .map_err(|error| format!("开启事务失败: {error}"))?;
    }
    if clear_before_insert {
        if let Err(error) = sqlx::query(&tag_sql(&format!("TRUNCATE TABLE {target}")))
            .execute(&mut conn)
            .await
        {
            if use_transaction {
                let _ = sqlx::query("ROLLBACK").execute(&mut conn).await;
            }
            return Err(format!("清空目标表失败: {error}"));
        }
    }

    let mut migrated = 0;
    let mut failed = 0;
    for chunk in rows.chunks(batch_size.max(1)) {
        for row in chunk {
            let placeholders = (1..=col_names.len())
                .map(|index| format!("${index}"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = tag_sql(&format!(
                "INSERT INTO {target} ({columns}) VALUES ({placeholders}){suffix}"
            ));
            let mut query = sqlx::query(&sql);
            for value in row {
                query = query.bind(value.as_deref());
            }
            match query.execute(&mut conn).await {
                Ok(_) => migrated += 1,
                Err(error) if skip_errors => {
                    failed += 1;
                    if errors.len() < 50 {
                        errors.push(format!("行写入失败: {error}"));
                    }
                    if use_transaction {
                        let _ = sqlx::query("ROLLBACK").execute(&mut conn).await;
                        return Err(format!("事务内写入失败（请关闭事务以启用跳过）: {error}"));
                    }
                }
                Err(error) => {
                    if use_transaction {
                        let _ = sqlx::query("ROLLBACK").execute(&mut conn).await;
                    }
                    return Err(format!("写入失败: {error}"));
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
    Ok((migrated, failed, errors))
}

#[allow(clippy::too_many_arguments)]
pub(in crate::commands::db_extra) async fn open_stream_target(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    strategy: &str,
    do_structure: bool,
    clear_before_insert: bool,
    use_transaction: bool,
    col_names: &[String],
    col_types: &[String],
    can_like: bool,
    source_like_ref: &str,
) -> Result<Option<DstSetup>, String> {
    use sqlx::Row;
    let (mut conn, guard) = pg_connect(config, password).await?;
    let schema = if schema.is_empty() {
        "public".to_string()
    } else {
        schema.to_string()
    };
    let target = format!("{}.{}", q_dq(&schema), q_dq(table));
    let exists: bool = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=$1 AND table_name=$2",
    )
    .bind(&schema)
    .bind(table)
    .fetch_one(&mut conn)
    .await
    .unwrap_or(0)
        > 0;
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
            let incoming_fk: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM pg_catalog.pg_constraint WHERE contype='f' AND confrelid=to_regclass($1)",
            )
            .bind(&target)
            .fetch_one(&mut conn)
            .await
            .map_err(|error| format!("无法核验目标表的外键依赖，未修改目标: {error}"))?;
            if incoming_fk > 0 {
                return Err(
                    "目标表被其他表外键引用；PostgreSQL替换会让依赖继续指向旧表，已拒绝替换".into(),
                );
            }
            let timestamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            let backup_name = format!("__mig_bak_{table}_{timestamp}");
            let backup = format!("{}.{}", q_dq(&schema), q_dq(&backup_name));
            let backup_exists: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
                .bind(&backup)
                .fetch_one(&mut conn)
                .await
                .map_err(|error| format!("无法确认迁移备份名是否空闲，未触碰原表: {error}"))?;
            if backup_exists {
                return Err(format!(
                    "迁移备份表 {backup} 已存在；为保护旧数据，拒绝删除或覆盖"
                ));
            }
            sqlx::query(&tag_sql(&format!(
                "ALTER TABLE {target} RENAME TO {}",
                q_dq(&backup_name)
            )))
            .execute(&mut conn)
            .await
            .map_err(|error| {
                format!("备份旧表操作未获确认；请核对目标 {target} 和备份 {backup}，勿盲目重试: {error}")
            })?;
            backup_ref = Some(backup);
        }
        let create_result = if can_like {
            sqlx::query(&tag_sql(&format!(
                "CREATE TABLE {target} (LIKE {source_like_ref} INCLUDING ALL)"
            )))
            .execute(&mut conn)
            .await
            .map(|_| ())
            .map_err(|error| format!("创建目标表失败: {error}"))
        } else {
            create_pg_table_mapped(&mut conn, &target, col_names, col_types).await
        };
        if let Err(error) = create_result {
            return match pg_restore_backup(&mut conn, backup_ref.as_deref(), &target, table, None)
                .await
            {
                Ok(()) => Err(error),
                Err(recovery) => Err(format!("{error}；{recovery}")),
            };
        }
    }

    let created_oid = if need_ddl {
        match pg_relation_oid(&mut conn, &target).await {
            Ok(Some(oid)) => Some(oid),
            Ok(None) => {
                return Err(pg_abort_replace_setup(
                    &mut conn,
                    backup_ref.as_deref(),
                    &target,
                    table,
                    None,
                    "新建目标表未出现在 PostgreSQL 目录中".into(),
                )
                .await)
            }
            Err(error) => {
                return Err(pg_abort_replace_setup(
                    &mut conn,
                    backup_ref.as_deref(),
                    &target,
                    table,
                    None,
                    error,
                )
                .await)
            }
        }
    } else {
        None
    };
    let key_rows = match sqlx::query(
        "SELECT kcu.column_name FROM information_schema.table_constraints tc JOIN information_schema.key_column_usage kcu ON tc.constraint_name=kcu.constraint_name AND tc.table_schema=kcu.table_schema WHERE tc.constraint_type='PRIMARY KEY' AND tc.table_schema=$1 AND tc.table_name=$2 ORDER BY kcu.ordinal_position",
    )
    .bind(&schema)
    .bind(table)
    .fetch_all(&mut conn)
    .await
    {
        Ok(rows) => rows,
        Err(error) => {
            return Err(pg_abort_replace_setup(
                &mut conn,
                backup_ref.as_deref(),
                &target,
                table,
                created_oid,
                format!("读取目标主键失败: {error}"),
            )
            .await)
        }
    };
    let primary_key: Vec<String> = match key_rows
        .iter()
        .map(|row| {
            row.try_get::<String, _>(0)
                .map_err(|error| error.to_string())
        })
        .collect()
    {
        Ok(keys) => keys,
        Err(error) => {
            return Err(pg_abort_replace_setup(
                &mut conn,
                backup_ref.as_deref(),
                &target,
                table,
                created_oid,
                format!("解析目标主键失败: {error}"),
            )
            .await)
        }
    };
    if use_transaction {
        if let Err(error) = sqlx::query("BEGIN").execute(&mut conn).await {
            return Err(pg_abort_replace_setup(
                &mut conn,
                backup_ref.as_deref(),
                &target,
                table,
                created_oid,
                format!("开启事务失败: {error}"),
            )
            .await);
        }
    }
    if clear_before_insert {
        if let Err(error) = sqlx::query(&tag_sql(&format!("TRUNCATE TABLE {target}")))
            .execute(&mut conn)
            .await
        {
            let rollback_error = if use_transaction {
                sqlx::query("ROLLBACK")
                    .execute(&mut conn)
                    .await
                    .err()
                    .map(|error| format!("事务回滚未确认: {error}"))
            } else {
                None
            };
            let reason = rollback_error.map_or_else(
                || format!("清空目标表失败: {error}"),
                |rollback| format!("清空目标表失败: {error}；{rollback}"),
            );
            return Err(pg_abort_replace_setup(
                &mut conn,
                backup_ref.as_deref(),
                &target,
                table,
                created_oid,
                reason,
            )
            .await);
        }
    }
    let requires_row_writes = sqlx::query_scalar::<_, bool>(MIRROR_TARGET_REQUIRES_ROW_WRITES_SQL)
        .bind(&target)
        .fetch_one(&mut conn)
        .await
        .unwrap_or(true);
    Ok(Some(DstSetup {
        dst: StreamDst::Pg(conn, guard),
        dst_q: target.clone(),
        pg_pk: primary_key,
        bak_q: backup_ref,
        orig_q: Some(target),
        publication: None,
        pg_created_oid: created_oid,
        verify_all_rows: false,
        requires_row_writes,
        mysql_numeric_columns: vec![],
    }))
}

pub(in crate::commands::db_extra) async fn write_stream_chunk(
    conn: &mut sqlx::postgres::PgConnection,
    target: &str,
    primary_key: &[String],
    col_names: &[String],
    conflict: &str,
    skip_errors: bool,
    requires_row_writes: bool,
    use_transaction: bool,
    chunk: &[Vec<Option<String>>],
) -> Result<(u64, u64), String> {
    let columns = col_names
        .iter()
        .map(|column| q_dq(column))
        .collect::<Vec<_>>()
        .join(", ");
    let suffix = match conflict {
        "ignore" => " ON CONFLICT DO NOTHING".to_string(),
        "upsert" if !primary_key.is_empty() => {
            let primary_key_set: std::collections::HashSet<&String> = primary_key.iter().collect();
            let target_columns = primary_key
                .iter()
                .map(|column| q_dq(column))
                .collect::<Vec<_>>()
                .join(", ");
            let updates = col_names
                .iter()
                .filter(|column| !primary_key_set.contains(*column))
                .map(|column| {
                    let quoted = q_dq(column);
                    format!("{quoted}=EXCLUDED.{quoted}")
                })
                .collect::<Vec<_>>()
                .join(", ");
            if updates.is_empty() {
                format!(" ON CONFLICT ({target_columns}) DO NOTHING")
            } else {
                format!(" ON CONFLICT ({target_columns}) DO UPDATE SET {updates}")
            }
        }
        "upsert" => " ON CONFLICT DO NOTHING".to_string(),
        _ => String::new(),
    };
    let placeholders = (1..=col_names.len())
        .map(|index| format!("${index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let insert_prefix = format!("INSERT INTO {target} ({columns}) VALUES ");
    if !requires_row_writes && !skip_errors && !chunk.is_empty() {
        let max_rows = (65_535 / col_names.len().max(1)).max(1);
        let mut succeeded = 0;
        for rows in chunk.chunks(max_rows) {
            let values = mirror_values_clause(rows.len(), col_names.len());
            let sql = tag_sql(&format!("{insert_prefix}{values}{suffix}"));
            let mut query = sqlx::query(&sql);
            for row in rows {
                for value in row {
                    query = query.bind(value.as_deref());
                }
            }
            if use_transaction {
                sqlx::query("SAVEPOINT dbterm_stream_batch")
                    .execute(&mut *conn)
                    .await
                    .map_err(|error| format!("建立批次回滚点失败: {error}"))?;
            }
            match query.execute(&mut *conn).await {
                Ok(_) => {
                    if use_transaction {
                        sqlx::query("RELEASE SAVEPOINT dbterm_stream_batch")
                            .execute(&mut *conn)
                            .await
                            .map_err(|error| format!("释放批次回滚点失败: {error}"))?;
                    }
                    succeeded += rows.len() as u64;
                    continue;
                }
                Err(_) if use_transaction => {
                    sqlx::query("ROLLBACK TO SAVEPOINT dbterm_stream_batch")
                        .execute(&mut *conn)
                        .await
                        .map_err(|error| format!("回滚失败批次失败: {error}"))?;
                    sqlx::query("RELEASE SAVEPOINT dbterm_stream_batch")
                        .execute(&mut *conn)
                        .await
                        .map_err(|error| format!("释放批次回滚点失败: {error}"))?;
                }
                Err(_) => {}
            }
            for row in rows {
                let sql = tag_sql(&format!(
                    "INSERT INTO {target} ({columns}) VALUES ({placeholders}){suffix}"
                ));
                let mut query = sqlx::query(&sql);
                for value in row {
                    query = query.bind(value.as_deref());
                }
                query
                    .execute(&mut *conn)
                    .await
                    .map_err(|error| format!("写入失败: {error}"))?;
                succeeded += 1;
            }
        }
        return Ok((succeeded, 0));
    }
    let (mut succeeded, mut failed) = (0, 0);
    for row in chunk {
        let sql = tag_sql(&format!(
            "INSERT INTO {target} ({columns}) VALUES ({placeholders}){suffix}"
        ));
        let mut query = sqlx::query(&sql);
        for value in row {
            query = query.bind(value.as_deref());
        }
        match query.execute(&mut *conn).await {
            Ok(_) => succeeded += 1,
            Err(_error) if skip_errors => failed += 1,
            Err(error) => return Err(format!("写入失败: {error}")),
        }
    }
    Ok((succeeded, failed))
}

pub(in crate::commands::db_extra) async fn finish_stream_target(
    conn: &mut sqlx::postgres::PgConnection,
    use_transaction: bool,
) -> Result<(), String> {
    if use_transaction {
        sqlx::query("COMMIT")
            .execute(&mut *conn)
            .await
            .map_err(|error| format!("提交事务失败: {error}"))?;
    }
    Ok(())
}

pub(in crate::commands::db_extra) async fn rollback_stream_target(
    conn: &mut sqlx::postgres::PgConnection,
    use_transaction: bool,
) {
    if use_transaction {
        let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
    }
}

#[cfg(test)]
mod migration_source_sql_tests {
    use super::{
        buffered_select_sql, mirror_prune_missing_sql, mirror_values_clause, stream_select_sql,
        MIRROR_TARGET_REQUIRES_ROW_WRITES_SQL,
    };

    #[test]
    fn postgres_mirror_multirow_values_keep_ordered_bind_indexes() {
        assert_eq!(mirror_values_clause(2, 3), "($1, $2, $3), ($4, $5, $6)");
    }

    #[test]
    fn postgres_stream_batch_uses_all_values_in_one_insert_clause() {
        assert_eq!(mirror_values_clause(2, 2), "($1, $2), ($3, $4)");
    }

    #[test]
    fn postgres_mirror_preserves_row_and_statement_trigger_execution_order() {
        assert!(MIRROR_TARGET_REQUIRES_ROW_WRITES_SQL.contains("NOT t.tgisinternal"));
        assert!(MIRROR_TARGET_REQUIRES_ROW_WRITES_SQL.contains("t.tgenabled <> 'D'"));
        assert!(MIRROR_TARGET_REQUIRES_ROW_WRITES_SQL.contains("contype='f'"));
        assert!(MIRROR_TARGET_REQUIRES_ROW_WRITES_SQL.contains("pg_rewrite"));
    }

    #[test]
    fn postgres_buffered_source_projection_is_byte_exact() {
        assert_eq!(
            buffered_select_sql(
                "sales\"archive",
                "order\"items",
                Some(&["id".into(), "display name".into()]),
                " WHERE active = TRUE",
                " LIMIT 17",
            ),
            "SELECT \"id\", \"display name\" FROM \"sales\"\"archive\".\"order\"\"items\" WHERE active = TRUE LIMIT 17"
        );
        assert_eq!(
            buffered_select_sql("", "orders", None, "", ""),
            "SELECT * FROM \"public\".\"orders\""
        );
    }

    #[test]
    fn postgres_mirror_prunes_only_rows_absent_from_staged_primary_keys() {
        assert_eq!(
            mirror_prune_missing_sql("\"public\".\"orders\"", "_dbterm_mirror_pk", "t.id=d.id AND t.tenant=d.tenant"),
            "DELETE FROM \"public\".\"orders\" d WHERE NOT EXISTS (SELECT 1 FROM _dbterm_mirror_pk t WHERE t.id=d.id AND t.tenant=d.tenant)"
        );
    }

    #[test]
    fn postgres_stream_select_projection_is_byte_exact() {
        assert_eq!(
            stream_select_sql(
                "\"sales\".\"orders\"",
                &["id".into(), "display name".into()],
                " WHERE active = TRUE",
                " LIMIT 5",
            ),
            "/* DBTerm */ SELECT \"id\", \"display name\" FROM \"sales\".\"orders\" WHERE active = TRUE LIMIT 5"
        );
    }
}
