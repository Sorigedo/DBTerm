mod duckdb;
mod mysql;
mod postgres;
mod sqlite;

#[cfg(test)]
mod strategy_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Engine {
    Mysql,
    Postgres,
    Sqlite,
    Duckdb,
    Unsupported,
}

const UNSUPPORTED_ERROR: &str = "不支持的连接类型";

fn route(conn_type: &ConnType) -> Engine {
    match conn_type {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => Engine::Mysql,
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => Engine::Postgres,
        ConnType::Sqlite => Engine::Sqlite,
        ConnType::Duckdb => Engine::Duckdb,
        ConnType::Local
        | ConnType::Ssh
        | ConnType::Redis
        | ConnType::ClickHouse
        | ConnType::Mongodb
        | ConnType::SqlServer
        | ConnType::Oracle => Engine::Unsupported,
    }
}

pub(super) async fn get_table_count(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    duck_pool: &DuckPool,
    registry: &crate::commands::driver::DriverRegistry,
) -> Result<i64, String> {
    match route(&config.conn_type) {
        Engine::Mysql => mysql::get_table_count(config, password, schema, table).await,
        Engine::Postgres => postgres::get_table_count(config, password, schema, table).await,
        Engine::Sqlite => sqlite::get_table_count(config, schema, table).await,
        Engine::Duckdb => duckdb::get_table_count(config, schema, table, duck_pool, registry).await,
        Engine::Unsupported => Err(UNSUPPORTED_ERROR.into()),
    }
}

use crate::{
    commands::duckdb::DuckPool,
    models::{ConnConfig, ConnType},
};
