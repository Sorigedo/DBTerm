use super::super::super::{ConnConfig, DriverRegistry, DuckPool, ImportResult};

#[cfg(test)]
mod tests {
    use super::build_copy_sql;

    #[test]
    fn copy_sql_preserves_file_options_and_escapes_values() {
        let sql = build_copy_sql(
            "sales",
            "records",
            "/tmp/o'hare.tsv",
            &["value".into(), "id".into()],
            "tsv",
            true,
            "N'ULL",
        );
        assert_eq!(
            sql,
            "COPY \"sales\".\"records\" (\"value\", \"id\") FROM '/tmp/o''hare.tsv' (HEADER TRUE, DELIMITER '\t', NULLSTR 'N''ULL')"
        );
    }
}

fn build_copy_sql(
    schema: &str,
    table: &str,
    path: &str,
    columns: &[String],
    format: &str,
    has_header: bool,
    null_value: &str,
) -> String {
    let target = if schema.is_empty() {
        super::super::super::q_dq(table)
    } else {
        format!(
            "{}.{}",
            super::super::super::q_dq(schema),
            super::super::super::q_dq(table)
        )
    };
    let delimiter = if format == "tsv" || format == "txt" {
        "\t"
    } else {
        ","
    };
    let header = if has_header { "TRUE" } else { "FALSE" };
    let null_option = if null_value.is_empty() {
        "NULL".to_string()
    } else {
        format!("'{}'", null_value.replace('\'', "''"))
    };
    let column_list = if !columns.is_empty() {
        format!(
            " ({})",
            columns
                .iter()
                .map(|column| super::super::super::q_dq(column))
                .collect::<Vec<_>>()
                .join(", ")
        )
    } else {
        String::new()
    };
    let safe_path = path.replace('\'', "''");
    format!(
        "COPY {target}{column_list} FROM '{safe_path}' (HEADER {header}, DELIMITER '{delimiter}', NULLSTR {null_option})"
    )
}

pub async fn duck_import_file(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    table: &str,
    path: &str,
    columns: &[String],
    format: &str,
    has_header: bool,
    null_value: &str,
    on_error: &str,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<ImportResult, String> {
    let copy_sql = build_copy_sql(schema, table, path, columns, format, has_header, null_value);
    match crate::commands::duckdb::dispatch_duck_query(id, config, &copy_sql, duck_pool, registry)
        .await
    {
        Ok(result) => Ok(ImportResult {
            inserted: result.rows_affected,
            skipped: 0,
            errors: Vec::new(),
        }),
        Err(error) if on_error == "stop" => Err(format!("DuckDB 导入失败: {error}")),
        Err(error) => Ok(ImportResult {
            inserted: 0,
            skipped: 0,
            errors: vec![format!("导入失败: {error}")],
        }),
    }
}

pub async fn duck_import_rows(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
    header_rows: usize,
    on_error: &str,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<ImportResult, String> {
    if !matches!(on_error, "stop" | "skip") {
        return Err("无效的导入错误处理策略，未执行写入".into());
    }
    super::super::super::validate_native_insert_rows(columns, rows)?;
    if rows.is_empty() {
        return Ok(ImportResult {
            inserted: 0,
            skipped: 0,
            errors: Vec::new(),
        });
    }
    use super::super::super::super::duckdb::{
        get_duck_lib_path_pub, get_or_open_pub, run_query_sync_pub,
    };
    let library = get_duck_lib_path_pub(registry).await?;
    let handle = get_or_open_pub(id, config, duck_pool, &library).await?;
    let table = table.to_string();
    let schema = schema.to_string();
    let columns = columns.to_vec();
    let rows = rows.to_vec();
    let on_error = on_error.to_string();
    tokio::task::spawn_blocking(move || {
        let guard = handle.blocking_lock();
        let col_list = columns
            .iter()
            .map(|c| super::super::super::q_dq(c))
            .collect::<Vec<_>>()
            .join(", ");
        let target = if schema.is_empty() {
            super::super::super::q_dq(&table)
        } else {
            format!(
                "{}.{}",
                super::super::super::q_dq(&schema),
                super::super::super::q_dq(&table)
            )
        };
        let preflight = format!("SELECT {col_list} FROM {target} LIMIT 0");
        run_query_sync_pub(&guard, &preflight, 0)
            .map_err(|e| format!("DuckDB 导入目标校验失败，未写入: {e}"))?;
        let statement = |row: &[Option<String>]| {
            let values = row
                .iter()
                .map(|v| match v {
                    None => "NULL".to_string(),
                    Some(s) => format!("'{}'", s.replace('\'', "''")),
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("INSERT INTO {target} ({col_list}) VALUES ({values})")
        };
        if on_error == "stop" {
            let total = super::super::super::run_atomic_native_batch(
                "BEGIN",
                rows.iter().map(|r| statement(r)),
                |sql| run_query_sync_pub(&guard, sql, 0).map(|r| r.rows_affected),
            )?;
            return Ok(ImportResult {
                inserted: total,
                skipped: 0,
                errors: Vec::new(),
            });
        }
        let mut result = ImportResult {
            inserted: 0,
            skipped: 0,
            errors: Vec::new(),
        };
        for (index, row) in rows.iter().enumerate() {
            let line = index + 1 + header_rows;
            run_query_sync_pub(&guard, "BEGIN", 0)
                .map_err(|e| format!("第 {line} 行前开启事务失败: {e}"))?;
            match run_query_sync_pub(&guard, &statement(row), 0) {
                Ok(done) => {
                    run_query_sync_pub(&guard, "COMMIT", 0).map_err(|e| {
                        format!("第 {line} 行提交未获确认，结果未知，请核对目标，禁止自动重试: {e}")
                    })?;
                    result.inserted += done.rows_affected;
                }
                Err(error) => {
                    if let Err(rollback) = run_query_sync_pub(&guard, "ROLLBACK", 0) {
                        return Err(format!(
                            "第 {line} 行导入失败: {error}；回滚未确认，结果未知: {rollback}"
                        ));
                    }
                    result.skipped += 1;
                    result.errors.push(format!("第 {line} 行插入失败: {error}"));
                }
            }
        }
        Ok(result)
    })
    .await
    .map_err(|e| format!("DuckDB 文件导入线程失败: {e}"))?
}
