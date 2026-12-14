use super::super::*;

mod duckdb;
mod mariadb;
mod mysql;
mod oracle;
mod postgres;
mod sqlite;

#[derive(Clone, Copy, Debug)]
enum Command {
    Explain,
    SlowQueries,
    ListUsers,
    HealthCheck,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Engine {
    Mysql,
    Mariadb,
    Postgres,
    Sqlite,
    Duckdb,
    Oracle,
}

fn route(conn_type: &ConnType, command: Command) -> Option<Engine> {
    match conn_type {
        ConnType::Mariadb if matches!(command, Command::ListUsers) => Some(Engine::Mariadb),
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
            Some(Engine::Mysql)
        }
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => Some(Engine::Postgres),
        ConnType::Sqlite if matches!(command, Command::Explain) => Some(Engine::Sqlite),
        ConnType::Duckdb if matches!(command, Command::Explain) => Some(Engine::Duckdb),
        ConnType::Oracle if matches!(command, Command::Explain) => Some(Engine::Oracle),
        ConnType::Sqlite
        | ConnType::Duckdb
        | ConnType::Oracle
        | ConnType::Local
        | ConnType::Ssh
        | ConnType::Redis
        | ConnType::Mongodb
        | ConnType::ClickHouse
        | ConnType::SqlServer => None,
    }
}

pub(in crate::commands::db_extra) async fn db_explain_impl(
    id: String,
    sql_text: String,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<Vec<ExplainRow>, String> {
    if sql_text.trim().is_empty() {
        return Err("SQL 不能为空".into());
    }
    let (config, password) = load_conn(&id, &storage).await?;
    match route(&config.conn_type, Command::Explain) {
        Some(Engine::Mysql) => mysql::explain(&config, password.as_deref(), &sql_text).await,
        Some(Engine::Postgres) => postgres::explain(&config, password.as_deref(), &sql_text).await,
        Some(Engine::Sqlite) => sqlite::explain(&config, &sql_text).await,
        Some(Engine::Duckdb) => {
            duckdb::explain(&id, &config, &sql_text, &duck_pool, &registry).await
        }
        Some(Engine::Oracle) => oracle::explain(config, password, sql_text, &registry).await,
        _ => Err("此连接类型不支持 EXPLAIN".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_slow_queries_impl(
    id: String,
    limit: u64,
    storage: State<'_, StorageState>,
) -> Result<Vec<SlowQueryEntry>, String> {
    let lim = limit.clamp(1, 200);
    let (config, password) = load_conn(&id, &storage).await?;
    match route(&config.conn_type, Command::SlowQueries) {
        Some(Engine::Mysql) => mysql::slow_queries(&config, password.as_deref(), lim).await,
        Some(Engine::Postgres) => postgres::slow_queries(&config, password.as_deref(), lim).await,
        _ => Err("此连接类型不支持慢查询查看".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_list_users_impl(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<UserEntry>, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    match route(&config.conn_type, Command::ListUsers) {
        Some(Engine::Mysql) => mysql::list_users(&config, password.as_deref()).await,
        Some(Engine::Mariadb) => mariadb::list_users(&config, password.as_deref()).await,
        Some(Engine::Postgres) => postgres::list_users(&config, password.as_deref()).await,
        _ => Err("此连接类型不支持用户管理".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_health_check_impl(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<HealthItem>, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    match route(&config.conn_type, Command::HealthCheck) {
        Some(Engine::Mysql) => mysql::health_check(&config, password.as_deref(), schema).await,
        Some(Engine::Postgres) => {
            postgres::health_check(&config, password.as_deref(), schema).await
        }
        _ => Err("此连接类型不支持健康巡检".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{route, Command, ConnType, Engine};

    #[test]
    fn diagnostic_routes_cover_each_command_and_connection_type() {
        use Engine::{Duckdb, Mariadb, Mysql, Oracle, Postgres, Sqlite};
        let commands = [
            Command::Explain,
            Command::SlowQueries,
            Command::ListUsers,
            Command::HealthCheck,
        ];
        let cases = [
            (ConnType::Local, [None; 4]),
            (ConnType::Ssh, [None; 4]),
            (ConnType::Mysql, [Some(Mysql); 4]),
            (ConnType::Postgres, [Some(Postgres); 4]),
            (ConnType::Sqlite, [Some(Sqlite), None, None, None]),
            (ConnType::Redis, [None; 4]),
            (ConnType::Tidb, [Some(Mysql); 4]),
            (ConnType::OceanBase, [Some(Mysql); 4]),
            (
                ConnType::Mariadb,
                [Some(Mysql), Some(Mysql), Some(Mariadb), Some(Mysql)],
            ),
            (ConnType::KingBase, [Some(Postgres); 4]),
            (ConnType::OpenGauss, [Some(Postgres); 4]),
            (ConnType::ClickHouse, [None; 4]),
            (ConnType::Mongodb, [None; 4]),
            (ConnType::Duckdb, [Some(Duckdb), None, None, None]),
            (ConnType::SqlServer, [None; 4]),
            (ConnType::Oracle, [Some(Oracle), None, None, None]),
        ];
        for (conn_type, expected) in cases {
            for (command, engine) in commands.into_iter().zip(expected) {
                assert_eq!(
                    route(&conn_type, command),
                    engine,
                    "{conn_type:?} {command:?}"
                );
            }
        }
    }
}
