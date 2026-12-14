use super::{BackupRequest, BackupStats, BACKUP_PROGRESS_INTERVAL};
use crate::commands::db_export;
use futures::TryStreamExt;
use std::io::Write;

pub(super) async fn backup(
    request: &BackupRequest<'_>,
    writer: &mut impl Write,
) -> Result<BackupStats, String> {
    let mut tables_done = 0u64;
    let mut total_rows_backed = 0u64;
    for tbl in request.tables {
        request.progress.emit(tbl, tables_done, 0);
        if request.cancel.is_cancelled() {
            request.cancel.cleanup();
            return Err("备份已取消".into());
        }

        if request.with_structure {
            return Err("PostgreSQL 结构备份请使用 ZIP 导出；旧版逻辑备份无法完整保留结构".into());
        }
        let schema = if request.schema.is_empty() {
            "public"
        } else {
            request.schema
        };
        let target = table_reference(schema, tbl);
        let (mut conn, _t) = super::super::pg_connect(request.config, request.password).await?;

        use sqlx::{Column, Row};
        let col_rows = sqlx::query(
            "SELECT column_name, data_type, is_nullable, column_default \
             FROM information_schema.columns \
             WHERE table_schema = $1 AND table_name = $2 AND is_generated='NEVER' \
             ORDER BY ordinal_position",
        )
        .bind(schema)
        .bind(tbl.as_str())
        .fetch_all(&mut conn)
        .await
        .map_err(|e| format!("获取列信息失败: {e}"))?;

        if request.with_structure {
            let col_defs: Vec<String> = col_rows
                .iter()
                .filter_map(|r| {
                    let name = r.try_get::<String, _>(0).ok()?;
                    let ty = r.try_get::<String, _>(1).unwrap_or_default();
                    let notnull = r
                        .try_get::<String, _>(2)
                        .map(|v| v == "NO")
                        .unwrap_or(false);
                    let def = r.try_get::<Option<String>, _>(3).ok().flatten();
                    let mut definition = format!("  {} {}", super::super::q_dq(&name), ty);
                    if notnull {
                        definition.push_str(" NOT NULL");
                    }
                    if let Some(default) = def {
                        definition.push_str(&format!(" DEFAULT {default}"));
                    }
                    Some(definition)
                })
                .collect();

            writeln!(writer, "-- Table: {tbl}").map_err(|e| format!("写入备份文件失败: {e}"))?;
            writeln!(writer, "DROP TABLE IF EXISTS {target};")
                .map_err(|e| format!("写入备份文件失败: {e}"))?;
            writeln!(
                writer,
                "CREATE TABLE {target} (\n{}\n);",
                col_defs.join(",\n")
            )
            .map_err(|e| format!("写入备份文件失败: {e}"))?;
            writeln!(writer).map_err(|e| format!("写入备份文件失败: {e}"))?;
        }

        let mut row_count = 0u64;
        if request.with_data {
            let projection = col_rows
                .iter()
                .map(|r| {
                    r.try_get::<String, _>(0)
                        .map(|name| super::super::q_dq(&name))
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("读取导出列失败: {e}"))?
                .join(", ");
            if projection.is_empty() {
                return Err("未找到可导出的非生成列".into());
            }
            let data_sql = super::super::tag_sql(&format!("SELECT {projection} FROM {target}"));
            db_export::pg_prepare_sql_export(&mut conn).await?;
            let mut stream = sqlx::Executor::fetch(&mut conn, data_sql.as_str());
            let mut col_list_opt: Option<String> = None;
            while let Some(row) = stream
                .try_next()
                .await
                .map_err(|e| format!("读取表 {tbl} 数据失败: {e}"))?
            {
                if col_list_opt.is_none() {
                    let names: Vec<String> = row
                        .columns()
                        .iter()
                        .map(|c| super::super::q_dq(c.name()))
                        .collect();
                    col_list_opt = Some(names.join(", "));
                }
                let values = db_export::pg_sql_values(&row)?.join(", ");
                if let Some(ref columns) = col_list_opt {
                    writeln!(writer, "INSERT INTO {target} ({columns}) OVERRIDING SYSTEM VALUE VALUES ({values});")
                        .map_err(|e| format!("写入备份文件失败: {e}"))?;
                }
                row_count += 1;
                if row_count % BACKUP_PROGRESS_INTERVAL == 0 {
                    request.progress.emit(tbl, tables_done, row_count);
                    if request.cancel.is_cancelled() {
                        request.cancel.cleanup();
                        return Err("备份已取消".into());
                    }
                }
            }
            writeln!(writer).map_err(|e| format!("写入备份文件失败: {e}"))?;
        }
        total_rows_backed += row_count;
        request.progress.emit(tbl, tables_done, row_count);
        tables_done += 1;
    }

    Ok(BackupStats {
        tables_done,
        total_rows: total_rows_backed,
        cleanup_before_file_size: false,
    })
}

fn table_reference(schema: &str, table: &str) -> String {
    format!(
        "{}.{}",
        super::super::q_dq(schema),
        super::super::q_dq(table)
    )
}

#[cfg(test)]
mod tests {
    use super::table_reference;

    #[test]
    fn postgres_backup_table_reference_preserves_double_quote_escaping() {
        assert_eq!(
            table_reference("public", "ordinary"),
            "\"public\".\"ordinary\""
        );
        assert_eq!(
            table_reference("odd\"schema", "odd\"table"),
            "\"odd\"\"schema\".\"odd\"\"table\""
        );
    }
}
