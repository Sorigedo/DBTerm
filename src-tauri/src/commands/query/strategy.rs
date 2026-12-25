use crate::models::{ColumnInfo, ConnConfig, ConnType, QueryResult, TableInfo};
use super::{CellRowUpdate, RoutineInfo, TableMetaInfo};
use super::super::driver::DriverRegistry;
use super::super::duckdb::DuckPool;
use super::super::sqlserver::SsPool;

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum QueryCapability {
    Execute,
    ListSchemas,
    ListTables,
    TableColumns,
    SchemaColumns,
    TableMetadata,
    TableDdl,
    ListRoutines,
    RoutineDdl,
    InlineEdit,
    BulkEdit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Engine {
    Mysql,
    Postgres,
    Sqlite,
    Redis,
    ClickHouse,
    Mongo,
    DuckDb,
    SqlServer,
    Oracle,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RoutineListRoute {
    Mysql,
    Postgres,
    SqlServer,
    Oracle,
    Unsupported,
}

const SELECTED_QUERY_SCHEMA: &str = "__dbtermSelectedQuerySchema";

pub(super) fn apply_selected_target(
    config: &mut ConnConfig,
    selected: Option<&str>,
) -> Result<Option<String>, String> {
    if let Some(raw) = config.extra_json.as_deref() {
        if let Ok(mut extra) = serde_json::from_str::<serde_json::Value>(raw) {
            if extra.as_object_mut().is_some_and(|object| object.remove(SELECTED_QUERY_SCHEMA).is_some()) {
                config.extra_json = Some(extra.to_string());
            }
        }
    }
    let Some(selected) = selected.filter(|name| !name.is_empty()) else { return Ok(None); };
    match config.conn_type {
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss | ConnType::Duckdb => {
            if config.conn_type == ConnType::Duckdb {
                let (catalog, schema) = selected.split_once('\u{1f}').unwrap_or((selected, "main"));
                super::validate_ident(catalog)?;
                super::validate_ident(schema)?;
            } else { super::validate_ident(selected)?; }
            let mut extra = match config.extra_json.as_deref() {
                Some(raw) => serde_json::from_str::<serde_json::Value>(raw)
                    .map_err(|_| "连接扩展配置无效，无法安全选择 schema".to_string())?,
                None => serde_json::json!({}),
            };
            let object = extra.as_object_mut().ok_or_else(|| "连接扩展配置必须是对象".to_string())?;
            let cache_target = if config.conn_type == ConnType::Duckdb {
                selected.split_once('\u{1f}').map(|(catalog, _)| catalog).unwrap_or(selected)
            } else { selected };
            object.insert(SELECTED_QUERY_SCHEMA.into(), serde_json::Value::String(cache_target.into()));
            config.extra_json = Some(extra.to_string());
            Ok(Some(selected.into()))
        }
        ConnType::Oracle => { super::validate_ident(selected)?; Ok(Some(selected.into())) },
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
        | ConnType::ClickHouse | ConnType::SqlServer => {
            super::validate_ident(selected)?;
            config.database = Some(selected.into());
            Ok(None)
        }
        ConnType::Sqlite if selected == "main" => Ok(None),
        ConnType::Sqlite => Err("当前查询会话仅连接 SQLite main 库，不能安全切换到附加库；请为目标文件单独建立连接".into()),
        _ => Ok(None),
    }
}

fn engine(kind: &ConnType) -> Engine {
    match kind {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => Engine::Mysql,
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => Engine::Postgres,
        ConnType::Sqlite => Engine::Sqlite,
        ConnType::Redis => Engine::Redis,
        ConnType::ClickHouse => Engine::ClickHouse,
        ConnType::Mongodb => Engine::Mongo,
        ConnType::Duckdb => Engine::DuckDb,
        ConnType::SqlServer => Engine::SqlServer,
        ConnType::Oracle => Engine::Oracle,
        ConnType::Ssh | ConnType::Local => Engine::Other,
    }
}

pub(super) fn routine_list_route(kind: &ConnType) -> RoutineListRoute {
    match kind {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
            RoutineListRoute::Mysql
        }
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => RoutineListRoute::Postgres,
        ConnType::SqlServer => RoutineListRoute::SqlServer,
        ConnType::Oracle => RoutineListRoute::Oracle,
        ConnType::Sqlite
        | ConnType::ClickHouse
        | ConnType::Duckdb
        | ConnType::Redis
        | ConnType::Mongodb
        | ConnType::Ssh
        | ConnType::Local => RoutineListRoute::Unsupported,
    }
}

#[cfg(test)]
pub(super) fn supports(kind: &ConnType, capability: QueryCapability) -> bool {
    use Engine::*;
    use QueryCapability::*;
    match (engine(kind), capability) {
        (Mysql | Postgres, Execute | ListSchemas | ListTables | TableColumns | SchemaColumns | TableMetadata | TableDdl | ListRoutines | RoutineDdl | InlineEdit | BulkEdit) => true,
        (Sqlite, Execute | ListSchemas | ListTables | TableColumns | SchemaColumns | TableMetadata | TableDdl | InlineEdit | BulkEdit) => true,
        (Sqlite, ListRoutines) => false,
        (ClickHouse, Execute | ListSchemas | ListTables | TableColumns | TableMetadata | TableDdl) => true,
        (DuckDb, Execute | ListSchemas | ListTables | TableColumns | TableMetadata | TableDdl) => true,
        (SqlServer, Execute | ListSchemas | ListTables | TableColumns | SchemaColumns | TableMetadata | TableDdl | ListRoutines | RoutineDdl | InlineEdit) => true,
        (Oracle, Execute | ListSchemas | ListTables | TableColumns | SchemaColumns | TableMetadata | TableDdl | ListRoutines | RoutineDdl | InlineEdit) => true,
        (Redis | Mongo, ListSchemas) => true,
        _ => false,
    }
}

pub(super) fn query_route_error(kind: &ConnType) -> &'static str {
    match engine(kind) {
        Engine::Redis => "Redis 不支持 SQL 查询",
        Engine::Mongo => "MongoDB 请使用专属 mongo_* 命令",
        Engine::DuckDb => "DuckDB 请通过 execute_query（含 duck_pool/registry）调用",
        Engine::SqlServer => "SQL Server 请通过顶层 execute_query 命令调用（需要 SsPool）",
        Engine::Oracle => "Oracle 请通过顶层 execute_query 命令调用（需要 registry）",
        Engine::Other => "此连接类型不是数据库连接",
        _ => "不支持的数据库查询策略",
    }
}

pub(super) async fn execute(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
    cancel_token: Option<&str>,
) -> Result<QueryResult, String> {
    match engine(&config.conn_type) {
        Engine::Mysql => super::mysql::query(config, password, sql, cancel_token).await,
        Engine::Postgres => super::postgres::query(config, password, sql, cancel_token).await,
        Engine::Sqlite => {
            let conn = super::sqlite::open(config).await?;
            super::sqlite::query_conn(conn, sql, cancel_token, &config.id).await
        }
        Engine::ClickHouse => super::super::clickhouse::query(config, password, sql).await,
        _ => Err(query_route_error(&config.conn_type).into()),
    }
}

pub(super) async fn execute_with_sink(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
    cancel_token: Option<&str>,
    rows_sink: &mut super::QueryRowSink,
) -> Result<QueryResult, String> {
    match engine(&config.conn_type) {
        Engine::Mysql => super::mysql::query_with_sink(config, password, sql, cancel_token, rows_sink).await,
        Engine::Postgres => super::postgres::query_with_sink(config, password, sql, cancel_token, rows_sink).await,
        Engine::Sqlite => {
            let conn = super::sqlite::open(config).await?;
            super::sqlite::query_conn_with_sink(conn, sql, cancel_token, &config.id, rows_sink).await
        }
        Engine::ClickHouse => super::super::clickhouse::query_with_sink(config, password, sql, rows_sink).await,
        _ => {
            let mut result = execute(config, password, sql, cancel_token).await?;
            for row in std::mem::take(&mut result.rows) { rows_sink.push(row).await?; }
            Ok(result)
        }
    }
}

pub(super) async fn schemas(config: &ConnConfig, password: Option<&str>) -> Result<Vec<String>, String> {
    match engine(&config.conn_type) {
        Engine::Mysql => super::mysql::schemas(config, password).await,
        Engine::Postgres => super::postgres::schemas(config, password).await,
        Engine::Sqlite => Ok(vec!["main".into()]),
        Engine::ClickHouse => super::super::clickhouse::schemas(config, password).await,
        Engine::Mongo => Err("MongoDB 请使用 mongo_list_databases".into()),
        _ => Err("此连接类型不支持 schema 浏览".into()),
    }
}

pub(super) async fn tables(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<TableInfo>, String> {
    match engine(&config.conn_type) {
        Engine::Mysql => super::mysql::tables(config, password, schema).await,
        Engine::Postgres => super::postgres::tables(config, password, schema).await,
        Engine::Sqlite => {
            let pool = super::sqlite::browse_pool(config).await?;
            super::sqlite::tables(&pool).await
        }
        Engine::ClickHouse => super::super::clickhouse::tables(config, password, schema).await,
        Engine::Mongo => Err("MongoDB 请使用 mongo_list_collections".into()),
        _ => Err("此连接类型不支持表浏览".into()),
    }
}

pub(super) async fn table_columns(
    id: &str,
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    ss_schema: Option<&str>,
    ss_pool: &SsPool,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<Vec<ColumnInfo>, String> {
    match engine(&config.conn_type) {
        Engine::Mysql => super::mysql::columns(config, password, schema, table).await,
        Engine::Postgres => super::postgres::columns(config, password, schema, table).await,
        Engine::Sqlite => {
            let pool = super::sqlite::browse_pool(config).await?;
            super::sqlite::columns(&pool, table).await
        }
        Engine::ClickHouse => super::super::clickhouse::columns(config, password, schema, table).await,
        Engine::SqlServer => super::super::sqlserver::dispatch_ss_columns_in_schema(
            id, config, schema, table, ss_schema, ss_pool,
        ).await,
        Engine::DuckDb => super::super::duckdb::dispatch_duck_columns(
            id, config, schema, table, duck_pool, registry,
        ).await,
        Engine::Oracle => super::super::oracle::table_columns_impl(
            config.clone(), schema.into(), table.into(), password.map(str::to_owned), registry,
        ).await,
        _ => Err("此连接类型不支持表结构查看".into()),
    }
}

pub(super) async fn schema_columns(
    id: &str,
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    ss_pool: &SsPool,
    registry: &DriverRegistry,
) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
    if engine(&config.conn_type) == Engine::SqlServer {
        return super::super::sqlserver::dispatch_ss_schema_columns(id, config, schema, ss_pool).await;
    }
    if engine(&config.conn_type) == Engine::Oracle {
        return super::super::oracle::schema_columns_impl(
            config.clone(), schema.into(), password.map(str::to_owned), registry,
        ).await;
    }

    match engine(&config.conn_type) {
        Engine::Mysql => super::mysql::schema_columns(config, password, schema).await,
        Engine::Postgres => super::postgres::schema_columns(config, password, schema).await,
        Engine::Sqlite => super::sqlite::schema_columns(config).await,
        _ => Err("该连接类型不支持整库列名批量加载".into()),
    }
}

pub(super) async fn table_metadata(
    id: &str,
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    ss_schema: Option<&str>,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
    ss_pool: &SsPool,
) -> Result<Vec<TableMetaInfo>, String> {
    match engine(&config.conn_type) {
        Engine::SqlServer => super::super::sqlserver::dispatch_ss_tables_meta_in_schema(
            id, config, schema, ss_schema, ss_pool,
        ).await,
        Engine::Mysql => super::mysql::tables_meta(config, password, schema).await,
        Engine::Postgres => super::postgres::tables_meta(config, password, schema).await,
        Engine::Sqlite => {
            let pool = super::sqlite::browse_pool(config).await?;
            super::sqlite::tables_meta(&pool).await
        }
        Engine::DuckDb => super::duck_tables_meta(id, config, schema, duck_pool, registry).await,
        Engine::Oracle => super::super::oracle::tables_meta_impl(
            config.clone(), schema.into(), password.map(str::to_owned), registry,
        ).await,
        Engine::ClickHouse => super::ch_tables_meta(config, password, schema).await,
        _ => Err("此连接类型不支持表元数据浏览".into()),
    }
}

pub(super) async fn list_routines(
    id: &str,
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    ss_pool: &SsPool,
    registry: &DriverRegistry,
) -> Result<Vec<RoutineInfo>, String> {
    match routine_list_route(&config.conn_type) {
        RoutineListRoute::SqlServer => super::super::sqlserver::dispatch_ss_routines(
            id, config, schema, password, ss_pool,
        ).await,
        RoutineListRoute::Mysql => super::mysql::routines(config, password, schema).await,
        RoutineListRoute::Postgres => super::postgres::routines(config, password, schema).await,
        RoutineListRoute::Oracle => super::super::oracle::list_routines_impl(
            config.clone(), schema.into(), password.map(str::to_owned), registry,
        ).await,
        RoutineListRoute::Unsupported => Ok(vec![]),
    }
}

pub(super) async fn table_ddl(
    id: &str,
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    ss_schema: Option<&str>,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
    ss_pool: &SsPool,
) -> Result<String, String> {
    match engine(&config.conn_type) {
        Engine::Mysql => super::mysql::table_ddl(config, password, schema, table).await,
        Engine::Postgres => super::postgres::table_ddl(config, password, schema, table).await,
        Engine::Sqlite => super::sqlite::ddl(&super::sqlite::url(config)?, table).await,
        Engine::DuckDb => super::super::duckdb::dispatch_duck_ddl(
            id, config, schema, table, duck_pool, registry,
        ).await,
        Engine::ClickHouse => super::super::clickhouse::table_ddl(config, password, schema, table).await,
        Engine::SqlServer => super::super::sqlserver::dispatch_ss_ddl_in_schema(
            id, config, schema, table, ss_schema, ss_pool,
        ).await,
        Engine::Oracle => super::super::oracle::get_table_ddl_impl(
            config.clone(), schema.into(), table.into(), password.map(str::to_owned), registry,
        ).await,
        _ => Err("此连接类型不支持查看 DDL".into()),
    }
}

pub(super) async fn routine_ddl(
    id: &str,
    config: ConnConfig,
    password: Option<String>,
    schema: &str,
    name: &str,
    kind: &str,
    registry: &DriverRegistry,
    ss_pool: &SsPool,
) -> Result<String, String> {
    match engine(&config.conn_type) {
        Engine::Mysql => super::mysql::routine_ddl(&config, password.as_deref(), schema, name, kind).await,
        Engine::Postgres => super::postgres::routine_ddl(&config, password.as_deref(), schema, name).await,
        Engine::SqlServer => super::super::sqlserver::dispatch_ss_ddl(
            id, &config, schema, name, ss_pool,
        ).await,
        Engine::Oracle => {
            let rtype = if kind.eq_ignore_ascii_case("function") { "FUNCTION" } else { "PROCEDURE" };
            super::super::oracle::routine_source_impl(
                config, schema.into(), name.into(), rtype.into(), password, registry,
            ).await
        }
        _ => Err("此连接类型暂不支持获取函数/存储过程定义".into()),
    }
}

pub(super) async fn inline_edit(
    id: &str,
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    column: &str,
    new_value: Option<String>,
    pk_columns: &[String],
    pk_values: &[Option<String>],
    expected: &Option<String>,
    ss_schema: Option<&str>,
    ss_pool: &SsPool,
    registry: &DriverRegistry,
) -> Result<(), String> {
    let changes = vec![CellRowUpdate {
        columns: vec![column.into()],
        values: vec![new_value.clone()],
        pk_columns: pk_columns.to_vec(),
        pk_values: pk_values.to_vec(),
        expected_values: Some(vec![expected.clone()]),
    }];
    match engine(&config.conn_type) {
        Engine::Mysql => super::mysql::update_cells(config, password, schema, table, &changes).await,
        Engine::Postgres => super::postgres::update_cells(config, password, schema, table, &changes).await,
        Engine::Sqlite => super::sqlite::update_cells(&super::sqlite::url(config)?, table, &changes).await,
        Engine::SqlServer => super::super::sqlserver::ss_update_cell(
            id, config, schema, table, column, new_value, pk_columns, pk_values,
            expected, ss_pool, ss_schema,
        ).await,
        Engine::Oracle => super::super::oracle::update_cell_impl(
            config.clone(), schema.into(), table.into(), column.into(), new_value,
            pk_columns.to_vec(), pk_values.to_vec(), expected.clone(),
            password.map(str::to_owned), registry,
        ).await,
        _ => Err("此连接类型不支持行内编辑".into()),
    }
}

pub(super) async fn bulk_edit(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    changes: &[CellRowUpdate],
) -> Result<(), String> {
    match engine(&config.conn_type) {
        Engine::Mysql => super::mysql::update_cells(config, password, schema, table, changes).await,
        Engine::Postgres => super::postgres::update_cells(config, password, schema, table, changes).await,
        Engine::Sqlite => super::sqlite::update_cells(&super::sqlite::url(config)?, table, changes).await,
        _ => Err("当前数据库暂不支持多项修改的原子保存，请每次仅保留一项修改后提交".into()),
    }
}
