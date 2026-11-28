use tauri::State;
use uuid::Uuid;

use crate::{
    keychain,
    models::{ConnConfig, ConnType, TestResult},
    storage::StorageState,
    tester,
    commands::driver::DriverRegistry,
};

#[tauri::command]
pub fn list_connections(storage: State<'_, StorageState>) -> Result<Vec<ConnConfig>, String> {
    storage.lock().unwrap_or_else(std::sync::PoisonError::into_inner).load()
}
#[tauri::command]
pub async fn save_connection(
    mut config: ConnConfig,
    password: Option<String>,
    storage: State<'_, StorageState>,
) -> Result<ConnConfig, String> {
    if config.id.is_empty() {
        config.id = Uuid::new_v4().to_string();
    }

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);

    if config.created_at == 0 {
        config.created_at = now;
    }
    config.updated_at = now;

    match password {
        Some(pwd) if !pwd.is_empty() => keychain::set_password(&config.id, &pwd)?,
        Some(_) => keychain::delete_password(&config.id)?, // 空字符串=明确清除密码
        None => {}                                          // None=不修改
    }

    // SSH：把代理/跳板密码迁出 extra_json 明文 → keychain（仅非空才迁，空=保留既有，避免编辑重存丢密码）
    if config.conn_type == crate::models::ConnType::Ssh {
        crate::ssh::stash_secrets(&mut config)?;
    } else {
        // DB 连接：把 SSH 隧道密码同样迁出 extra_json 明文 → keychain
        crate::ssh::stash_db_tunnel_secret(&mut config)?;
    }

    // Persist first. A failed write must not report the new endpoint while the
    // next load still returns the old configuration. Do not hold storage over await.
    let saved = {
        storage.lock().unwrap_or_else(std::sync::PoisonError::into_inner).upsert(config)?
    };
    crate::db_tunnel::DbTunnel::invalidate_shared(&saved.id).await;

    // 配置变更后失效各引擎连接池，使新主机/密码/只读等配置生效
    crate::commands::query::invalidate_mysql_pool(&saved.id);
    crate::commands::query::invalidate_pg_pool(&saved.id);
    crate::commands::query::invalidate_sqlite_pool(&saved.id);
    crate::commands::clickhouse_tcp::invalidate(&saved.id);
    crate::commands::clickhouse::invalidate_client(&saved.id);
    Ok(saved)
}

#[tauri::command]
pub async fn delete_connection(
    id: String,
    storage: State<'_, StorageState>,
    ssh_state: State<'_, crate::ssh::SshState>,
    tx_state: State<'_, crate::commands::db_tx::TxState>,
    oracle_tx_pool: State<'_, crate::commands::oracle::OracleTxPool>,
    redis_pool: State<'_, crate::commands::redis::RedisPool>,
    redis_readonly: State<'_, crate::commands::redis::server::RedisReadonly>,
    mongo_pool: State<'_, crate::commands::mongo::MongoPool>,
    mongo_tx_map: State<'_, crate::commands::mongo::tx::MongoTxMap>,
    mongo_watchers: State<'_, crate::commands::mongo::stream::MongoWatchMap>,
    duck_pool: State<'_, crate::commands::duckdb::DuckPool>,
    sqlserver_pool: State<'_, crate::commands::sqlserver::SsPool>,
    sqlite_attach: State<'_, crate::commands::sqlite_admin::SqliteAttachMap>,
    sqlite_watchers: State<'_, crate::commands::sqlite_admin::SqliteWatcherMap>,
) -> Result<(), String> {
    // Roll back retained manual transactions before removing credentials or config.
    crate::commands::db_tx::cleanup_connection_transaction(&id, &tx_state, &oracle_tx_pool).await?;
    crate::commands::mongo::tx::mongo_tx_cleanup(id.clone(), mongo_tx_map).await?;
    crate::commands::mongo::stream::mongo_watch_cleanup(&id, &mongo_watchers).await;
    crate::commands::duckdb::duckdb_disconnect(id.clone(), duck_pool).await?;
    crate::commands::mongo::mongo_disconnect(id.clone(), mongo_pool).await?;
    crate::commands::redis::redis_disconnect(id.clone(), redis_pool).await?;
    redis_readonly.lock().await.remove(&id);
    crate::commands::sqlserver::ss_disconnect(id.clone(), sqlserver_pool).await?;
    sqlite_attach.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);
    sqlite_watchers.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);

    keychain::delete_password(&id)?;
    crate::ssh::purge_secrets(&id);   // 一并清理代理/跳板密码 keychain 条目
    { storage.lock().unwrap_or_else(std::sync::PoisonError::into_inner).delete(&id)?; }
    crate::commands::ssh::disconnect_connection_sessions(&id, &ssh_state);
    crate::ssh::sftp::invalidate(&id);
    crate::db_tunnel::DbTunnel::invalidate_shared(&id).await;
    crate::commands::query::invalidate_mysql_pool(&id);
    crate::commands::query::invalidate_pg_pool(&id);
    crate::commands::query::invalidate_sqlite_pool(&id);
    crate::commands::clickhouse_tcp::invalidate(&id);
    crate::commands::clickhouse::invalidate_client(&id);
    Ok(())
}

#[tauri::command]
pub fn get_connection_password(id: String) -> Result<Option<String>, String> {
    if id.trim().is_empty() {
        return Err("连接 ID 不能为空".into());
    }
    keychain::get_password(&id)
}

/// 清空本机全部数据：连接配置 + 密码 + 已信任主机。不可恢复，供「卸载前清理」用。
#[tauri::command]
pub fn wipe_local_data(storage: State<'_, StorageState>) -> Result<(), String> {
    storage.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear()?;
    keychain::clear_all()?;
    crate::ssh::clear_known_hosts()?;
    Ok(())
}

#[tauri::command]
pub async fn test_connection(
    config: ConnConfig,
    password: Option<String>,
    registry: State<'_, DriverRegistry>,
) -> Result<TestResult, String> {
    let effective = match password {
        Some(p) if !p.is_empty() => Some(p),
        _ if !config.id.is_empty() => keychain::get_password(&config.id).ok().flatten(),
        _ => None,
    };
    if config.conn_type == ConnType::Duckdb {
        return Ok(crate::commands::duckdb::test_connection(&config, &registry).await);
    }
    if config.conn_type == ConnType::Oracle {
        return Ok(crate::commands::oracle::test_connection(&config, effective.as_deref(), &registry).await);
    }
    Ok(tester::test(&config, effective.as_deref()).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_connection_password_empty_id() {
        let result = get_connection_password("".to_string());
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("不能为空"));
    }

    #[test]
    fn test_get_connection_password_whitespace_id() {
        let result = get_connection_password("   ".to_string());
        assert!(result.is_err());
    }
}
