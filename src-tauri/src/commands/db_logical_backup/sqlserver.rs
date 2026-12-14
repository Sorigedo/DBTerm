use super::{BackupRequest, BackupStats, BACKUP_PROGRESS_INTERVAL};
use crate::commands::{db_export, sqlserver as sqlserver_engine};
use std::io::{BufWriter, Write};
use zip::write::SimpleFileOptions;

pub(super) async fn backup(request: &BackupRequest<'_>) -> Result<BackupStats, String> {
    let file = std::fs::File::create(request.path).map_err(|e| format!("创建备份文件失败: {e}"))?;
    let mut zip = zip::ZipWriter::new(BufWriter::with_capacity(1024 * 1024, file));
    // 表数据量不可预知，始终使用 ZIP64 条目；否则单表 SQL 超过 4 GiB 会在导出末尾失败。
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);

    zip.start_file("恢复顺序.txt", options)
        .map_err(|e| format!("创建恢复说明失败: {e}"))?;
    zip.write_all("SQL Server 逻辑备份恢复顺序\n1. 核对脚本中的目标数据库，并先准备相应数据库、schema及自定义类型。\n2. 执行全部 tables/ 下的脚本，确认表结构及数据均执行成功。\n3. 执行 post-data.sql（如果存在），创建全部后置索引、外键及检查约束。不要只执行单个表文件后就认为约束已恢复。\n4. 按对象实际依赖关系执行 functions/、views/、procedures/；本归档尚未自动排列模块依赖。\n表结构脚本保留原有 DROP TABLE 行为；恢复前请核对目标，已有外键依赖的覆盖恢复未实现自动拆除。跨文件恢复不是单一事务，不能将本说明视为完整恢复验收。\n".as_bytes())
        .map_err(|e| format!("写入恢复说明失败: {e}"))?;

    // SQL Server schema参数表示数据库名；对象schema由目录唯一解析。
    let database_name = request.schema;
    let backup_config = sqlserver_engine::table_write_config(request.config, database_name);
    let mut post_data_statements: Vec<String> = Vec::new();
    let mut constraint_statements: Vec<String> = Vec::new();
    let mut trigger_statements: Vec<String> = Vec::new();
    let mut tables_done = 0u64;
    let mut total_rows_backed = 0u64;

    for tbl in request.tables {
        if request.cancel.is_cancelled() {
            request.cancel.cleanup();
            drop(zip);
            let _ = std::fs::remove_file(request.path);
            return Err("备份已取消".into());
        }
        let target = sqlserver_engine::backup_target::resolve_backup_table(
            request.id,
            &backup_config,
            database_name,
            tbl,
            request.ss_schema,
            request.ss_pool,
        )
        .await?;
        let database_name = target.database.as_str();
        let schema_name = &target.schema;
        let restore_context = target.restore_context();
        request.progress.emit(tbl, tables_done, 0);
        let entry_name = format!("tables/{}.sql", tbl.replace(['/', '\\', ':'], "_"));
        zip.start_file(entry_name, options)
            .map_err(|e| format!("创建 ZIP 条目失败: {e}"))?;
        writeln!(zip, "-- DBTerm SQL Server logical backup\n-- Database: {}\n-- Table: {}.{}\nSET NOCOUNT ON;\n", database_name, schema_name, tbl)
            .map_err(|e| format!("写入备份失败: {e}"))?;

        zip.write_all(restore_context.as_bytes())
            .map_err(|e| format!("写入备份数据库上下文失败: {e}"))?;
        let table_ref = target.reference();
        if request.with_structure {
            let script = sqlserver_engine::dispatch_ss_archive_ddl(
                request.id,
                &backup_config,
                database_name,
                tbl,
                Some(schema_name.as_str()),
                request.ss_pool,
            )
            .await?;
            let deferred = sqlserver_engine::ddl_script::TableScript::deferred_batch(
                &restore_context,
                &script.post_data,
            );
            if !deferred.is_empty() {
                post_data_statements.push(deferred);
            }
            let constraints = sqlserver_engine::ddl_script::TableScript::deferred_batch(
                &restore_context,
                &script.constraints,
            );
            if !constraints.is_empty() {
                constraint_statements.push(constraints);
            }
            let triggers = sqlserver_engine::ddl_script::TableScript::deferred_batch(
                &restore_context,
                &script.triggers,
            );
            if !triggers.is_empty() {
                trigger_statements.push(triggers);
            }
            let ddl = script.definition;
            writeln!(
                zip,
                "IF OBJECT_ID(N'{}', N'U') IS NOT NULL DROP TABLE {};\n{}\nGO\n",
                table_ref.replace('\'', "''"),
                table_ref,
                ddl
            )
            .map_err(|e| format!("写入表结构失败: {e}"))?;
        }

        let mut row_count = 0u64;
        if request.with_data {
            use futures::TryStreamExt;
            use tiberius::QueryItem;
            let entry_arc = sqlserver_engine::get_entry(
                request.id,
                request.ss_pool,
                &backup_config,
                request.password,
            )
            .await?;
            let mut entry = entry_arc.lock().await;
            let db_context = if database_name.is_empty() {
                String::new()
            } else {
                format!("USE {}; ", quote_identifier(database_name))
            };
            let identity_sql = format!(
                "{db_context}SELECT CASE WHEN EXISTS (SELECT 1 FROM sys.identity_columns WHERE object_id = OBJECT_ID(N'{}')) THEN 1 ELSE 0 END",
                table_ref.replace('\'', "''")
            );
            let has_identity = entry
                .client
                .simple_query(identity_sql)
                .await
                .map_err(|e| format!("读取表 {tbl} 自增信息失败: {e}"))?
                .into_row()
                .await
                .map_err(|e| format!("读取表 {tbl} 自增信息失败: {e}"))?
                .and_then(|r| r.get::<i32, _>(0))
                .unwrap_or(0)
                == 1;
            if has_identity {
                writeln!(zip, "SET IDENTITY_INSERT {table_ref} ON;")
                    .map_err(|e| format!("写入表 {tbl} 数据失败: {e}"))?;
            }
            let columns_sql = format!("{db_context}SELECT name FROM sys.columns WHERE object_id=OBJECT_ID(N'{}') AND is_computed=0 AND generated_always_type=0 AND system_type_id<>189 ORDER BY column_id", table_ref.replace('\'', "''"));
            let column_rows = entry
                .client
                .simple_query(columns_sql)
                .await
                .map_err(|e| format!("读取表 {tbl} 导出列失败: {e}"))?
                .into_first_result()
                .await
                .map_err(|e| format!("读取表 {tbl} 导出列失败: {e}"))?;
            let projection = column_rows
                .iter()
                .filter_map(|row| row.get::<&str, _>(0))
                .map(quote_identifier)
                .collect::<Vec<_>>()
                .join(", ");
            if projection.is_empty() {
                return Err(format!("表 {tbl} 没有可导出的非生成列"));
            }
            let mut stream = entry
                .client
                .simple_query(format!("{db_context}SELECT {projection} FROM {table_ref}"))
                .await
                .map_err(|e| format!("读取表 {tbl} 失败: {e}"))?;
            let mut columns: Vec<String> = Vec::new();
            while let Some(item) = stream
                .try_next()
                .await
                .map_err(|e| format!("读取表 {tbl} 失败: {e}"))?
            {
                match item {
                    QueryItem::Metadata(meta) => {
                        if columns.is_empty() {
                            columns = meta
                                .columns()
                                .iter()
                                .map(|c| quote_identifier(c.name()))
                                .collect();
                        }
                    }
                    QueryItem::Row(row) => {
                        if columns.is_empty() {
                            columns = row
                                .columns()
                                .iter()
                                .map(|c| quote_identifier(c.name()))
                                .collect();
                        }
                        let values = db_export::sqlserver_sql_values(&row)?.join(", ");
                        writeln!(
                            zip,
                            "INSERT INTO {table_ref} ({}) VALUES ({values});",
                            columns.join(", ")
                        )
                        .map_err(|e| format!("写入表 {tbl} 数据失败: {e}"))?;
                        row_count += 1;
                        if row_count % BACKUP_PROGRESS_INTERVAL == 0 {
                            request.progress.emit(tbl, tables_done, row_count);
                            if request.cancel.is_cancelled() {
                                drop(stream);
                                drop(entry);
                                request.cancel.cleanup();
                                drop(zip);
                                let _ = std::fs::remove_file(request.path);
                                return Err("备份已取消".into());
                            }
                        }
                    }
                }
            }
            if has_identity {
                writeln!(zip, "SET IDENTITY_INSERT {table_ref} OFF;")
                    .map_err(|e| format!("写入表 {tbl} 数据失败: {e}"))?;
            }
        }
        total_rows_backed += row_count;
        tables_done += 1;
        request.progress.emit(tbl, tables_done, row_count);
    }

    if request.with_structure {
        for (dir, names) in [
            ("views", request.views.unwrap_or(&[])),
            ("functions", request.funcs.unwrap_or(&[])),
            ("procedures", request.procs.unwrap_or(&[])),
        ] {
            for name in names {
                if request.cancel.is_cancelled() {
                    request.cancel.cleanup();
                    drop(zip);
                    let _ = std::fs::remove_file(request.path);
                    return Err("备份已取消".into());
                }
                let target = sqlserver_engine::backup_target::resolve_backup_module(
                    request.id,
                    &backup_config,
                    database_name,
                    name,
                    request.ss_schema,
                    request.ss_pool,
                )
                .await?;
                let ddl = sqlserver_engine::dispatch_ss_archive_ddl(
                    request.id,
                    &backup_config,
                    &target.database,
                    name,
                    Some(target.schema.as_str()),
                    request.ss_pool,
                )
                .await?
                .archive_complete();
                let entry_name = format!("{dir}/{}.sql", name.replace(['/', '\\', ':'], "_"));
                zip.start_file(entry_name, options)
                    .map_err(|e| format!("创建 ZIP 条目失败: {e}"))?;
                zip.write_all(target.restore_context().as_bytes())
                    .map_err(|e| format!("写入对象数据库上下文失败: {e}"))?;
                writeln!(
                    zip,
                    "-- DBTerm SQL Server logical backup\n-- Object: {name}\n{ddl}\nGO"
                )
                .map_err(|e| format!("写入对象 {name} 失败: {e}"))?;
            }
        }
    }

    if !post_data_statements.is_empty()
        || !constraint_statements.is_empty()
        || !trigger_statements.is_empty()
    {
        zip.start_file("post-data.sql", options)
            .map_err(|e| format!("创建后置DDL条目失败: {e}"))?;
        zip.write_all("-- 在全部表结构和数据脚本执行成功后，再执行本文件。先创建全部索引，再添加外键和检查约束，最后恢复触发器。\n".as_bytes())
            .map_err(|e| format!("写入后置DDL说明失败: {e}"))?;
        for statement in post_data_statements
            .iter()
            .chain(&constraint_statements)
            .chain(&trigger_statements)
        {
            zip.write_all(statement.as_bytes())
                .map_err(|e| format!("写入后置DDL失败: {e}"))?;
        }
    }

    let mut writer = zip
        .finish()
        .map_err(|e| format!("完成 ZIP 备份失败: {e}"))?;
    writer
        .flush()
        .map_err(|e| format!("写入 ZIP 备份失败: {e}"))?;
    drop(writer);
    if request.cancel.is_cancelled() {
        return Err("备份已取消".into());
    }
    Ok(BackupStats {
        tables_done,
        total_rows: total_rows_backed,
        cleanup_before_file_size: true,
    })
}

fn quote_identifier(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

#[cfg(test)]
mod tests {
    use super::quote_identifier;

    #[test]
    fn sqlserver_backup_identifier_quoting_preserves_bracket_escaping() {
        assert_eq!(quote_identifier("ordinary"), "[ordinary]");
        assert_eq!(quote_identifier("a]b"), "[a]]b]");
    }
}
