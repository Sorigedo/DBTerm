use super::super::*;

mod mysql;
mod postgres;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Engine {
    Mysql,
    Mariadb,
    Tidb,
    OceanBase,
    Postgres,
    KingBase,
    OpenGauss,
}

fn route(conn_type: &ConnType) -> Option<Engine> {
    match conn_type {
        ConnType::Mysql => Some(Engine::Mysql),
        ConnType::Mariadb => Some(Engine::Mariadb),
        ConnType::Tidb => Some(Engine::Tidb),
        ConnType::OceanBase => Some(Engine::OceanBase),
        ConnType::Postgres => Some(Engine::Postgres),
        ConnType::KingBase => Some(Engine::KingBase),
        ConnType::OpenGauss => Some(Engine::OpenGauss),
        ConnType::Local
        | ConnType::Ssh
        | ConnType::Sqlite
        | ConnType::Redis
        | ConnType::ClickHouse
        | ConnType::Mongodb
        | ConnType::Duckdb
        | ConnType::SqlServer
        | ConnType::Oracle => None,
    }
}

#[cfg(test)]
mod route_tests {
    use super::{route, Engine};
    use crate::models::ConnType;

    #[test]
    fn process_routes_every_connection_type_through_the_production_selector() {
        let cases = [
            (ConnType::Local, None),
            (ConnType::Ssh, None),
            (ConnType::Mysql, Some(Engine::Mysql)),
            (ConnType::Postgres, Some(Engine::Postgres)),
            (ConnType::Sqlite, None),
            (ConnType::Redis, None),
            (ConnType::Tidb, Some(Engine::Tidb)),
            (ConnType::OceanBase, Some(Engine::OceanBase)),
            (ConnType::Mariadb, Some(Engine::Mariadb)),
            (ConnType::KingBase, Some(Engine::KingBase)),
            (ConnType::OpenGauss, Some(Engine::OpenGauss)),
            (ConnType::ClickHouse, None),
            (ConnType::Mongodb, None),
            (ConnType::Duckdb, None),
            (ConnType::SqlServer, None),
            (ConnType::Oracle, None),
        ];

        for (conn_type, expected) in cases {
            assert_eq!(route(&conn_type), expected, "route for {conn_type:?}");
        }
    }

    #[test]
    fn process_selector_returns_none_for_every_unsupported_connection_type() {
        for conn_type in [
            ConnType::Local,
            ConnType::Ssh,
            ConnType::Sqlite,
            ConnType::Redis,
            ConnType::ClickHouse,
            ConnType::Mongodb,
            ConnType::Duckdb,
            ConnType::SqlServer,
            ConnType::Oracle,
        ] {
            assert_eq!(route(&conn_type), None, "route for {conn_type:?}");
        }
    }
}

pub(in crate::commands::db_extra) async fn db_process_list_impl(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<ProcessEntry>, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    match route(&config.conn_type) {
        Some(Engine::Mysql | Engine::Mariadb | Engine::Tidb | Engine::OceanBase) => {
            mysql::process_list(&config, password.as_deref()).await
        }
        Some(Engine::Postgres | Engine::KingBase | Engine::OpenGauss) => {
            postgres::process_list(&config, password.as_deref()).await
        }
        _ => Err("此连接类型不支持进程列表查询".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_kill_process_impl(
    id: String,
    process_id: u64,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    let (config, password) = load_conn(&id, &storage).await?;
    match route(&config.conn_type) {
        Some(Engine::Mysql | Engine::Mariadb | Engine::Tidb | Engine::OceanBase) => {
            mysql::kill_process(&config, password.as_deref(), process_id).await
        }
        Some(Engine::Postgres | Engine::KingBase | Engine::OpenGauss) => {
            postgres::kill_process(&config, password.as_deref(), process_id).await
        }
        _ => Err("此连接类型不支持终止进程操作".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_terminate_process_impl(
    id: String,
    process_id: u64,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    let (config, password) = load_conn(&id, &storage).await?;
    match route(&config.conn_type) {
        Some(Engine::Postgres | Engine::KingBase | Engine::OpenGauss) => {
            postgres::terminate_process(&config, password.as_deref(), process_id).await
        }
        _ => Err("pg_terminate_backend 仅支持 PostgreSQL 兼容数据库".into()),
    }
}
