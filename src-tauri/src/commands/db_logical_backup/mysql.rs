use super::{BackupRequest, BackupStats, BACKUP_PROGRESS_INTERVAL};
use crate::commands::db_export;
use futures::TryStreamExt;
use std::io::Write;

pub(super) async fn backup(
    request: &BackupRequest<'_>,
    writer: &mut impl Write,
) -> Result<BackupStats, String> {
    if request.create_db == Some(true) && !request.schema.is_empty() {
        use sqlx::Row;
        let (mut conn, _guard) =
            super::super::mysql_connect(request.config, request.password).await?;
        let row = sqlx::query(&format!(
            "SHOW CREATE DATABASE {}",
            super::super::q_mysql(request.schema)
        ))
        .fetch_one(&mut conn)
        .await
        .map_err(|e| format!("读取源数据库定义失败: {e}"))?;
        let raw: String = row
            .try_get(1)
            .map_err(|e| format!("解析源数据库定义失败: {e}"))?;
        writeln!(
            writer,
            "{};",
            super::super::mysql_export_database_ddl(&raw, request.schema)?
        )
        .map_err(|e| format!("写入备份文件失败: {e}"))?;
        writeln!(writer, "USE {};", super::super::q_mysql(request.schema))
            .map_err(|e| format!("写入备份文件失败: {e}"))?;
        writeln!(writer).map_err(|e| format!("写入备份文件失败: {e}"))?;
    }

    let mut tables_done = 0u64;
    let mut total_rows_backed = 0u64;
    for tbl in request.tables {
        request.progress.emit(tbl, tables_done, 0);
        if request.cancel.is_cancelled() {
            request.cancel.cleanup();
            return Err("备份已取消".into());
        }

        let (mut conn, _t) = super::super::mysql_connect(request.config, request.password).await?;
        let tgt = table_reference(request.schema, tbl);
        let mysql_header = db_export::mysql_export_session_header(&mut conn).await?;
        writer
            .write_all(mysql_header.as_bytes())
            .map_err(|e| format!("写入失败: {e}"))?;

        use sqlx::Row;
        if request.with_structure {
            let ddl_sql = format!("SHOW CREATE TABLE {tgt}");
            match sqlx::query(&ddl_sql).fetch_one(&mut conn).await {
                Ok(row) => {
                    let ddl = row
                        .try_get::<String, _>(1)
                        .map_err(|e| format!("读取表 {tbl} 建表语句失败: {e}"))?;
                    if ddl.trim().is_empty() {
                        return Err(format!("表 {tbl} 建表语句为空，已终止备份"));
                    }
                    writeln!(writer, "-- Table: {tbl}")
                        .map_err(|e| format!("写入备份文件失败: {e}"))?;
                    writeln!(writer, "DROP TABLE IF EXISTS {tgt};")
                        .map_err(|e| format!("写入备份文件失败: {e}"))?;
                    writeln!(writer, "{ddl};").map_err(|e| format!("写入备份文件失败: {e}"))?;
                    writeln!(writer).map_err(|e| format!("写入备份文件失败: {e}"))?;
                }
                Err(e) => return Err(format!("获取表 {tbl} 建表语句失败: {e}")),
            }
        }

        let mut row_count = 0u64;
        if request.with_data {
            use sqlx::Column;
            let projection = db_export::mysql_export_projection(&mut conn, &tgt).await?;
            sqlx::query("SET time_zone = '+00:00'")
                .execute(&mut conn)
                .await
                .map_err(|e| format!("设置导出时区失败: {e}"))?;
            let data_sql = super::super::tag_sql(&format!("SELECT {projection} FROM {tgt}"));
            let mut stream = sqlx::query(&data_sql).fetch(&mut conn);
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
                        .map(|c| super::super::q_mysql(c.name()))
                        .collect();
                    col_list_opt = Some(names.join(", "));
                }
                let val_str = db_export::mysql_sql_values(&row)?.join(", ");
                if let Some(ref cl) = col_list_opt {
                    writeln!(writer, "INSERT INTO {tgt} ({cl}) VALUES ({val_str});")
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
        writer
            .write_all(db_export::MYSQL_EXPORT_SESSION_FOOTER.as_bytes())
            .map_err(|e| format!("写入失败: {e}"))?;
        total_rows_backed += row_count;
        request.progress.emit(tbl, tables_done, row_count);
        tables_done += 1;
    }

    let views = request.views.unwrap_or(&[]);
    let funcs = request.funcs.unwrap_or(&[]);
    let procs = request.procs.unwrap_or(&[]);
    if request.with_structure && (!views.is_empty() || !funcs.is_empty() || !procs.is_empty()) {
        use sqlx::{Executor, Row};
        let (mut conn, _t) = super::super::mysql_connect(request.config, request.password).await?;
        if !request.schema.is_empty() {
            conn.execute(sqlx::raw_sql(&super::super::tag_sql(&format!(
                "USE {}",
                super::super::q_mysql(request.schema)
            ))))
            .await
            .map_err(|e| format!("切换备份数据库失败: {e}"))?;
        }
        for view in views {
            if request.cancel.is_cancelled() {
                request.cancel.cleanup();
                return Err("备份已取消".into());
            }
            let row = sqlx::query(&super::super::tag_sql(&format!(
                "SHOW CREATE VIEW {}",
                super::super::q_mysql(view)
            )))
            .fetch_one(&mut conn)
            .await
            .map_err(|e| format!("读取视图 {view} 失败: {e}"))?;
            let ddl = row
                .try_get::<String, _>(1)
                .map_err(|e| format!("解析视图 {view} 失败: {e}"))?;
            if ddl.trim().is_empty() {
                return Err(format!("视图 {view} 定义为空，已中止备份"));
            }
            writeln!(writer, "-- View: {view}").map_err(|e| format!("写入备份文件失败: {e}"))?;
            writeln!(
                writer,
                "DROP VIEW IF EXISTS {};",
                super::super::q_mysql(view)
            )
            .map_err(|e| format!("写入备份文件失败: {e}"))?;
            writeln!(writer, "{ddl};\n").map_err(|e| format!("写入备份文件失败: {e}"))?;
        }
        for (names, keyword) in [(funcs, "FUNCTION"), (procs, "PROCEDURE")] {
            for name in names {
                if request.cancel.is_cancelled() {
                    request.cancel.cleanup();
                    return Err("备份已取消".into());
                }
                let row = sqlx::query(&super::super::tag_sql(&format!(
                    "SHOW CREATE {keyword} {}",
                    super::super::q_mysql(name)
                )))
                .fetch_one(&mut conn)
                .await
                .map_err(|e| format!("读取 {keyword} {name} 失败: {e}"))?;
                let ddl = row
                    .try_get::<String, _>(2)
                    .map_err(|e| format!("解析 {keyword} {name} 失败: {e}"))?;
                if ddl.trim().is_empty() {
                    return Err(format!("{keyword} {name} 定义为空或无权限，已中止备份"));
                }
                writeln!(writer, "-- {keyword}: {name}")
                    .map_err(|e| format!("写入备份文件失败: {e}"))?;
                writeln!(
                    writer,
                    "DROP {keyword} IF EXISTS {};",
                    super::super::q_mysql(name)
                )
                .map_err(|e| format!("写入备份文件失败: {e}"))?;
                writeln!(writer, "DELIMITER ;;").map_err(|e| format!("写入备份文件失败: {e}"))?;
                writeln!(writer, "{}\n;;", ddl.trim_end())
                    .map_err(|e| format!("写入备份文件失败: {e}"))?;
                writeln!(writer, "DELIMITER ;\n").map_err(|e| format!("写入备份文件失败: {e}"))?;
            }
        }
    }

    let seqs = request.seqs.unwrap_or(&[]);
    if request.with_structure
        && matches!(request.config.conn_type, crate::models::ConnType::Mariadb)
        && !seqs.is_empty()
    {
        use sqlx::{Executor, Row};
        let (mut conn, _t) = super::super::mysql_connect(request.config, request.password).await?;
        if !request.schema.is_empty() {
            conn.execute(sqlx::raw_sql(&super::super::tag_sql(&format!(
                "USE {}",
                super::super::q_mysql(request.schema)
            ))))
            .await
            .map_err(|e| format!("切换备份数据库失败: {e}"))?;
        }
        for seq in seqs {
            if request.cancel.is_cancelled() {
                request.cancel.cleanup();
                return Err("备份已取消".into());
            }
            let sref = super::super::q_mysql(seq);
            let row = sqlx::query(&super::super::tag_sql(&format!(
                "SHOW CREATE SEQUENCE {sref}"
            )))
            .fetch_one(&mut conn)
            .await
            .map_err(|e| format!("读取序列 {seq} 失败: {e}"))?;
            let ddl: String = row
                .try_get(1)
                .map_err(|e| format!("解析序列 {seq} 失败: {e}"))?;
            if ddl.trim().is_empty() {
                return Err(format!("序列 {seq} 定义为空，已中止备份"));
            }
            if !ddl.trim().is_empty() {
                writeln!(writer, "-- Sequence: {seq}")
                    .map_err(|e| format!("写入备份文件失败: {e}"))?;
                writeln!(writer, "DROP SEQUENCE IF EXISTS {sref};")
                    .map_err(|e| format!("写入备份文件失败: {e}"))?;
                writeln!(writer, "{ddl};\n").map_err(|e| format!("写入备份文件失败: {e}"))?;
            }
        }
    }

    Ok(BackupStats {
        tables_done,
        total_rows: total_rows_backed,
        cleanup_before_file_size: false,
    })
}

fn table_reference(schema: &str, table: &str) -> String {
    if schema.is_empty() {
        super::super::q_mysql(table)
    } else {
        format!(
            "{}.{}",
            super::super::q_mysql(schema),
            super::super::q_mysql(table)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::table_reference;

    #[test]
    fn mysql_backup_table_reference_preserves_schema_and_identifier_quoting() {
        assert_eq!(table_reference("", "item`name"), "`item``name`");
        assert_eq!(table_reference("db`name", "item"), "`db``name`.`item`");
    }
}
