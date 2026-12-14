use crate::{
    commands::{db_export::ExportCancelMap, sqlserver::SsPool},
    models::{ConnConfig, ConnType},
};
use std::{
    io::{BufWriter, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tauri::Emitter;

mod mysql;
mod postgres;
mod sqlserver;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LogicalBackupStrategy {
    MysqlFamily,
    PostgresFamily,
    SqlServer,
    Unsupported,
}

impl LogicalBackupStrategy {
    fn for_conn_type(conn_type: &ConnType) -> Self {
        match conn_type {
            ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
                Self::MysqlFamily
            }
            ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => Self::PostgresFamily,
            ConnType::SqlServer => Self::SqlServer,
            ConnType::Sqlite
            | ConnType::ClickHouse
            | ConnType::Duckdb
            | ConnType::Oracle
            | ConnType::Redis
            | ConnType::Mongodb
            | ConnType::Local
            | ConnType::Ssh => Self::Unsupported,
        }
    }
}

pub(super) struct BackupRequest<'a> {
    pub id: &'a str,
    pub schema: &'a str,
    pub ss_schema: Option<&'a str>,
    pub tables: &'a [String],
    pub views: Option<&'a [String]>,
    pub funcs: Option<&'a [String]>,
    pub procs: Option<&'a [String]>,
    pub seqs: Option<&'a [String]>,
    pub path: &'a str,
    pub with_structure: bool,
    pub with_data: bool,
    pub create_db: Option<bool>,
    pub config: &'a ConnConfig,
    pub password: Option<&'a str>,
    pub ss_pool: &'a SsPool,
    pub cancel: &'a BackupCancel,
    pub progress: &'a BackupProgress<'a>,
}

pub(super) struct BackupStats {
    pub tables_done: u64,
    pub total_rows: u64,
    pub cleanup_before_file_size: bool,
}

pub(super) struct BackupCancel {
    map: ExportCancelMap,
    task_id: Option<String>,
    flag: Arc<AtomicBool>,
}

impl BackupCancel {
    pub(super) fn new(map: ExportCancelMap, task_id: Option<String>) -> Result<Self, String> {
        let flag = Arc::new(AtomicBool::new(false));
        if let Some(ref id) = task_id {
            let mut tasks = map.lock().map_err(|_| "备份取消状态不可用")?;
            if tasks.contains_key(id) {
                return Err("备份任务 ID 已在使用中".into());
            }
            tasks.insert(id.clone(), Arc::clone(&flag));
        }
        Ok(Self { map, task_id, flag })
    }

    pub(super) fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Relaxed)
    }

    pub(super) fn cleanup(&self) {
        if let Some(id) = &self.task_id {
            let mut tasks = self
                .map
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if tasks
                .get(id)
                .is_some_and(|flag| Arc::ptr_eq(flag, &self.flag))
            {
                tasks.remove(id);
            }
        }
    }
}

impl Drop for BackupCancel {
    fn drop(&mut self) {
        self.cleanup();
    }
}

pub(super) struct BackupProgress<'a> {
    pub(super) app_handle: &'a tauri::AppHandle,
    pub(super) task_id: Option<&'a str>,
    pub(super) total_tables: u64,
}

impl BackupProgress<'_> {
    pub(super) fn emit(&self, current_table: &str, done: u64, current_rows: u64) {
        #[derive(serde::Serialize, Clone)]
        #[serde(rename_all = "camelCase")]
        struct Payload {
            current_table: String,
            total_tables: u64,
            done_tables: u64,
            current_rows: u64,
        }
        let payload = Payload {
            current_table: current_table.to_string(),
            total_tables: self.total_tables,
            done_tables: done,
            current_rows,
        };
        let _ = self.app_handle.emit("backup_progress", payload.clone());
        if let Some(task_id) = self.task_id {
            let _ = self
                .app_handle
                .emit(&format!("backup_progress_{task_id}"), payload);
        }
    }
}

const BACKUP_PROGRESS_INTERVAL: u64 = 1_000;

pub(super) async fn run(request: BackupRequest<'_>) -> Result<BackupStats, String> {
    if LogicalBackupStrategy::for_conn_type(&request.config.conn_type)
        == LogicalBackupStrategy::SqlServer
    {
        return sqlserver::backup(&request).await;
    }

    let file = std::fs::File::create(request.path).map_err(|e| format!("创建备份文件失败: {e}"))?;
    let mut writer = BufWriter::new(file);
    write_header(&mut writer, &request)?;

    let stats = match LogicalBackupStrategy::for_conn_type(&request.config.conn_type) {
        LogicalBackupStrategy::MysqlFamily => mysql::backup(&request, &mut writer).await?,
        LogicalBackupStrategy::PostgresFamily => postgres::backup(&request, &mut writer).await?,
        LogicalBackupStrategy::Unsupported => unsupported::backup(&request, &mut writer)?,
        LogicalBackupStrategy::SqlServer => unreachable!(),
    };

    writer
        .flush()
        .map_err(|e| format!("写入备份文件失败: {e}"))?;
    drop(writer);
    if request.cancel.is_cancelled() {
        return Err("备份已取消".into());
    }
    Ok(stats)
}

fn write_header(writer: &mut impl Write, request: &BackupRequest<'_>) -> Result<(), String> {
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    writeln!(writer, "-- DBTerm logical backup").map_err(|e| format!("写入备份文件失败: {e}"))?;
    writeln!(
        writer,
        "-- Schema: {}",
        if request.schema.is_empty() {
            "(current)"
        } else {
            request.schema
        }
    )
    .map_err(|e| format!("写入备份文件失败: {e}"))?;
    writeln!(writer, "-- Date: {now}").map_err(|e| format!("写入备份文件失败: {e}"))?;
    writeln!(writer, "-- Tables: {}", request.tables.len())
        .map_err(|e| format!("写入备份文件失败: {e}"))?;
    writeln!(writer).map_err(|e| format!("写入备份文件失败: {e}"))
}

mod unsupported {
    use super::{BackupRequest, BackupStats};
    use std::io::Write;

    pub(super) fn backup(
        request: &BackupRequest<'_>,
        _writer: &mut impl Write,
    ) -> Result<BackupStats, String> {
        for table in request.tables {
            request.progress.emit(table, 0, 0);
            if request.cancel.is_cancelled() {
                request.cancel.cleanup();
                return Err("备份已取消".into());
            }
            return Err("此连接类型不支持逻辑备份".into());
        }
        Ok(BackupStats {
            tables_done: 0,
            total_rows: 0,
            cleanup_before_file_size: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::LogicalBackupStrategy as Strategy;
    use crate::models::ConnType;

    #[test]
    fn production_selector_preserves_logical_backup_conn_type_matrix() {
        let cases = [
            (ConnType::Mysql, Strategy::MysqlFamily),
            (ConnType::Mariadb, Strategy::MysqlFamily),
            (ConnType::Tidb, Strategy::MysqlFamily),
            (ConnType::OceanBase, Strategy::MysqlFamily),
            (ConnType::Postgres, Strategy::PostgresFamily),
            (ConnType::KingBase, Strategy::PostgresFamily),
            (ConnType::OpenGauss, Strategy::PostgresFamily),
            (ConnType::SqlServer, Strategy::SqlServer),
            (ConnType::Sqlite, Strategy::Unsupported),
            (ConnType::ClickHouse, Strategy::Unsupported),
            (ConnType::Duckdb, Strategy::Unsupported),
            (ConnType::Oracle, Strategy::Unsupported),
            (ConnType::Redis, Strategy::Unsupported),
            (ConnType::Mongodb, Strategy::Unsupported),
            (ConnType::Local, Strategy::Unsupported),
            (ConnType::Ssh, Strategy::Unsupported),
        ];

        for (conn_type, expected) in cases {
            assert_eq!(
                Strategy::for_conn_type(&conn_type),
                expected,
                "{conn_type:?}"
            );
        }
    }
}
