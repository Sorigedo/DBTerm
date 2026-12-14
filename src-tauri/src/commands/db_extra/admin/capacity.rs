use super::super::*;

mod mysql;
mod postgres;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Engine {
    Mysql,
    Postgres,
}

fn route(conn_type: &ConnType) -> Option<Engine> {
    match conn_type {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
            Some(Engine::Mysql)
        }
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => Some(Engine::Postgres),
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
    fn capacity_routes_each_connection_type_through_the_production_selector() {
        let cases = [
            (ConnType::Local, None),
            (ConnType::Ssh, None),
            (ConnType::Mysql, Some(Engine::Mysql)),
            (ConnType::Postgres, Some(Engine::Postgres)),
            (ConnType::Sqlite, None),
            (ConnType::Redis, None),
            (ConnType::Tidb, Some(Engine::Mysql)),
            (ConnType::OceanBase, Some(Engine::Mysql)),
            (ConnType::Mariadb, Some(Engine::Mysql)),
            (ConnType::KingBase, Some(Engine::Postgres)),
            (ConnType::OpenGauss, Some(Engine::Postgres)),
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
    fn capacity_route_rejects_non_supported_connection_types() {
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

pub(in crate::commands::db_extra) async fn db_table_sizes_impl(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<TableSizeEntry>, String> {
    if !schema.is_empty() {
        validate_ident(&schema)?;
    }
    let (config, password) = load_conn(&id, &storage).await?;
    match route(&config.conn_type) {
        Some(Engine::Mysql) => mysql::table_sizes(&config, password.as_deref(), &schema).await,
        Some(Engine::Postgres) => {
            postgres::table_sizes(&config, password.as_deref(), &schema).await
        }
        None => Err("此连接类型不支持容量统计".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_show_variables_impl(
    id: String,
    kind: String, // "variables" | "status" | "global_variables" | "global_status"
    storage: State<'_, StorageState>,
) -> Result<Vec<VarEntry>, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    match route(&config.conn_type) {
        Some(Engine::Mysql) => mysql::show_variables(&config, password.as_deref(), &kind).await,
        Some(Engine::Postgres) => postgres::show_variables(&config, password.as_deref()).await,
        None => Err("此连接类型不支持变量查看".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_instance_info_impl(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
) -> Result<InstanceInfo, String> {
    if !schema.is_empty() {
        validate_ident(&schema)?;
    }
    let (config, password) = load_conn(&id, &storage).await?;
    match route(&config.conn_type) {
        Some(Engine::Mysql) => mysql::instance_info(&config, password.as_deref(), &schema).await,
        Some(Engine::Postgres) => {
            postgres::instance_info(&config, password.as_deref(), &schema).await
        }
        None => Err("此连接类型不支持实例信息查看".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_create_database_impl(
    id: String,
    db_name: String,
    charset: String,
    collate: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    validate_ident(&db_name)?;
    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    match route(&config.conn_type) {
        Some(Engine::Mysql) => {
            mysql::create_database(&config, password.as_deref(), &db_name, &charset, &collate).await
        }
        Some(Engine::Postgres) => {
            postgres::create_database(&config, password.as_deref(), &db_name, &charset).await
        }
        None => Err("此连接类型不支持创建数据库".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_drop_database_impl(
    id: String,
    db_name: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    validate_ident(&db_name)?;
    // 后端防线：禁止删除系统库（误删会毁掉实例）
    {
        let name = db_name.to_lowercase();
        const SYSTEM_DATABASES: &[&str] = &[
            "mysql",
            "information_schema",
            "performance_schema",
            "sys",
            "pg_catalog",
            "pg_toast",
        ];
        if SYSTEM_DATABASES.contains(&name.as_str()) || name.starts_with("pg_") {
            return Err(format!("禁止删除系统数据库：{db_name}"));
        }
    }
    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    match route(&config.conn_type) {
        Some(Engine::Mysql) => mysql::drop_database(&config, password.as_deref(), &db_name).await,
        Some(Engine::Postgres) => {
            postgres::drop_database(&config, password.as_deref(), &db_name).await
        }
        None => Err("此连接类型不支持删除数据库".into()),
    }
}
