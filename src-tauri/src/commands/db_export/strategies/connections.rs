use super::ExportStrategy;
use crate::{commands::db_export::DbConn, storage::StorageState};
use tauri::State;

pub(in crate::commands::db_export) async fn open_conn(
    id: &str,
    storage: &State<'_, StorageState>,
    database: Option<&str>,
    sql: &str,
) -> Result<DbConn, String> {
    let configs = storage.lock().unwrap().load()?;
    let mut config = configs
        .into_iter()
        .find(|config| config.id == id)
        .ok_or_else(|| format!("连接不存在: {id}"))?;
    super::super::validate_export_readonly_sql(&config, sql)?;
    let selected_schema_path = super::super::prepare_export_target(&mut config, database)?;

    let password = crate::keychain::get_password(id)?;
    let password = password.as_deref().unwrap_or("");

    match ExportStrategy::for_conn_type(&config.conn_type) {
        // Reuse query connections so SSH tunnels, TLS, charset settings and the
        // selected server target match the results shown by the query workspace.
        ExportStrategy::Mysql => {
            let (conn, tunnel) =
                crate::commands::query::mysql_connect(&config, Some(password)).await?;
            Ok(DbConn::MySql(conn, tunnel))
        }
        ExportStrategy::Postgres => {
            let (mut conn, tunnel) =
                crate::commands::query::pg_connect(&config, Some(password)).await?;
            if let Some(path) = selected_schema_path {
                // Bind the selected schema on the same initialized session that
                // will stream the untouched export SQL.
                sqlx::query("SELECT set_config('search_path', $1, false)")
                    .bind(path)
                    .execute(&mut conn)
                    .await
                    .map_err(|e| format!("选择导出 schema 失败: {e}"))?;
            }
            Ok(DbConn::Pg(conn, tunnel))
        }
        ExportStrategy::Sqlite => {
            let conn = open_sqlite_export_connection(&config).await?;
            Ok(DbConn::Sqlite(conn))
        }
        _ => Err("暂不支持此连接类型的流式导出".into()),
    }
}

pub(in crate::commands::db_export) async fn open_sqlite_export_connection(
    config: &crate::models::ConnConfig,
) -> Result<sqlx::sqlite::SqliteConnection, String> {
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions};
    use std::str::FromStr;

    let url = crate::commands::query::sqlite_url(config)?;
    let options = SqliteConnectOptions::from_str(&url)
        .map_err(|e| format!("SQLite URL 解析失败: {e}"))?
        .log_statements(log::LevelFilter::Off);
    let mut conn = options
        .connect()
        .await
        .map_err(|e| format!("SQLite 连接失败: {e}"))?;
    if super::super::export_requires_readonly(config)? {
        sqlx::query("PRAGMA query_only=ON")
            .execute(&mut conn)
            .await
            .map_err(|e| format!("设置导出只读会话失败: {e}"))?;
    }
    Ok(conn)
}
