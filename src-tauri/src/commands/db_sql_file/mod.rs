use std::io::BufReader;

use crate::{commands::db_extra::sql_file_reader::SqlFileReader, models::ConnConfig};
use tauri::{AppHandle, Emitter};

mod duckdb;
mod mysql;
mod postgres;
mod sqlite;
mod strategy;

type Reader = SqlFileReader<BufReader<std::fs::File>>;

pub(super) async fn execute_file(
    id: &str,
    config: &ConnConfig,
    password: Option<&str>,
    schema: Option<&str>,
    path: &str,
    task_id: Option<String>,
    app_handle: &AppHandle,
    registry: &crate::commands::driver::DriverRegistry,
) -> Result<crate::commands::db_extra::SqlExecResult, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("打开 SQL 文件失败: {e}"))?;
    let kind = strategy::strategy_kind_for(&config.conn_type)
        .ok_or_else(|| "此连接类型不支持执行 SQL 文件".to_string())?;
    let (mut executor, mut statements) = match kind {
        strategy::StrategyKind::Mysql => mysql::open(config, password, schema, file).await?,
        strategy::StrategyKind::Postgres => postgres::open(config, password, file).await?,
        strategy::StrategyKind::Sqlite => sqlite::open(config, file).await?,
        strategy::StrategyKind::Duckdb => duckdb::open(id, config, registry, file)?,
    };

    let mut executed = 0u64;
    let mut failed = 0u64;
    let mut errors = Vec::new();
    let mut statement_index = 0u64;
    loop {
        executor.before_parse(&mut statements, executed).await?;
        let statement = match statements.next_statement() {
            Ok(Some(sql)) => sql,
            Ok(None) => break,
            Err(error) => {
                failed += 1;
                errors.push(format!(
                    "语句 {} 解析失败，已停止；此前成功执行 {executed} 条，可能已提交: {error}",
                    statement_index + 1
                ));
                break;
            }
        };

        match executor.execute(id, config, registry, &statement).await {
            Ok(()) => {
                executed += 1;
                statement_index += 1;
                emit_progress(
                    app_handle,
                    task_id.as_deref(),
                    statement_index,
                    &statement,
                    None,
                );
            }
            Err(error) => {
                failed += 1;
                let message = format!("语句 {} 失败: {error}", statement_index + 1);
                errors.push(format!(
                    "{message}；已停止后续语句，此前成功执行 {executed} 条，可能已提交，请勿盲目重试"
                ));
                emit_progress(
                    app_handle,
                    task_id.as_deref(),
                    statement_index + 1,
                    &statement,
                    Some(&message),
                );
                break;
            }
        }
    }

    Ok(crate::commands::db_extra::SqlExecResult {
        executed,
        failed,
        errors,
    })
}

fn emit_progress(
    app_handle: &AppHandle,
    task_id: Option<&str>,
    current: u64,
    sql: &str,
    error: Option<&str>,
) {
    let total = 0;
    if current % 100 != 0 && current != total && error.is_none() {
        return;
    }
    #[derive(serde::Serialize, Clone)]
    #[serde(rename_all = "camelCase")]
    struct Progress<'a> {
        task_id: Option<&'a str>,
        current: u64,
        total: u64,
        sql: String,
        error: Option<String>,
    }
    let payload = Progress {
        task_id,
        current,
        total,
        sql: sql.chars().take(200).collect(),
        error: error.map(str::to_string),
    };
    let _ = app_handle.emit("sql_file_progress", payload);
}
