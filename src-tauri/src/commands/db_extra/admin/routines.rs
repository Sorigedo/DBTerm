use super::super::*;

mod mysql;
mod postgres;

#[cfg(test)]
#[path = "routines/strategy_tests.rs"]
mod strategy_tests;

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

impl Engine {
    async fn drop_routine(
        self,
        config: &ConnConfig,
        password: Option<&str>,
        schema: &str,
        name: &str,
        kind: &str,
    ) -> Result<(), String> {
        match self {
            Self::Mysql => mysql::drop_routine(config, password, schema, name, kind).await,
            Self::Mariadb => mysql::drop_routine(config, password, schema, name, kind).await,
            Self::Tidb => mysql::drop_routine(config, password, schema, name, kind).await,
            Self::OceanBase => mysql::drop_routine(config, password, schema, name, kind).await,
            Self::Postgres => postgres::drop_routine(config, password, schema, name, kind).await,
            Self::KingBase => postgres::drop_routine(config, password, schema, name, kind).await,
            Self::OpenGauss => postgres::drop_routine(config, password, schema, name, kind).await,
        }
    }

    async fn call_procedure(
        self,
        config: &ConnConfig,
        password: Option<&str>,
        schema: &str,
        name: &str,
        param_values: &[&str],
    ) -> Result<serde_json::Value, String> {
        match self {
            Self::Mysql => {
                mysql::call_procedure(config, password, schema, name, param_values).await
            }
            Self::Mariadb => {
                mysql::call_procedure(config, password, schema, name, param_values).await
            }
            Self::Tidb => mysql::call_procedure(config, password, schema, name, param_values).await,
            Self::OceanBase => {
                mysql::call_procedure(config, password, schema, name, param_values).await
            }
            Self::Postgres => {
                postgres::call_procedure(config, password, schema, name, param_values).await
            }
            Self::KingBase => {
                postgres::call_procedure(config, password, schema, name, param_values).await
            }
            Self::OpenGauss => {
                postgres::call_procedure(config, password, schema, name, param_values).await
            }
        }
    }
}

pub(in crate::commands::db_extra) async fn db_drop_routine_impl(
    id: String,
    schema: String,
    name: String,
    routine_type: String, // "PROCEDURE" | "FUNCTION"
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    let kind = match routine_type.to_uppercase().as_str() {
        "PROCEDURE" => "PROCEDURE",
        "FUNCTION" => "FUNCTION",
        other => return Err(format!("不支持的例程类型: {other}")),
    };
    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    match route(&config.conn_type) {
        Some(engine) => {
            engine
                .drop_routine(&config, password.as_deref(), &schema, &name, kind)
                .await
        }
        None => Err("此连接类型不支持删除例程".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_call_procedure_impl(
    id: String,
    schema: String,
    name: String,
    params: Vec<ProcParam>,
    storage: State<'_, StorageState>,
) -> Result<serde_json::Value, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    let param_values: Vec<&str> = params.iter().map(|p| p.value.as_str()).collect();

    match route(&config.conn_type) {
        Some(engine) => {
            engine
                .call_procedure(&config, password.as_deref(), &schema, &name, &param_values)
                .await
        }
        None => Err("此连接类型不支持执行存储过程".into()),
    }
}
