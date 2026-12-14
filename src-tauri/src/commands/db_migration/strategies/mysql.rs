use super::super::super::*;

pub(in crate::commands::db_extra) struct MysqlStreamSource {
    pub(in crate::commands::db_extra) conn: sqlx::mysql::MySqlConnection,
    pub(in crate::commands::db_extra) guard: Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
    pub(in crate::commands::db_extra) source_ref: String,
    pub(in crate::commands::db_extra) column_names: Vec<String>,
    pub(in crate::commands::db_extra) column_types: Vec<String>,
    pub(in crate::commands::db_extra) total_estimate: u64,
    pub(in crate::commands::db_extra) sql_mode: Option<String>,
    pub(in crate::commands::db_extra) native_ddl: Option<String>,
}

pub(in crate::commands::db_extra) fn mirror_prune_missing_sql(
    target: &str,
    key_table: &str,
    join_predicate: &str,
    first_key: &str,
) -> String {
    format!(
        "DELETE d FROM {target} d LEFT JOIN {key_table} t ON {join_predicate} WHERE t.{first_key} IS NULL"
    )
}

pub(in crate::commands::db_extra) fn qualified(schema: &str, table: &str) -> String {
    if schema.is_empty() {
        q_mysql(table)
    } else {
        format!("{}.{}", q_mysql(schema), q_mysql(table))
    }
}

fn shadow_batch_limit(column_count: usize, requested: usize) -> usize {
    let requested = requested.max(1);
    if column_count == 0 {
        requested
    } else {
        ((65_535 / column_count).max(1)).min(requested)
    }
}

fn verify_before_commit(has_publication: bool, clear_before_insert: bool) -> bool {
    !has_publication && clear_before_insert
}

fn mysql_commit_error(stage: Option<&str>, error: &str) -> String {
    match stage {
        Some(stage) => format!(
            "提交未确认，结果未知；正式目标未替换，暂存表 {stage} 保留待核查；禁止自动重试: {error}"
        ),
        None => format!("提交未得到成功确认，结果未知；请核对目标，禁止自动重试: {error}"),
    }
}

fn numeric_label_type(typ: &str) -> bool {
    let name = typ.split('(').next().unwrap_or(typ).trim();
    name.eq_ignore_ascii_case("enum") || name.eq_ignore_ascii_case("set")
}

fn mysql_numeric_label_type(typ: &str) -> bool {
    numeric_label_type(typ)
}

async fn create_mysql_like_or_columns(
    conn: &mut sqlx::mysql::MySqlConnection,
    table: &str,
    col_names: &[String],
    col_types: &[String],
    native_ddl: Option<&str>,
    source_table: &str,
) -> Result<(), String> {
    if let Some(raw) = native_ddl {
        let ddl = mysql_apply_ddl(raw, source_table, table)?;
        sqlx::query(&tag_sql(&ddl))
            .execute(conn)
            .await
            .map(|_| ())
            .map_err(|error| format!("按源表原始 DDL 创建目标表失败: {error}"))
    } else if !col_types.is_empty() {
        create_mysql_table_mapped(conn, table, col_names, col_types).await
    } else {
        create_mysql_table_from_columns(conn, table, col_names).await
    }
}

async fn create_mysql_table_from_columns(
    conn: &mut sqlx::mysql::MySqlConnection,
    target: &str,
    col_names: &[String],
) -> Result<(), String> {
    let columns = col_names
        .iter()
        .map(|column| format!("  {} TEXT", q_mysql(column)))
        .collect::<Vec<_>>()
        .join(",\n");
    let sql = tag_sql(&format!("CREATE TABLE {target} (\n{columns}\n)"));
    sqlx::query(&sql)
        .execute(conn)
        .await
        .map_err(|error| format!("创建目标表失败: {error}"))?;
    Ok(())
}

fn migration_scalar(quoted: &str, numeric: bool) -> String {
    if numeric {
        format!("CAST(CAST({quoted} AS UNSIGNED) AS CHAR CHARACTER SET utf8mb4)")
    } else {
        format!("CAST({quoted} AS CHAR CHARACTER SET utf8mb4)")
    }
}

pub(in crate::commands::db_extra) fn migration_projection(
    names: &[String],
    types: &[String],
) -> Result<String, String> {
    if names.len() != types.len() {
        return Err("源字段名称和类型数量不一致，已拒绝迁移".into());
    }
    Ok(names
        .iter()
        .zip(types)
        .map(|(name, typ)| {
            format!(
                "{} AS {}",
                migration_scalar(&q_mysql(name), numeric_label_type(typ)),
                q_mysql(name)
            )
        })
        .collect::<Vec<_>>()
        .join(", "))
}

pub(in crate::commands::db_extra) fn mysql_migration_scalar(quoted: &str, numeric: bool) -> String {
    migration_scalar(quoted, numeric)
}

pub(in crate::commands::db_extra) async fn mysql_numeric_columns_for_target(
    conn: &mut sqlx::mysql::MySqlConnection,
    target: &str,
    columns: &[String],
) -> Result<Vec<String>, String> {
    use sqlx::Row;
    let rows = sqlx::query(&format!("SHOW COLUMNS FROM {target}"))
        .fetch_all(conn)
        .await
        .map_err(|e| format!("读取目标字段类型失败: {e}"))?;
    let mut numeric = Vec::new();
    let mut found = std::collections::HashSet::new();
    for row in rows {
        let name: String = row
            .try_get(0)
            .map_err(|e| format!("解析目标字段名失败: {e}"))?;
        let typ: String = row
            .try_get::<String, _>(1)
            .or_else(|_| {
                row.try_get::<Vec<u8>, _>(1).and_then(|bytes| {
                    String::from_utf8(bytes).map_err(|e| sqlx::Error::Decode(Box::new(e)))
                })
            })
            .map_err(|e| format!("解析目标字段类型失败: {e}"))?;
        if columns.contains(&name) {
            found.insert(name.clone());
            if numeric_label_type(&typ) {
                numeric.push(name);
            }
        }
    }
    if found.len() != columns.len() {
        return Err("目标校验字段元数据不完整，已拒绝发布".into());
    }
    Ok(numeric)
}

pub(in crate::commands::db_extra) fn stream_select_sql(
    source: &str,
    column_names: &[String],
    column_types: &[String],
    target_is_mysql_family: bool,
    where_sql: &str,
    limit_sql: &str,
) -> Result<String, String> {
    let selected = if target_is_mysql_family {
        migration_projection(column_names, column_types)?
    } else {
        column_names
            .iter()
            .map(|name| q_mysql(name))
            .collect::<Vec<_>>()
            .join(", ")
    };
    Ok(tag_sql(&format!(
        "SELECT {selected} FROM {source}{where_sql}{limit_sql}"
    )))
}

pub(in crate::commands::db_extra) fn transfer_row(
    row: &sqlx::mysql::MySqlRow,
) -> Result<Vec<Option<String>>, sqlx::Error> {
    use sqlx::Row;
    (0..row.len())
        .map(|index| row.try_get::<Option<String>, _>(index))
        .collect()
}

pub(in crate::commands::db_extra) use migration_projection as mysql_migration_projection;
pub(in crate::commands::db_extra) use transfer_row as mysql_transfer_row;

pub(in crate::commands::db_extra) fn stream_rows<'a>(
    conn: &'a mut sqlx::mysql::MySqlConnection,
    sql: &'a str,
    do_data: bool,
) -> futures::stream::BoxStream<'a, Result<Vec<Option<String>>, sqlx::Error>> {
    use futures::{StreamExt, TryStreamExt};
    if do_data {
        sqlx::query(sql)
            .fetch(conn)
            .and_then(|row| async move { transfer_row(&row) })
            .boxed()
    } else {
        futures::stream::empty::<Result<Vec<Option<String>>, sqlx::Error>>().boxed()
    }
}

pub(in crate::commands::db_extra) async fn open_stream_source(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    target_is_mysql_family: bool,
    do_structure: bool,
    do_data: bool,
) -> Result<MysqlStreamSource, String> {
    use sqlx::Row;
    let (mut conn, guard) = mysql_connect(config, password).await?;
    if target_is_mysql_family {
        sqlx::query("SET SESSION lock_wait_timeout=30")
            .execute(&mut conn)
            .await
            .map_err(|error| format!("设置源元数据锁等待上限失败: {error}"))?;
        sqlx::query("SET time_zone = '+00:00'")
            .execute(&mut conn)
            .await
            .map_err(|error| format!("设置源时间会话失败: {error}"))?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut conn)
            .await
            .map_err(|error| format!("设置源数据快照失败: {error}"))?;
        sqlx::Executor::execute(
            &mut conn,
            sqlx::raw_sql("START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY"),
        )
        .await
        .map_err(|error| format!("建立源数据快照失败: {error}"))?;
    }
    let schema_name = if schema.is_empty() {
        config.database.clone().unwrap_or_default()
    } else {
        schema.to_string()
    };
    let source_ref = buffered_table_ref(schema, table);
    sqlx::query(&format!("SELECT * FROM {source_ref} LIMIT 0"))
        .fetch_all(&mut conn)
        .await
        .map_err(|error| format!("锁定源表元数据失败: {error}"))?;
    mysql_validate_live_table(&mut conn, &schema_name, table, do_data, false).await?;
    if do_structure {
        let self_refs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.KEY_COLUMN_USAGE WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND REFERENCED_TABLE_SCHEMA=TABLE_SCHEMA AND REFERENCED_TABLE_NAME=TABLE_NAME")
            .bind(&schema_name)
            .bind(table)
            .fetch_one(&mut conn)
            .await
            .map_err(|error| format!("核验实际源自引用失败: {error}"))?;
        if self_refs > 0 {
            return Err(
                "源表存在自引用外键，原样定义无法经暂存重命名保持引用，已在修改目标前中止".into(),
            );
        }
    }
    if do_data {
        let columns = mysql_migration_column_safety(&mut conn, &schema_name, table).await?;
        for (_, typ, extra) in columns {
            if crate::commands::mysql_migration_safety::unsupported_transfer_type(&typ, &extra) {
                return Err(format!(
                    "实际源字段类型无法无损传输（{typ}/{extra}），已在修改目标前中止"
                ));
            }
        }
    }
    let metadata = sqlx::query("SELECT CAST(COLUMN_NAME AS CHAR CHARACTER SET utf8mb4), CAST(COLUMN_TYPE AS CHAR CHARACTER SET utf8mb4) FROM INFORMATION_SCHEMA.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? ORDER BY ORDINAL_POSITION")
        .bind(&schema_name)
        .bind(table)
        .fetch_all(&mut conn)
        .await
        .map_err(|error| format!("读取源表结构失败: {error}"))?;
    let column_names: Vec<String> = metadata
        .iter()
        .map(|row| row.try_get::<String, _>(0))
        .collect::<Result<_, _>>()
        .map_err(|error| format!("解析源字段名失败: {error}"))?;
    let column_types: Vec<String> = metadata
        .iter()
        .map(|row| row.try_get::<String, _>(1))
        .collect::<Result<_, _>>()
        .map_err(|error| format!("解析源字段类型失败: {error}"))?;
    if column_names.is_empty() {
        return Err("无法确定源表列，迁移中止".into());
    }
    let total_estimate: u64 = sqlx::query(
        "SELECT TABLE_ROWS FROM INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?",
    )
    .bind(&schema_name)
    .bind(table)
    .fetch_optional(&mut conn)
    .await
    .ok()
    .flatten()
    .and_then(|row| row.try_get::<i64, _>(0).ok())
    .unwrap_or(0)
    .max(0) as u64;
    let sql_mode = if target_is_mysql_family {
        Some(
            sqlx::query_scalar("SELECT @@SESSION.sql_mode")
                .fetch_one(&mut conn)
                .await
                .map_err(|error| format!("读取迁移源会话模式失败: {error}"))?,
        )
    } else {
        None
    };
    let native_ddl = if target_is_mysql_family {
        let row = sqlx::query(&format!("SHOW CREATE TABLE {source_ref}"))
            .fetch_one(&mut conn)
            .await
            .map_err(|error| format!("读取源表原始 DDL 失败，已中止迁移: {error}"))?;
        Some(
            row.try_get::<String, _>(1)
                .map_err(|error| format!("解析源表原始 DDL 失败: {error}"))?,
        )
    } else {
        None
    };
    Ok(MysqlStreamSource {
        conn,
        guard,
        source_ref,
        column_names,
        column_types,
        total_estimate,
        sql_mode,
        native_ddl,
    })
}

pub(in crate::commands::db_extra) async fn migrate_mirror_shadow(
    dst_config: &ConnConfig,
    dst_pwd: Option<&str>,
    src_config: &ConnConfig,
    dst_schema: &str,
    dst_table: &str,
    src_table: &str,
    strategy: &str,
    target_exists: bool,
    col_names: &[String],
    col_types: &[String],
    all_rows: &[Vec<Option<String>>],
    batch: usize,
    source_mysql_ddl: Option<&str>,
    disable_fk: bool,
    total_rows: u64,
    start: std::time::Instant,
    emit_progress: &(dyn Fn(&str, u64, u64) + Send + Sync),
) -> Result<MigrateResult, String> {
    let (mut conn, _t) = mysql_connect(dst_config, dst_pwd).await?;
    let dst = if dst_schema.is_empty() {
        q_mysql(&dst_table)
    } else {
        format!("{}.{}", q_mysql(&dst_schema), q_mysql(&dst_table))
    };
    let col_list = col_names
        .iter()
        .map(|c| q_mysql(c))
        .collect::<Vec<_>>()
        .join(", ");
    let n_cols = col_names.len();
    let row_ph = (0..n_cols).map(|_| "?").collect::<Vec<_>>().join(", ");
    // MySQL 预处理参数上限 65535：每批行数按列数封顶，避免宽表报错
    let max_rows = if n_cols == 0 {
        batch as usize
    } else {
        ((65535 / n_cols).max(1)).min(batch as usize)
    };
    // 同引擎使用源端 SHOW CREATE TABLE；仅跨引擎映射列类型。

    if source_mysql_ddl.is_none()
        && matches!(
            src_config.conn_type,
            ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
        )
        && (strategy == "shadow" || !target_exists)
    {
        return Err("源表原始 DDL 不可用，已中止建表，避免生成不一致的目标结构".into());
    }
    if disable_fk {
        let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=0")
            .execute(&mut conn)
            .await;
    }
    let mut migrated_rows: u64 = 0;
    let mut errors: Vec<String> = vec![];

    if strategy == "shadow" {
        // 影子表：建临时表 → 灌数据 → RENAME 原子切换（近零停机，目标表切换前一直可用）
        let shadow = format!("{dst_table}__dbterm_shadow");
        validate_ident(&shadow)?;
        let shadow_q = if dst_schema.is_empty() {
            q_mysql(&shadow)
        } else {
            format!("{}.{}", q_mysql(&dst_schema), q_mysql(&shadow))
        };
        create_mysql_like_or_columns(
            &mut conn,
            &shadow_q,
            &col_names,
            &col_types,
            source_mysql_ddl.as_deref(),
            &src_table,
        )
        .await?;
        for chunk in super::super::bounded_migration_row_chunks(
            all_rows,
            max_rows,
            super::super::MAX_MIGRATION_SQL_BATCH_BYTES,
        ) {
            let all_ph = chunk
                .iter()
                .map(|_| format!("({row_ph})"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = tag_sql(&format!(
                "INSERT INTO {shadow_q} ({col_list}) VALUES {all_ph}"
            ));
            let mut q = sqlx::query(&sql);
            for r in chunk {
                for v in r {
                    q = q.bind(v.as_deref());
                }
            }
            if let Err(e) = q.execute(&mut conn).await {
                let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {shadow_q}")))
                    .execute(&mut conn)
                    .await;
                if disable_fk {
                    let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
                        .execute(&mut conn)
                        .await;
                }
                return Err(format!("影子表写入失败: {e}"));
            }
            migrated_rows += chunk.len() as u64;
            emit_progress("migrating", total_rows, migrated_rows);
        }
        // 原子切换：RENAME TABLE 对多表是原子操作
        let swap = if target_exists {
            let old = format!("{dst_table}__dbterm_old");
            validate_ident(&old)?;
            let old_q = if dst_schema.is_empty() {
                q_mysql(&old)
            } else {
                format!("{}.{}", q_mysql(&dst_schema), q_mysql(&old))
            };
            sqlx::query(&tag_sql(&format!(
                "RENAME TABLE {dst} TO {old_q}, {shadow_q} TO {dst}"
            )))
            .execute(&mut conn)
            .await
            .map(|_| Some(old_q))
        } else {
            sqlx::query(&tag_sql(&format!("RENAME TABLE {shadow_q} TO {dst}")))
                .execute(&mut conn)
                .await
                .map(|_| None)
        };
        match swap {
            Ok(old_opt) => {
                if let Some(old_q) = old_opt {
                    let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {old_q}")))
                        .execute(&mut conn)
                        .await;
                }
            }
            Err(e) => {
                let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {shadow_q}")))
                    .execute(&mut conn)
                    .await;
                if disable_fk {
                    let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
                        .execute(&mut conn)
                        .await;
                }
                return Err(format!("原子切换失败: {e}"));
            }
        }
    } else {
        // 镜像同步：目标不存在则建表；按主键 UPSERT 写入；删除源中已不存在的行
        if !target_exists {
            create_mysql_like_or_columns(
                &mut conn,
                &dst,
                &col_names,
                &col_types,
                source_mysql_ddl.as_deref(),
                &src_table,
            )
            .await?;
        }
        let schema_q = if dst_schema.is_empty() {
            dst_config.database.clone().unwrap_or_default()
        } else {
            dst_schema.to_string()
        };
        let pk: Vec<String> = sqlx::query(
                "SELECT COLUMN_NAME FROM INFORMATION_SCHEMA.STATISTICS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND INDEX_NAME='PRIMARY' ORDER BY SEQ_IN_INDEX"
            ).bind(&schema_q).bind(&dst_table).fetch_all(&mut conn).await.ok()
             .map(|rs| {
                 use sqlx::Row;
                 rs.iter().filter_map(|r| r.try_get::<String, _>(0).ok()).collect()
             })
             .unwrap_or_default();
        if pk.is_empty() {
            if disable_fk {
                let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
                    .execute(&mut conn)
                    .await;
            }
            return Err("镜像同步要求目标表有主键（用于识别并删除源中已删除的行）".into());
        }
        let pk_idx: Option<Vec<usize>> = pk
            .iter()
            .map(|p| col_names.iter().position(|c| c == p))
            .collect();
        let pk_idx = match pk_idx {
            Some(v) => v,
            None => {
                if disable_fk {
                    let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
                        .execute(&mut conn)
                        .await;
                }
                return Err("镜像同步要求迁移列包含全部主键列".into());
            }
        };
        // UPSERT 灌入全部源行
        let pk_set: std::collections::HashSet<&String> = pk.iter().collect();
        let sets = col_names
            .iter()
            .filter(|c| !pk_set.contains(*c))
            .map(|c| {
                let qc = q_mysql(c);
                format!("{qc}=VALUES({qc})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let dup = if sets.is_empty() {
            String::new()
        } else {
            format!(" ON DUPLICATE KEY UPDATE {sets}")
        };
        for chunk in super::super::bounded_migration_row_chunks(
            all_rows,
            max_rows,
            super::super::MAX_MIGRATION_SQL_BATCH_BYTES,
        ) {
            let all_ph = chunk
                .iter()
                .map(|_| format!("({row_ph})"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = tag_sql(&format!(
                "INSERT INTO {dst} ({col_list}) VALUES {all_ph}{dup}"
            ));
            let mut q = sqlx::query(&sql);
            for r in chunk {
                for v in r {
                    q = q.bind(v.as_deref());
                }
            }
            if let Err(e) = q.execute(&mut conn).await {
                if disable_fk {
                    let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
                        .execute(&mut conn)
                        .await;
                }
                return Err(format!("镜像写入失败: {e}"));
            }
            migrated_rows += chunk.len() as u64;
            emit_progress("migrating", total_rows, migrated_rows);
        }
        // 删除源中已不存在的行：用临时表收集源主键，再 LEFT JOIN 反查删除（避免超长 NOT IN / 参数上限）
        if all_rows.is_empty() {
            if let Err(e) = sqlx::query(&tag_sql(&format!("DELETE FROM {dst}")))
                .execute(&mut conn)
                .await
            {
                errors.push(format!("删除孤立行失败: {e}"));
            }
        } else {
            let pk_cols_q = pk.iter().map(|c| q_mysql(c)).collect::<Vec<_>>().join(", ");
            let pk_ph = (0..pk.len()).map(|_| "?").collect::<Vec<_>>().join(", ");
            let tmp = "_dbterm_mirror_pk";
            let _ = sqlx::query(&format!("DROP TEMPORARY TABLE IF EXISTS {tmp}"))
                .execute(&mut conn)
                .await;
            // CTAS 复制主键列的精确类型（WHERE 1=0 不取数据）
            if let Err(e) = sqlx::query(&tag_sql(&format!(
                "CREATE TEMPORARY TABLE {tmp} AS SELECT {pk_cols_q} FROM {dst} WHERE 1=0"
            )))
            .execute(&mut conn)
            .await
            {
                errors.push(format!("创建主键临时表失败，跳过删除孤立行: {e}"));
            } else {
                let _ = sqlx::query(&format!("ALTER TABLE {tmp} ADD INDEX idx_pk ({pk_cols_q})"))
                    .execute(&mut conn)
                    .await;
                let max_pk_rows = ((65535 / pk.len()).max(1)).min(batch as usize);
                let mut ok = true;
                for chunk in super::super::bounded_migration_row_chunks(
                    all_rows,
                    max_pk_rows,
                    super::super::MAX_MIGRATION_SQL_BATCH_BYTES,
                ) {
                    let all_ph = chunk
                        .iter()
                        .map(|_| format!("({pk_ph})"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let sql = format!("INSERT INTO {tmp} ({pk_cols_q}) VALUES {all_ph}");
                    let mut q = sqlx::query(&sql);
                    for r in chunk {
                        for &i in &pk_idx {
                            q = q.bind(r[i].as_deref());
                        }
                    }
                    if let Err(e) = q.execute(&mut conn).await {
                        errors.push(format!("收集源主键失败: {e}"));
                        ok = false;
                        break;
                    }
                }
                if ok {
                    let on = pk
                        .iter()
                        .map(|c| {
                            let qc = q_mysql(c);
                            format!("d.{qc}=t.{qc}")
                        })
                        .collect::<Vec<_>>()
                        .join(" AND ");
                    let first_pk = q_mysql(&pk[0]);
                    let del = tag_sql(&super::mysql::mirror_prune_missing_sql(
                        &dst, tmp, &on, &first_pk,
                    ));
                    if let Err(e) = sqlx::query(&del).execute(&mut conn).await {
                        errors.push(format!("删除孤立行失败: {e}"));
                    }
                }
                let _ = sqlx::query(&format!("DROP TEMPORARY TABLE IF EXISTS {tmp}"))
                    .execute(&mut conn)
                    .await;
            }
        }
    }

    if disable_fk {
        let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
            .execute(&mut conn)
            .await;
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
    dst_config: &ConnConfig,
    dst_pwd: Option<&str>,
    dst_schema: &str,
    dst_table: &str,
    target_exists: bool,
    col_names: &[String],
    col_types: &[String],
    source_mysql_ddl: Option<&str>,
    src_table: &str,
    disable_fk: bool,
    batch: usize,
    total_estimate: u64,
    mut rows: futures::stream::BoxStream<'_, Result<Vec<Option<String>>, sqlx::Error>>,
    start: std::time::Instant,
    emit_progress: &(dyn Fn(&str, u64, u64) + Send + Sync),
) -> Result<MigrateResult, String> {
    use futures::TryStreamExt;

    let (mut conn, _tunnel) = mysql_connect(dst_config, dst_pwd).await?;
    let dst = qualified(dst_schema, dst_table);
    let shadow_name = format!("{dst_table}__dbterm_shadow");
    validate_ident(&shadow_name)?;
    let shadow = qualified(dst_schema, &shadow_name);
    let target_columns = col_names
        .iter()
        .map(|column| q_mysql(column))
        .collect::<Vec<_>>()
        .join(", ");
    if disable_fk {
        sqlx::query("SET FOREIGN_KEY_CHECKS=0")
            .execute(&mut conn)
            .await
            .map_err(|error| format!("关闭外键检查失败: {error}"))?;
    }
    if let Err(error) = create_mysql_like_or_columns(
        &mut conn,
        &shadow,
        col_names,
        col_types,
        source_mysql_ddl,
        src_table,
    )
    .await
    {
        if disable_fk {
            let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
                .execute(&mut conn)
                .await;
        }
        return Err(error);
    }

    let n_cols = col_names.len();
    let max_rows = shadow_batch_limit(n_cols, batch);
    let mut chunk = Vec::with_capacity(max_rows);
    let mut migrated_rows = 0u64;
    let mut source_error = None;
    loop {
        let row = match rows.try_next().await {
            Ok(Some(row)) => row,
            Ok(None) => break,
            Err(error) => {
                source_error = Some(format!("读取源数据失败: {error}"));
                break;
            }
        };
        if row.len() != n_cols {
            source_error = Some("源行字段数与影子表列数不一致".into());
            break;
        }
        chunk.push(row);
        if chunk.len() == max_rows {
            if let Err(error) =
                insert_shadow_batch(&mut conn, &shadow, &target_columns, &chunk).await
            {
                source_error = Some(format!("影子表写入失败: {error}"));
                break;
            }
            migrated_rows += chunk.len() as u64;
            chunk.clear();
            emit_progress("migrating", total_estimate, migrated_rows);
        }
    }
    if source_error.is_none() && !chunk.is_empty() {
        if let Err(error) = insert_shadow_batch(&mut conn, &shadow, &target_columns, &chunk).await {
            source_error = Some(format!("影子表写入失败: {error}"));
        } else {
            migrated_rows += chunk.len() as u64;
            emit_progress("migrating", total_estimate, migrated_rows);
        }
    }
    if let Some(error) = source_error {
        let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {shadow}")))
            .execute(&mut conn)
            .await;
        if disable_fk {
            let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
                .execute(&mut conn)
                .await;
        }
        return Err(error);
    }

    let swap = if target_exists {
        let old_name = format!("{dst_table}__dbterm_old");
        validate_ident(&old_name)?;
        let old = qualified(dst_schema, &old_name);
        sqlx::query(&tag_sql(&format!(
            "RENAME TABLE {dst} TO {old}, {shadow} TO {dst}"
        )))
        .execute(&mut conn)
        .await
        .map(|_| Some(old))
    } else {
        sqlx::query(&tag_sql(&format!("RENAME TABLE {shadow} TO {dst}")))
            .execute(&mut conn)
            .await
            .map(|_| None)
    };
    match swap {
        Ok(old) => {
            if let Some(old) = old {
                let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {old}")))
                    .execute(&mut conn)
                    .await;
            }
        }
        Err(error) => {
            let _ = sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {shadow}")))
                .execute(&mut conn)
                .await;
            if disable_fk {
                let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
                    .execute(&mut conn)
                    .await;
            }
            return Err(format!("原子切换失败: {error}"));
        }
    }
    if disable_fk {
        let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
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

async fn insert_shadow_batch(
    conn: &mut sqlx::mysql::MySqlConnection,
    shadow: &str,
    columns: &str,
    rows: &[Vec<Option<String>>],
) -> Result<(), sqlx::Error> {
    let row_ph = format!(
        "({})",
        (0..rows[0].len())
            .map(|_| "?")
            .collect::<Vec<_>>()
            .join(", ")
    );
    let values = vec![row_ph; rows.len()].join(", ");
    let sql = tag_sql(&format!("INSERT INTO {shadow} ({columns}) VALUES {values}"));
    let mut query = sqlx::query(&sql);
    for row in rows {
        for value in row {
            query = query.bind(value.as_deref());
        }
    }
    query.execute(conn).await.map(|_| ())
}
pub(in crate::commands::db_extra) fn to_mysql_type(raw: &str) -> String {
    let (base, len) = base_and_len(raw);
    match base.as_str() {
        "VARCHAR" | "CHARACTER VARYING" | "VARCHAR2" | "NVARCHAR" | "NVARCHAR2" => {
            format!("VARCHAR({})", len.unwrap_or_else(|| "255".into()))
        }
        "CHAR" | "CHARACTER" | "NCHAR" | "BPCHAR" => {
            format!("CHAR({})", len.unwrap_or_else(|| "1".into()))
        }
        "TEXT" | "CLOB" | "NCLOB" | "NTEXT" | "LONGTEXT" | "MEDIUMTEXT" | "TINYTEXT" | "STRING"
        | "FIXEDSTRING" => "LONGTEXT".into(),
        "TINYINT" => "TINYINT".into(),
        "SMALLINT" | "INT2" => "SMALLINT".into(),
        "MEDIUMINT" => "MEDIUMINT".into(),
        "INT" | "INTEGER" | "INT4" | "SERIAL" => "INT".into(),
        "BIGINT" | "INT8" | "BIGSERIAL" => "BIGINT".into(),
        "DECIMAL" | "NUMERIC" | "NUMBER" => match len {
            Some(a) => format!("DECIMAL({a})"),
            None => "DECIMAL(38,10)".into(),
        },
        "REAL" | "FLOAT" | "FLOAT4" | "BINARY_FLOAT" => "FLOAT".into(),
        "DOUBLE" | "DOUBLE PRECISION" | "FLOAT8" | "BINARY_DOUBLE" => "DOUBLE".into(),
        "BOOL" | "BOOLEAN" | "BIT" => "TINYINT(1)".into(),
        "DATE" => "DATE".into(),
        "TIME" => "TIME".into(),
        "TIMESTAMP"
        | "TIMESTAMPTZ"
        | "DATETIME"
        | "DATETIME2"
        | "SMALLDATETIME"
        | "DATETIMEOFFSET"
        | "TIMESTAMP WITHOUT TIME ZONE"
        | "TIMESTAMP WITH TIME ZONE" => "DATETIME".into(),
        "BLOB" | "BYTEA" | "BINARY" | "VARBINARY" | "IMAGE" | "TINYBLOB" | "MEDIUMBLOB"
        | "LONGBLOB" | "RAW" => "LONGBLOB".into(),
        "JSON" | "JSONB" => "JSON".into(),
        "UUID" | "UNIQUEIDENTIFIER" => "CHAR(36)".into(),
        _ => "LONGTEXT".into(),
    }
}

pub(in crate::commands::db_extra) async fn create_mysql_table_mapped(
    conn: &mut sqlx::mysql::MySqlConnection,
    tbl: &str,
    col_names: &[String],
    col_types: &[String],
) -> Result<(), String> {
    let cols: Vec<String> = col_names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let raw_type = col_types.get(i).map(|s| s.as_str()).unwrap_or("");
            let mysql_type = if raw_type.is_empty() {
                "LONGTEXT".to_string()
            } else {
                to_mysql_type(raw_type)
            };
            format!("  {} {}", q_mysql(name), mysql_type)
        })
        .collect();
    let sql = tag_sql(&format!("CREATE TABLE {} (\n{}\n)", tbl, cols.join(",\n")));
    sqlx::query(&sql)
        .execute(conn)
        .await
        .map_err(|e| format!("创建 MySQL 目标表失败: {e}"))?;
    Ok(())
}

pub(in crate::commands::db_extra) fn migration_preflight_is_mysql_pair(
    source: &ConnType,
    target: &ConnType,
) -> bool {
    let is_mysql_family = |kind: &ConnType| {
        matches!(
            kind,
            ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
        )
    };
    is_mysql_family(source) && is_mysql_family(target)
}

pub(in crate::commands::db_extra) async fn validate_safe_pair(
    src_config: &ConnConfig,
    src_password: Option<&str>,
    dst_config: &ConnConfig,
    dst_password: Option<&str>,
    src_schema: &str,
    src_table: &str,
    dst_schema: &str,
    dst_table: &str,
    strategy: &str,
    do_structure: bool,
    do_data: bool,
    clear_before_insert: bool,
    has_column_map: bool,
    disable_fk: bool,
    error_mode: &str,
    conflict: &str,
    use_tx: bool,
) -> Result<(), String> {
    use sqlx::Row;
    let source_schema = if src_schema.is_empty() {
        src_config.database.as_deref().unwrap_or("")
    } else {
        src_schema
    };
    let target_schema = if dst_schema.is_empty() {
        dst_config.database.as_deref().unwrap_or("")
    } else {
        dst_schema
    };
    if source_schema.is_empty() || target_schema.is_empty() {
        return Err("安全迁移必须明确选择源数据库和目标数据库".into());
    }
    let (mut target_conn, _target_guard) = mysql_connect(dst_config, dst_password).await?;
    let (mut source_conn, _source_guard) = mysql_connect(src_config, src_password).await?;
    mysql_validate_migration_target(
        &mut source_conn,
        &mut target_conn,
        source_schema,
        src_table,
        target_schema,
        dst_table,
    )
    .await?;
    let target_engine: Option<String> = sqlx::query_scalar(
        "SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?",
    )
    .bind(target_schema)
    .bind(dst_table)
    .fetch_optional(&mut target_conn)
    .await
    .map_err(|error| format!("检查目标表失败: {error}"))?
    .flatten();
    if ((do_structure && strategy == "replace") || clear_before_insert) && target_engine.is_some() {
        let referenced: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.KEY_COLUMN_USAGE WHERE REFERENCED_TABLE_SCHEMA=? AND REFERENCED_TABLE_NAME=?")
            .bind(target_schema)
            .bind(dst_table)
            .fetch_one(&mut target_conn)
            .await
            .map_err(|error| format!("检查目标外键依赖失败: {error}"))?;
        let triggers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE EVENT_OBJECT_SCHEMA=? AND EVENT_OBJECT_TABLE=?")
            .bind(target_schema)
            .bind(dst_table)
            .fetch_one(&mut target_conn)
            .await
            .map_err(|error| format!("检查目标触发器失败: {error}"))?;
        if referenced > 0 || triggers > 0 {
            return Err(
                "目标表存在外键引用或触发器，覆盖重建无法保证关系和行为安全，已保留原表并中止"
                    .into(),
            );
        }
    }
    if do_data && !do_structure && target_engine.as_deref() != Some("InnoDB") {
        return Err("目标表不存在或不支持 InnoDB 事务，已中止数据迁移".into());
    }
    if do_data {
        let triggers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE EVENT_OBJECT_SCHEMA=? AND EVENT_OBJECT_TABLE=?")
            .bind(target_schema)
            .bind(dst_table)
            .fetch_one(&mut target_conn)
            .await
            .map_err(|error| format!("检查目标触发器失败: {error}"))?;
        if triggers > 0 {
            return Err("目标表存在触发器，写入可能改变数据或其他表，已中止迁移".into());
        }
    }
    if !matches!(strategy, "replace" | "skip" | "append" | "truncate")
        || (do_structure && !matches!(strategy, "replace" | "skip"))
    {
        return Err(
            "该迁移策略无法保证源表结构和恢复安全，请使用「覆盖重建」或「已存在则跳过」".into(),
        );
    }
    if has_column_map {
        return Err("列映射迁移尚不能保证完整结构与数据保真，已拒绝执行".into());
    }
    if disable_fk || error_mode != "stop" || conflict != "error" || (do_data && !use_tx) {
        return Err("安全迁移要求启用事务回滚、保持外键检查、遇错中止且不忽略冲突".into());
    }
    if do_data && !do_structure {
        let source_ref = format!("{}.{}", q_mysql(source_schema), q_mysql(src_table));
        let target_ref = format!("{}.{}", q_mysql(target_schema), q_mysql(dst_table));
        let source = sqlx::query(&format!("SHOW CREATE TABLE {source_ref}"))
            .fetch_one(&mut source_conn)
            .await
            .map_err(|error| format!("读取源结构失败: {error}"))?;
        let target = sqlx::query(&format!("SHOW CREATE TABLE {target_ref}"))
            .fetch_one(&mut target_conn)
            .await
            .map_err(|error| format!("读取目标结构失败: {error}"))?;
        let source: String = source
            .try_get(1)
            .map_err(|error| format!("解析源结构失败: {error}"))?;
        let target: String = target
            .try_get(1)
            .map_err(|error| format!("解析目标结构失败: {error}"))?;
        if mysql_apply_ddl(&source, src_table, &target_ref)?
            != mysql_apply_ddl(&target, dst_table, &target_ref)?
        {
            return Err("仅数据迁移的源目标结构不一致，已在清空或写入目标前中止".into());
        }
    }
    if do_structure {
        let triggers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE EVENT_OBJECT_SCHEMA=? AND EVENT_OBJECT_TABLE=?")
            .bind(source_schema)
            .bind(src_table)
            .fetch_one(&mut source_conn)
            .await
            .map_err(|error| format!("检查源表触发器失败: {error}"))?;
        if triggers > 0 {
            return Err("源表包含触发器，当前迁移无法完整复制其行为，已在修改目标前中止".into());
        }
        if src_table != dst_table {
            let self_refs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.KEY_COLUMN_USAGE WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND REFERENCED_TABLE_SCHEMA=TABLE_SCHEMA AND REFERENCED_TABLE_NAME=TABLE_NAME")
                .bind(source_schema)
                .bind(src_table)
                .fetch_one(&mut source_conn)
                .await
                .map_err(|error| format!("检查源表自引用失败: {error}"))?;
            if self_refs > 0 {
                return Err("源表包含自引用外键，改名复制会改变引用关系，已中止迁移".into());
            }
        }
    }
    let columns = mysql_migration_column_safety(&mut source_conn, source_schema, src_table).await?;
    if columns.is_empty() {
        return Err("源表不存在或无法读取完整元数据，已中止迁移".into());
    }
    if do_data {
        for (name, typ, extra) in columns {
            if crate::commands::mysql_migration_safety::unsupported_transfer_type(&typ, &extra) {
                return Err(format!("字段 {name}（{typ} / {extra}）尚不支持无损数据传输，已在修改目标前中止；可单独复制表结构"));
            }
        }
        let schema_ref = format!("{}.{}", q_mysql(source_schema), q_mysql(src_table));
        let engine: String = sqlx::query_scalar(
            "SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?",
        )
        .bind(source_schema)
        .bind(src_table)
        .fetch_one(&mut source_conn)
        .await
        .map_err(|error| format!("读取源存储引擎失败: {error}"))?;
        if !engine.eq_ignore_ascii_case("InnoDB") {
            return Err(format!(
                "{schema_ref} 使用 {engine}，无法保证事务恢复，已中止数据迁移"
            ));
        }
    }
    Ok(())
}

pub(in crate::commands::db_extra) async fn recover_buffered_target(
    config: &ConnConfig,
    password: Option<&str>,
    backup: &str,
    target: &str,
    write_result: Result<(), String>,
    failed_rows: u64,
) -> Result<(), String> {
    let (mut conn, _guard) = mysql_connect(config, password).await?;
    if write_result.is_ok() && failed_rows == 0 {
        sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {backup}")))
            .execute(&mut conn)
            .await
            .map_err(|error| format!("迁移完成但清理旧表备份失败，备份仍保留: {error}"))?;
    } else {
        sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {target}")))
            .execute(&mut conn)
            .await
            .map_err(|error| format!("迁移失败；目标表清理失败，旧表备份仍在 {backup}: {error}"))?;
        sqlx::query(&tag_sql(&format!("RENAME TABLE {backup} TO {target}")))
            .execute(&mut conn)
            .await
            .map_err(|error| format!("迁移失败；恢复旧表失败，旧表备份仍在 {backup}: {error}"))?;
    }
    write_result
}

pub(in crate::commands::db_extra) async fn mysql_validate_migration_target(
    source: &mut sqlx::MySqlConnection,
    target: &mut sqlx::MySqlConnection,
    source_schema: &str,
    source_table: &str,
    target_schema: &str,
    target_table: &str,
) -> Result<(), String> {
    if !source_schema.eq_ignore_ascii_case(target_schema)
        || !source_table.eq_ignore_ascii_case(target_table)
    {
        return Ok(());
    }
    // MySQL named locks are instance-wide and let aliases (including alternate
    // host spellings and SSH tunnels) prove whether both sessions hit one server.
    let lock_name = format!("dbterm:mig:{}", uuid::Uuid::new_v4().simple());
    let acquired: Option<i64> = sqlx::query_scalar("SELECT GET_LOCK(?, 0)")
        .bind(&lock_name)
        .fetch_one(&mut *source)
        .await
        .map_err(|e| format!("无法核实源目标是否为同一数据库实例，已中止迁移: {e}"))?;
    if acquired != Some(1) {
        return Err("无法核实源目标是否为同一数据库实例，已中止迁移".into());
    }
    let target_result: Result<Option<i64>, sqlx::Error> =
        sqlx::query_scalar("SELECT GET_LOCK(?, 0)")
            .bind(&lock_name)
            .fetch_one(&mut *target)
            .await;
    let _ = sqlx::query("SELECT RELEASE_LOCK(?)")
        .bind(&lock_name)
        .execute(&mut *source)
        .await;
    match target_result {
        Ok(Some(1)) => {
            let _ = sqlx::query("SELECT RELEASE_LOCK(?)")
                .bind(&lock_name)
                .execute(&mut *target)
                .await;
            Ok(())
        }
        Ok(_) => {
            Err("源表与目标表的库名、表名相同且连接指向同一数据库实例，已拒绝迁移以保护源表".into())
        }
        Err(e) => Err(format!(
            "无法核实源目标是否为同一数据库实例，已中止迁移: {e}"
        )),
    }
}

pub(in crate::commands::db_extra) async fn mysql_migration_column_safety(
    conn: &mut sqlx::MySqlConnection,
    schema: &str,
    table: &str,
) -> Result<Vec<(String, String, String)>, String> {
    use sqlx::Row;
    let rows = sqlx::query("SELECT CAST(COLUMN_NAME AS CHAR CHARACTER SET utf8mb4), CAST(DATA_TYPE AS CHAR CHARACTER SET utf8mb4), CAST(EXTRA AS CHAR CHARACTER SET utf8mb4) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? ORDER BY ORDINAL_POSITION")
        .bind(schema).bind(table).fetch_all(conn).await
        .map_err(|e| format!("读取源字段安全信息失败: {e}"))?;
    rows.iter()
        .map(|row| {
            Ok((
                row.try_get(0)
                    .map_err(|e| format!("解析源字段名失败: {e}"))?,
                row.try_get(1).map_err(|e| format!("解析源类型失败: {e}"))?,
                row.try_get(2)
                    .map_err(|e| format!("解析源字段属性失败: {e}"))?,
            ))
        })
        .collect()
}

pub(in crate::commands::db_extra) async fn target_table_exists(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<bool, String> {
    let (mut conn, _guard) = super::super::super::mysql_connect(config, password).await?;
    let target = if schema.is_empty() {
        q_mysql(table)
    } else {
        format!("{}.{}", q_mysql(schema), q_mysql(table))
    };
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
    let source = if schema.is_empty() {
        q_mysql(table)
    } else {
        format!("{}.{}", q_mysql(schema), q_mysql(table))
    };
    let projection = selected_columns
        .map(|columns| {
            columns
                .iter()
                .map(|column| q_mysql(column))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_else(|| "*".to_string());
    format!("SELECT {projection} FROM {source}{where_sql}{limit_sql}")
}

pub(in crate::commands::db_extra) async fn read_buffered_source(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    selected_columns: Option<&[String]>,
    where_sql: &str,
    limit_sql: &str,
    read_source_ddl: bool,
) -> Result<
    (
        Vec<String>,
        Vec<Vec<Option<String>>>,
        Vec<String>,
        Vec<String>,
        Option<String>,
    ),
    String,
> {
    use sqlx::{Column, Row};
    let (mut conn, _guard) = mysql_connect(config, password).await?;
    let source_ref = buffered_table_ref(schema, table);
    let source_ddl = if read_source_ddl {
        let ddl_row = sqlx::query(&format!("SHOW CREATE TABLE {source_ref}"))
            .fetch_one(&mut conn)
            .await
            .map_err(|error| format!("读取源表原始 DDL 失败，已中止迁移: {error}"))?;
        Some(
            ddl_row
                .try_get::<String, _>(1)
                .map_err(|error| format!("解析源表原始 DDL 失败，已中止迁移: {error}"))?,
        )
    } else {
        None
    };
    let schema_name = if schema.is_empty() {
        config.database.clone().unwrap_or_default()
    } else {
        schema.to_string()
    };
    let mut meta_names = Vec::new();
    let mut col_types = Vec::new();
    if !schema_name.is_empty() {
        if let Ok(type_rows) = sqlx::query(
            "SELECT CAST(COLUMN_NAME AS CHAR CHARACTER SET utf8mb4), CAST(COLUMN_TYPE AS CHAR CHARACTER SET utf8mb4) FROM INFORMATION_SCHEMA.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? ORDER BY ORDINAL_POSITION"
        )
        .bind(&schema_name)
        .bind(table)
        .fetch_all(&mut conn)
        .await
        {
            meta_names = type_rows.iter().filter_map(|row| row.try_get::<String, _>(0).ok()).collect();
            col_types = type_rows.iter().filter_map(|row| row.try_get::<String, _>(1).ok()).collect();
        }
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
    let values = rows.iter().map(mysql_row_to_strings).collect();
    Ok((columns, values, meta_names, col_types, source_ddl))
}

fn buffered_table_ref(schema: &str, table: &str) -> String {
    if schema.is_empty() {
        q_mysql(table)
    } else {
        format!("{}.{}", q_mysql(schema), q_mysql(table))
    }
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
    disable_fk: bool,
    clear_before_insert: bool,
    skip_errors: bool,
    total_rows: u64,
    emit: &(dyn Fn(&str, u64, u64) + Send + Sync),
) -> Result<(u64, u64, Vec<String>), String> {
    let (mut conn, _guard) = mysql_connect(config, password).await?;
    let target = buffered_table_ref(schema, table);
    let columns = col_names
        .iter()
        .map(|column| q_mysql(column))
        .collect::<Vec<_>>()
        .join(", ");
    let row_placeholders = (0..col_names.len())
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(", ");
    let verb = if conflict == "ignore" {
        "INSERT IGNORE INTO"
    } else {
        "INSERT INTO"
    };
    let duplicate = if conflict == "upsert" {
        let sets = col_names
            .iter()
            .map(|column| {
                let quoted = q_mysql(column);
                format!("{quoted}=VALUES({quoted})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(" ON DUPLICATE KEY UPDATE {sets}")
    } else {
        String::new()
    };

    if disable_fk {
        let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=0")
            .execute(&mut conn)
            .await;
    }
    if use_transaction {
        sqlx::Executor::execute(&mut conn, sqlx::raw_sql("START TRANSACTION"))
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
            if disable_fk {
                let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
                    .execute(&mut conn)
                    .await;
            }
            return Err(format!("清空目标表失败: {error}"));
        }
    }

    let mut migrated = 0;
    let mut failed = 0;
    let mut errors = Vec::new();
    if skip_errors {
        for row in rows {
            let sql = tag_sql(&format!(
                "{verb} {target} ({columns}) VALUES ({row_placeholders}){duplicate}"
            ));
            let mut query = sqlx::query(&sql);
            for value in row {
                query = query.bind(value.as_deref());
            }
            match query.execute(&mut conn).await {
                Ok(_) => migrated += 1,
                Err(error) => {
                    failed += 1;
                    if errors.len() < 50 {
                        errors.push(format!("行写入失败: {error}"));
                    }
                }
            }
            if (migrated + failed) % batch_size.max(1) as u64 == 0 {
                emit("migrating", total_rows, migrated);
            }
        }
    } else {
        for chunk in rows.chunks(batch_size.max(1)) {
            let values = chunk
                .iter()
                .map(|_| format!("({row_placeholders})"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = tag_sql(&format!(
                "{verb} {target} ({columns}) VALUES {values}{duplicate}"
            ));
            let mut query = sqlx::query(&sql);
            for row in chunk {
                for value in row {
                    query = query.bind(value.as_deref());
                }
            }
            if let Err(error) = query.execute(&mut conn).await {
                if use_transaction {
                    let _ = sqlx::query("ROLLBACK").execute(&mut conn).await;
                }
                if disable_fk {
                    let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
                        .execute(&mut conn)
                        .await;
                }
                return Err(format!("批量写入失败: {error}"));
            }
            migrated += chunk.len() as u64;
            emit("migrating", total_rows, migrated);
        }
    }

    if use_transaction {
        sqlx::Executor::execute(&mut conn, sqlx::raw_sql("COMMIT"))
            .await
            .map_err(|error| format!("提交事务失败: {error}"))?;
    }
    if disable_fk {
        let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
            .execute(&mut conn)
            .await;
    }
    Ok((migrated, failed, errors))
}

pub(in crate::commands::db_extra) async fn create_target_structure(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    source_table: &str,
    source_is_mysql_family: bool,
    source_ddl: Option<&str>,
    col_names: &[String],
    col_types: &[String],
    backup_first: bool,
    keep_backup_for_data: bool,
    timestamp: u128,
) -> Result<Option<(String, String)>, String> {
    let (mut conn, _guard) = mysql_connect(config, password).await?;
    let target = buffered_table_ref(schema, table);
    let rewritten_ddl = source_ddl
        .map(|raw| mysql_apply_ddl(raw, source_table, &target))
        .transpose()?;
    if source_is_mysql_family && rewritten_ddl.is_none() {
        return Err("源表原始 DDL 不可用，已中止建表，避免生成不一致的目标结构".into());
    }

    let mut retained_backup = None;
    if backup_first {
        let backup_name = format!("__mig_bak_{table}_{timestamp}");
        let backup = buffered_table_ref(schema, &backup_name);
        sqlx::query(&tag_sql(&format!("RENAME TABLE {target} TO {backup}")))
            .execute(&mut conn)
            .await
            .map_err(|error| format!("备份旧表失败: {error}"))?;
        let create_result = if let Some(ddl) = &rewritten_ddl {
            sqlx::query(&tag_sql(ddl))
                .execute(&mut conn)
                .await
                .map(|_| ())
                .map_err(|error| format!("按源表原始 DDL 创建目标表失败: {error}"))
        } else if !col_types.is_empty() {
            create_mysql_table_mapped(&mut conn, &target, col_names, col_types).await
        } else {
            create_mysql_table_from_columns(&mut conn, &target, col_names).await
        };
        if let Err(error) = create_result {
            let _ = sqlx::query(&tag_sql(&format!("RENAME TABLE {backup} TO {target}")))
                .execute(&mut conn)
                .await;
            return Err(error);
        }
        if keep_backup_for_data {
            retained_backup = Some((backup, target));
        } else {
            sqlx::query(&tag_sql(&format!("DROP TABLE IF EXISTS {backup}")))
                .execute(&mut conn)
                .await
                .map_err(|error| format!("清理旧表备份失败: {error}"))?;
        }
    } else if let Some(ddl) = rewritten_ddl {
        sqlx::query(&tag_sql(&ddl))
            .execute(&mut conn)
            .await
            .map_err(|error| format!("按源表原始 DDL 创建目标表失败: {error}"))?;
    } else if !col_types.is_empty() {
        create_mysql_table_mapped(&mut conn, &target, col_names, col_types).await?;
    } else {
        create_mysql_table_from_columns(&mut conn, &target, col_names).await?;
    }
    Ok(retained_backup)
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
    native_ddl: Option<&str>,
    source_sql_mode: Option<&str>,
    source_table: &str,
) -> Result<Option<DstSetup>, String> {
    let (mut conn, guard) = mysql_connect(config, password).await?;
    let source_mode =
        source_sql_mode.ok_or("源表 DDL 缺少对应会话 SQL 模式，已在修改目标前中止")?;
    let target_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
        .fetch_one(&mut conn)
        .await
        .map_err(|error| format!("读取迁移目标会话模式失败: {error}"))?;
    validate_schema_sql_modes(source_mode, &target_mode)?;
    sqlx::query("SET SESSION lock_wait_timeout=30, SESSION innodb_lock_wait_timeout=30")
        .execute(&mut conn)
        .await
        .map_err(|error| format!("设置目标锁等待上限失败: {error}"))?;
    sqlx::query("SET SESSION FOREIGN_KEY_CHECKS=1")
        .execute(&mut conn)
        .await
        .map_err(|error| format!("开启目标外键检查失败: {error}"))?;
    let fk_checks: i64 = sqlx::query_scalar("SELECT @@SESSION.foreign_key_checks")
        .fetch_one(&mut conn)
        .await
        .map_err(|error| format!("核验目标外键检查失败: {error}"))?;
    if fk_checks != 1 {
        return Err("目标外键检查未开启，已中止迁移".into());
    }
    sqlx::query("SET time_zone = '+00:00'")
        .execute(&mut conn)
        .await
        .map_err(|error| format!("设置目标时间会话失败: {error}"))?;
    sqlx::query("SET SESSION sql_mode = CONCAT(@@SESSION.sql_mode, ',NO_AUTO_VALUE_ON_ZERO')")
        .execute(&mut conn)
        .await
        .map_err(|error| format!("设置零值自增保护失败: {error}"))?;

    let target = buffered_table_ref(schema, table);
    let schema_expr = if schema.is_empty() {
        "DATABASE()".to_string()
    } else {
        format!("'{}'", schema.replace('\'', "\\'"))
    };
    let exists_sql = format!(
        "SELECT COUNT(*) FROM INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA={schema_expr} AND TABLE_NAME='{}'",
        table.replace('\'', "\\'")
    );
    let exists = sqlx::query_scalar::<_, i64>(&exists_sql)
        .fetch_one(&mut conn)
        .await
        .map_err(|error| format!("确认目标表是否存在失败: {error}"))?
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
    if exists && (clear_before_insert || (do_structure && strategy == "replace")) {
        let dependency_schema = if schema.is_empty() {
            sqlx::query_scalar::<_, String>("SELECT DATABASE()")
                .fetch_one(&mut conn)
                .await
                .map_err(|error| format!("读取目标数据库失败: {error}"))?
        } else {
            schema.to_string()
        };
        let referenced: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.KEY_COLUMN_USAGE WHERE REFERENCED_TABLE_SCHEMA=? AND REFERENCED_TABLE_NAME=?")
            .bind(&dependency_schema)
            .bind(table)
            .fetch_one(&mut conn)
            .await
            .map_err(|error| format!("检查实际目标外键依赖失败: {error}"))?;
        if referenced > 0 {
            return Err("目标表被外键引用，清空或重建可能影响其他表，已保留原表并中止".into());
        }
    }

    let mut write_target = target.clone();
    let mut publication = None;
    let need_ddl = do_structure && (strategy == "replace" || (strategy == "skip" && !exists));
    if need_ddl {
        let raw = native_ddl.ok_or("源表原始 DDL 不可用，已在修改目标前中止")?;
        let original_ddl = if exists {
            Some(mysql_read_ddl(&mut conn, &target).await?)
        } else {
            None
        };
        let stage_name = format!("__dbterm_stage_{}", uuid::Uuid::new_v4().simple());
        write_target = qualified(schema, &stage_name);
        let expected_ddl = mysql_apply_ddl(raw, source_table, &write_target)?;
        create_mysql_verified(&mut conn, &expected_ddl, &write_target, &stage_name).await?;
        publication = Some(mysql_publication::MySqlPublication {
            final_q: target.clone(),
            final_name: table.to_string(),
            stage_name,
            backup_q: exists.then(|| {
                qualified(
                    schema,
                    &format!("__dbterm_backup_{}", uuid::Uuid::new_v4().simple()),
                )
            }),
            expected_ddl,
            original_ddl,
            content: None,
            expected_rows: None,
            raw_content: None,
            schema: if schema.is_empty() {
                sqlx::query_scalar::<_, String>("SELECT DATABASE()")
                    .fetch_one(&mut conn)
                    .await
                    .map_err(|error| error.to_string())?
            } else {
                schema.to_string()
            },
        });
    }
    if use_transaction {
        sqlx::Executor::execute(&mut conn, sqlx::raw_sql("START TRANSACTION"))
            .await
            .map_err(|error| {
                format!("开启目标事务失败；目标原表未替换，暂存表 {write_target}: {error}")
            })?;
    }
    sqlx::query(&format!("SELECT * FROM {write_target} LIMIT 0"))
        .fetch_all(&mut conn)
        .await
        .map_err(|error| format!("锁定实际目标元数据失败: {error}"))?;
    let dependency_schema = if schema.is_empty() {
        sqlx::query_scalar::<_, String>("SELECT DATABASE()")
            .fetch_one(&mut conn)
            .await
            .map_err(|error| error.to_string())?
    } else {
        schema.to_string()
    };
    if publication.is_none() {
        mysql_validate_live_table(
            &mut conn,
            &dependency_schema,
            table,
            use_transaction,
            clear_before_insert,
        )
        .await?;
        let raw = native_ddl.ok_or("仅数据迁移缺少源端完整定义，已在写入前中止")?;
        let actual = mysql_read_ddl(&mut conn, &target).await?;
        if mysql_apply_ddl(raw, source_table, &target)? != mysql_apply_ddl(&actual, table, &target)?
        {
            return Err("实际写连接上的源目标完整定义不一致，已在修改数据前中止".into());
        }
    }
    if clear_before_insert {
        if !use_transaction {
            return Err("清空目标必须在事务内执行".into());
        }
        sqlx::query(&tag_sql(&format!("DELETE FROM {write_target}")))
            .execute(&mut conn)
            .await
            .map_err(|error| format!("事务内清空目标失败: {error}"))?;
    }

    Ok(Some(DstSetup {
        dst: StreamDst::My(conn, guard),
        dst_q: write_target,
        pg_pk: vec![],
        bak_q: None,
        orig_q: None,
        pg_created_oid: None,
        requires_row_writes: false,
        mysql_numeric_columns: col_names
            .iter()
            .zip(col_types)
            .filter(|(_, typ)| mysql_numeric_label_type(typ))
            .map(|(name, _)| name.clone())
            .collect(),
        verify_all_rows: verify_before_commit(publication.is_some(), clear_before_insert),
        publication,
    }))
}

pub(in crate::commands::db_extra) async fn write_stream_chunk(
    conn: &mut sqlx::mysql::MySqlConnection,
    target: &str,
    col_names: &[String],
    numeric_columns: &[String],
    conflict: &str,
    skip_errors: bool,
    chunk: &[Vec<Option<String>>],
) -> Result<(u64, u64), String> {
    let columns = col_names
        .iter()
        .map(|column| q_mysql(column))
        .collect::<Vec<_>>()
        .join(", ");
    let row_placeholders = col_names
        .iter()
        .map(|name| {
            if numeric_columns.contains(name) {
                "CAST(? AS UNSIGNED)"
            } else {
                "?"
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let verb = if conflict == "ignore" {
        "INSERT IGNORE INTO"
    } else {
        "INSERT INTO"
    };
    let duplicate = if conflict == "upsert" {
        let sets = col_names
            .iter()
            .map(|column| {
                let quoted = q_mysql(column);
                format!("{quoted}=VALUES({quoted})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(" ON DUPLICATE KEY UPDATE {sets}")
    } else {
        String::new()
    };

    if skip_errors {
        let (mut succeeded, mut failed) = (0, 0);
        for row in chunk {
            let sql = tag_sql(&format!(
                "{verb} {target} ({columns}) VALUES ({row_placeholders}){duplicate}"
            ));
            let mut query = sqlx::query(&sql);
            for value in row {
                query = query.bind(value.as_deref());
            }
            match query.execute(&mut *conn).await {
                Ok(_) => succeeded += 1,
                Err(_) => failed += 1,
            }
        }
        Ok((succeeded, failed))
    } else {
        let values = chunk
            .iter()
            .map(|_| format!("({row_placeholders})"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = tag_sql(&format!(
            "{verb} {target} ({columns}) VALUES {values}{duplicate}"
        ));
        let mut query = sqlx::query(&sql);
        for row in chunk {
            for value in row {
                query = query.bind(value.as_deref());
            }
        }
        query
            .execute(&mut *conn)
            .await
            .map_err(|error| format!("批量写入失败: {error}"))?;
        use sqlx::Row;
        let warnings: u64 = sqlx::Executor::fetch_one(&mut *conn, "SHOW COUNT(*) WARNINGS")
            .await
            .map_err(|error| format!("核验迁移写入警告失败: {error}"))?
            .try_get(0)
            .map_err(|error| format!("解析迁移写入警告失败: {error}"))?;
        if warnings > 0 {
            return Err("迁移写入产生数据库警告，拒绝提交以防静默转换".into());
        }
        Ok((chunk.len() as u64, 0))
    }
}

pub(in crate::commands::db_extra) async fn finish_stream_target(
    setup: &mut DstSetup,
    use_transaction: bool,
    disable_fk: bool,
) -> Result<(), String> {
    let staged_table = setup.publication.as_ref().map(|_| setup.dst_q.clone());
    let StreamDst::My(conn, _) = &mut setup.dst else {
        unreachable!("MySQL stream strategy received a different destination")
    };
    if let Some(publication) = &setup.publication {
        let raw = mysql_read_ddl(conn, &setup.dst_q).await.map_err(|error| {
            format!(
                "发布前读取暂存表结构失败: {error}；正式目标未替换，请核查暂存表 {}",
                setup.dst_q
            )
        })?;
        let normalized =
            mysql_apply_ddl(&raw, &publication.stage_name, &setup.dst_q).map_err(|error| {
                format!(
                    "发布前暂存表结构解析失败: {error}；正式目标未替换，请核查暂存表 {}",
                    setup.dst_q
                )
            })?;
        if normalized != publication.expected_ddl {
            return Err(format!(
                "发布前结构校验失败，正式目标未替换，请核查暂存表 {}",
                setup.dst_q
            ));
        }
    }
    if use_transaction {
        sqlx::Executor::execute(&mut *conn, sqlx::raw_sql("COMMIT"))
            .await
            .map_err(|error| mysql_commit_error(staged_table.as_deref(), &error.to_string()))?;
    }
    if let Some(publication) = &setup.publication {
        mysql_publish(conn, &setup.dst_q, publication).await?;
    }
    if disable_fk {
        let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
            .execute(&mut *conn)
            .await;
    }
    Ok(())
}

pub(in crate::commands::db_extra) async fn rollback_stream_target(
    setup: &mut DstSetup,
    use_transaction: bool,
    disable_fk: bool,
) {
    let StreamDst::My(conn, _) = &mut setup.dst else {
        unreachable!("MySQL stream strategy received a different destination")
    };
    if use_transaction {
        let _ = sqlx::Executor::execute(&mut *conn, sqlx::raw_sql("ROLLBACK")).await;
    }
    if disable_fk {
        let _ = sqlx::query("SET FOREIGN_KEY_CHECKS=1")
            .execute(&mut *conn)
            .await;
    }
}

pub(in crate::commands::db_extra) async fn abort_stream_target_before_publish(
    setup: &mut DstSetup,
    use_transaction: bool,
    disable_fk: bool,
    error: String,
) -> String {
    rollback_stream_target(setup, use_transaction, disable_fk).await;
    if setup.publication.is_some() {
        if let StreamDst::My(conn, _) = &mut setup.dst {
            if let Err(cleanup) = sqlx::query(&format!("DROP TABLE {}", setup.dst_q))
                .execute(conn)
                .await
            {
                return format!(
                    "{error}；原目标未替换，暂存表 {} 清理失败: {cleanup}",
                    setup.dst_q
                );
            }
        }
    }
    error
}

#[cfg(test)]
mod migration_source_sql_tests {
    use super::{
        buffered_select_sql, mirror_prune_missing_sql, mysql_commit_error, shadow_batch_limit,
        stream_select_sql, verify_before_commit,
    };

    #[test]
    fn staged_publication_uses_only_the_pre_publish_content_scan() {
        assert!(!verify_before_commit(true, false));
        assert!(verify_before_commit(false, true));
        assert!(!verify_before_commit(false, false));
    }

    #[test]
    fn uncertain_publication_commit_reports_stage_without_changing_nonpublication_errors() {
        assert_eq!(
            mysql_commit_error(Some("`db`.`__dbterm_stage_123`"), "socket reset"),
            "提交未确认，结果未知；正式目标未替换，暂存表 `db`.`__dbterm_stage_123` 保留待核查；禁止自动重试: socket reset"
        );
        assert_eq!(
            mysql_commit_error(None, "socket reset"),
            "提交未得到成功确认，结果未知；请核对目标，禁止自动重试: socket reset"
        );
    }

    #[test]
    fn mysql_shadow_batches_stay_within_prepared_statement_parameter_limit() {
        assert_eq!(shadow_batch_limit(10, 10_000), 6_553);
        assert_eq!(shadow_batch_limit(70_000, 100), 1);
        assert_eq!(shadow_batch_limit(10, 0), 1);
    }

    #[test]
    fn mysql_buffered_source_projection_is_byte_exact() {
        assert_eq!(
            buffered_select_sql(
                "sales`archive",
                "order`items",
                Some(&["id".into(), "display name".into()]),
                " WHERE active = 1",
                " LIMIT 17",
            ),
            "SELECT `id`, `display name` FROM `sales``archive`.`order``items` WHERE active = 1 LIMIT 17"
        );
        assert_eq!(
            buffered_select_sql("", "orders", None, "", ""),
            "SELECT * FROM `orders`"
        );
    }

    #[test]
    fn mysql_mirror_prunes_only_rows_absent_from_staged_primary_keys() {
        assert_eq!(
            mirror_prune_missing_sql("`sales`.`orders`", "_dbterm_mirror_pk", "d.id=t.id", "id"),
            "DELETE d FROM `sales`.`orders` d LEFT JOIN _dbterm_mirror_pk t ON d.id=t.id WHERE t.id IS NULL"
        );
    }

    #[test]
    fn mysql_stream_select_projection_is_byte_exact() {
        let names = vec!["id".to_string(), "display name".to_string()];
        let types = vec!["INT".to_string(), "VARCHAR(20)".to_string()];
        assert_eq!(
            stream_select_sql(
                "`sales`.`orders`",
                &names,
                &types,
                true,
                " WHERE `id` > 2",
                " LIMIT 5",
            )
            .unwrap(),
            "/* DBTerm */ SELECT CAST(`id` AS CHAR CHARACTER SET utf8mb4) AS `id`, CAST(`display name` AS CHAR CHARACTER SET utf8mb4) AS `display name` FROM `sales`.`orders` WHERE `id` > 2 LIMIT 5"
        );
        assert_eq!(
            stream_select_sql("`sales`.`orders`", &names, &types, false, "", "",).unwrap(),
            "/* DBTerm */ SELECT `id`, `display name` FROM `sales`.`orders`"
        );
    }
}
