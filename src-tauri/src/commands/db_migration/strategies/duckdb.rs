use super::super::super::*;

pub(in crate::commands::db_extra) async fn run_query(
    id: &str,
    config: &ConnConfig,
    sql: &str,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<crate::models::QueryResult, String> {
    crate::commands::duckdb::dispatch_duck_query(id, config, sql, duck_pool, registry).await
}

pub(in crate::commands::db_extra) async fn run_ddl(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    table: &str,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<String, String> {
    crate::commands::duckdb::dispatch_duck_ddl(id, config, schema, table, duck_pool, registry).await
}

pub(in crate::commands::db_extra) async fn target_table_exists(
    id: &str,
    config: &ConnConfig,
    table: &str,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> bool {
    let target = format!("\"{}\"", table.replace('"', "\"\""));
    run_query(
        id,
        config,
        &format!("SELECT 1 FROM {target} LIMIT 1"),
        duck_pool,
        registry,
    )
    .await
    .is_ok()
}

fn buffered_select_sql(
    schema: &str,
    table: &str,
    selected_columns: Option<&[String]>,
    where_sql: &str,
    row_limit: u64,
) -> String {
    let source = if schema.is_empty() {
        format!("\"{}\"", table.replace('"', "\"\""))
    } else {
        format!(
            "\"{}\".\"{}\"",
            schema.replace('"', "\"\""),
            table.replace('"', "\"\"")
        )
    };
    let projection = selected_columns
        .map(|columns| {
            columns
                .iter()
                .map(|column| format!("\"{}\"", column.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_else(|| "*".to_string());
    let limit = if row_limit > 0 {
        format!(" LIMIT {row_limit}")
    } else {
        String::new()
    };
    format!("SELECT {projection} FROM {source}{where_sql}{limit}")
}

#[allow(clippy::too_many_arguments)]
pub(in crate::commands::db_extra) async fn read_buffered_source(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    table: &str,
    selected_columns: Option<&[String]>,
    where_sql: &str,
    row_limit: u64,
    read_source_ddl: bool,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<(crate::models::QueryResult, Option<String>), String> {
    let source_ddl = if read_source_ddl {
        let source_schema = if schema.is_empty() { "main" } else { schema };
        Some(
            run_ddl(id, config, source_schema, table, duck_pool, registry)
                .await
                .map_err(|error| format!("读取 DuckDB 源表原始 DDL 失败，已中止迁移: {error}"))?,
        )
    } else {
        None
    };
    let sql = buffered_select_sql(schema, table, selected_columns, where_sql, row_limit);
    let rows = run_query(id, config, &sql, duck_pool, registry)
        .await
        .map_err(|error| format!("读取 DuckDB 源数据失败: {error}"))?;
    Ok((rows, source_ddl))
}

pub fn rewrite_table_ddl(
    raw: &str,
    src_schema: &str,
    src_table: &str,
    dst_schema: &str,
    dst_table: &str,
) -> Result<String, String> {
    let source_candidates = if src_schema.is_empty() {
        vec![q_dq(src_table)]
    } else {
        vec![
            format!("{}.{}", q_dq(src_schema), q_dq(src_table)),
            q_dq(src_table),
        ]
    };
    let target = if dst_schema.is_empty() {
        q_dq(dst_table)
    } else {
        format!("{}.{}", q_dq(dst_schema), q_dq(dst_table))
    };
    let leading = raw.len() - raw.trim_start().len();
    let lower = raw.to_ascii_lowercase();
    let keyword = "create table";
    if !lower[leading..].starts_with(keyword) {
        return Err("DuckDB 源表 DDL 缺少 CREATE TABLE，已拒绝改写".into());
    }
    let mut start = leading + keyword.len();
    while raw[start..]
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_whitespace())
    {
        start += 1;
    }
    if lower[start..].starts_with("if") {
        let after_if = start + 2;
        if !raw[after_if..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_whitespace())
        {
            return Err("DuckDB 源表 DDL 格式或表名与元数据不一致，已拒绝改写".into());
        }
        start = after_if;
        while raw[start..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_whitespace())
        {
            start += 1;
        }
        for token in ["not", "exists"] {
            if !lower[start..].starts_with(token) {
                return Err("DuckDB 源表 DDL 格式或表名与元数据不一致，已拒绝改写".into());
            }
            start += token.len();
            while raw[start..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_whitespace())
            {
                start += 1;
            }
        }
    }
    let source = source_candidates
        .iter()
        .find(|candidate| raw[start..].starts_with(candidate.as_str()))
        .ok_or("DuckDB 源表 DDL 中的表名与所选表不一致，已拒绝改写")?;
    let mut out = raw.to_string();
    out.replace_range(start..start + source.len(), &target);
    Ok(out)
}

fn mapped_create_sql(dst_ref: &str, col_names: &[String], col_types: &[String]) -> String {
    let columns = col_names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let quoted = format!("\"{}\"", name.replace('"', "\"\""));
            let raw_type = col_types
                .get(index)
                .map(|value| value.to_uppercase())
                .unwrap_or_default();
            let target_type = if raw_type.contains("INT") {
                "BIGINT"
            } else if raw_type.contains("FLOAT")
                || raw_type.contains("DOUBLE")
                || raw_type.contains("REAL")
            {
                "DOUBLE"
            } else if raw_type.contains("DECIMAL") || raw_type.contains("NUMERIC") {
                "DECIMAL"
            } else if raw_type.contains("BOOL") {
                "BOOLEAN"
            } else if raw_type.contains("DATE") && !raw_type.contains("TIME") {
                "DATE"
            } else if raw_type.contains("TIMESTAMP") || raw_type.contains("DATETIME") {
                "TIMESTAMP"
            } else if raw_type.contains("BLOB") || raw_type.contains("BINARY") {
                "BLOB"
            } else {
                "VARCHAR"
            };
            format!("{quoted} {target_type}")
        })
        .collect::<Vec<_>>();
    format!("CREATE TABLE {dst_ref} ({})", columns.join(", "))
}

fn buffered_insert_sql(
    dst_ref: &str,
    col_names: &[String],
    rows: &[Vec<Option<String>>],
) -> String {
    let columns = col_names
        .iter()
        .map(|name| format!("\"{}\"", name.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(", ");
    let values = rows
        .iter()
        .map(|row| {
            let values = row
                .iter()
                .map(|value| match value {
                    None => "NULL".to_string(),
                    Some(value) => format!("'{}'", value.replace('\'', "''")),
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("({values})")
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("INSERT INTO {dst_ref} ({columns}) VALUES {values}")
}

#[allow(clippy::too_many_arguments)]
pub(in crate::commands::db_extra) async fn write_buffered_target(
    id: &str,
    config: &ConnConfig,
    table: &str,
    col_names: &[String],
    rows: &[Vec<Option<String>>],
    batch_size: usize,
    _conflict: &str,
    use_transaction: bool,
    clear_before_insert: bool,
    skip_errors: bool,
    total_rows: u64,
    emit: &(dyn Fn(&str, u64, u64) + Send + Sync),
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<(u64, u64, Vec<String>), String> {
    let target_ref = format!("\"{}\"", table.replace('"', "\"\""));
    if use_transaction {
        run_query(id, config, "BEGIN", duck_pool, registry)
            .await
            .map_err(|error| format!("DuckDB 开启事务失败: {error}"))?;
    }
    if clear_before_insert {
        run_query(
            id,
            config,
            &format!("DELETE FROM {target_ref}"),
            duck_pool,
            registry,
        )
        .await
        .map_err(|error| format!("清空 DuckDB 目标表失败: {error}"))?;
    }

    let mut migrated = 0;
    let mut failed = 0;
    let mut errors = Vec::new();
    for chunk in rows.chunks(batch_size.max(1)) {
        let insert_sql = buffered_insert_sql(&target_ref, col_names, chunk);
        match run_query(id, config, &insert_sql, duck_pool, registry).await {
            Ok(result) => migrated += result.rows_affected,
            Err(error) if skip_errors => {
                failed += chunk.len() as u64;
                if errors.len() < 50 {
                    errors.push(format!("批量写入失败: {error}"));
                }
            }
            Err(error) => {
                if use_transaction {
                    let _ = run_query(id, config, "ROLLBACK", duck_pool, registry).await;
                }
                return Err(format!("DuckDB 写入失败: {error}"));
            }
        }
        emit("migrating", total_rows, migrated);
    }

    if use_transaction {
        run_query(id, config, "COMMIT", duck_pool, registry)
            .await
            .map_err(|error| format!("DuckDB 提交事务失败: {error}"))?;
    }
    Ok((migrated, failed, errors))
}

#[allow(clippy::too_many_arguments)]
pub(in crate::commands::db_extra) async fn create_target_structure(
    id: &str,
    config: &ConnConfig,
    table: &str,
    schema: &str,
    backup_first: bool,
    timestamp: u128,
    source_ddl: Option<&str>,
    source_schema: &str,
    source_table: &str,
    col_names: &[String],
    col_types: &[String],
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<(), String> {
    let target_ref = format!("\"{}\"", table.replace('"', "\"\""));
    let backup_ref = if backup_first {
        let backup_table = format!("__mig_bak_{table}_{timestamp}");
        let quoted_backup = format!("\"{}\"", backup_table.replace('"', "\"\""));
        let _ = run_query(
            id,
            config,
            &format!("DROP TABLE IF EXISTS {quoted_backup}"),
            duck_pool,
            registry,
        )
        .await;
        run_query(
            id,
            config,
            &format!("ALTER TABLE {target_ref} RENAME TO {quoted_backup}"),
            duck_pool,
            registry,
        )
        .await
        .map_err(|error| format!("备份旧表失败: {error}"))?;
        Some(quoted_backup)
    } else {
        None
    };

    let create_sql = if let Some(raw) = source_ddl {
        let source_schema = if source_schema.is_empty() {
            "main"
        } else {
            source_schema
        };
        let target_schema = if schema.is_empty() { "main" } else { schema };
        rewrite_table_ddl(raw, source_schema, source_table, target_schema, table)?
    } else {
        mapped_create_sql(&target_ref, col_names, col_types)
    };

    if let Err(error) = run_query(id, config, &create_sql, duck_pool, registry).await {
        if let Some(backup_ref) = &backup_ref {
            let _ = run_query(
                id,
                config,
                &format!("ALTER TABLE {backup_ref} RENAME TO {target_ref}"),
                duck_pool,
                registry,
            )
            .await;
        }
        return Err(format!("创建 DuckDB 目标表失败: {error}"));
    }

    if let Some(backup_ref) = backup_ref {
        let _ = run_query(
            id,
            config,
            &format!("DROP TABLE IF EXISTS {backup_ref}"),
            duck_pool,
            registry,
        )
        .await;
    }
    Ok(())
}

#[cfg(test)]
mod migration_ddl_parity_tests {
    use super::{buffered_insert_sql, buffered_select_sql, mapped_create_sql};

    #[test]
    fn duckdb_mapped_create_sql_is_byte_exact() {
        assert_eq!(
            mapped_create_sql(
                "\"orders_copy\"",
                &["id".into(), "ratio".into(), "active".into(), "payload".into()],
                &["BIGINT".into(), "DOUBLE PRECISION".into(), "BOOLEAN".into(), "BLOB".into()],
            ),
            "CREATE TABLE \"orders_copy\" (\"id\" BIGINT, \"ratio\" DOUBLE, \"active\" BOOLEAN, \"payload\" BLOB)"
        );
    }

    #[test]
    fn duckdb_buffered_source_projection_is_byte_exact() {
        assert_eq!(
            buffered_select_sql(
                "sales\"archive",
                "order\"items",
                Some(&["id".into(), "display name".into()]),
                " WHERE active = true",
                17,
            ),
            "SELECT \"id\", \"display name\" FROM \"sales\"\"archive\".\"order\"\"items\" WHERE active = true LIMIT 17"
        );
        assert_eq!(
            buffered_select_sql("", "orders", None, "", 0),
            "SELECT * FROM \"orders\""
        );
    }

    #[test]
    fn duckdb_buffered_insert_values_are_byte_exact() {
        assert_eq!(
            buffered_insert_sql(
                "\"orders\"",
                &["id".into(), "display name".into()],
                &[vec![Some("7".into()), Some("O'Reilly".into())], vec![None, Some("x".into())]],
            ),
            "INSERT INTO \"orders\" (\"id\", \"display name\") VALUES ('7', 'O''Reilly'), (NULL, 'x')"
        );
    }
}
