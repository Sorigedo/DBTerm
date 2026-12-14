use super::super::*;
use std::collections::HashSet;

mod clickhouse;
mod duckdb;
mod mysql;
mod oracle;
mod postgres;
mod sqlite;
mod sqlserver;

#[derive(Debug, Clone, Copy)]
enum Command {
    DataDictionary,
    InstanceMetrics,
    ErData,
    FulltextSearch,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Engine {
    Mysql,
    Postgres,
    Sqlite,
    Duckdb,
    Oracle,
    SqlServer,
    ClickHouse,
}

fn route(command: Command, conn_type: &ConnType) -> Option<Engine> {
    let catalog = matches!(command, Command::DataDictionary | Command::ErData);
    match conn_type {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
            Some(Engine::Mysql)
        }
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => Some(Engine::Postgres),
        ConnType::Sqlite => catalog.then_some(Engine::Sqlite),
        ConnType::Duckdb => catalog.then_some(Engine::Duckdb),
        ConnType::Oracle => catalog.then_some(Engine::Oracle),
        ConnType::SqlServer => catalog.then_some(Engine::SqlServer),
        ConnType::ClickHouse => catalog.then_some(Engine::ClickHouse),
        ConnType::Local | ConnType::Ssh | ConnType::Redis | ConnType::Mongodb => None,
    }
}

pub(in crate::commands::db_extra) async fn db_data_dictionary_impl(
    id: String,
    schema: String,
    ss_schema: Option<String>,
    // 可选：仅生成这些表的字典（单表/多选）；None 或空 → 整库全部基表
    tables: Option<Vec<String>>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, crate::commands::driver::DriverRegistry>,
    ss_pool: State<'_, SsPool>,
) -> Result<Vec<DictTable>, String> {
    let only: Option<HashSet<String>> = tables
        .filter(|v| !v.is_empty())
        .map(|v| v.into_iter().collect());
    let (cfg, pwd) = load_conn(&id, &storage).await?;
    match route(Command::DataDictionary, &cfg.conn_type) {
        Some(Engine::Mysql) => {
            mysql::data_dictionary(&cfg, pwd.as_deref(), &schema, only.as_ref()).await
        }
        Some(Engine::Postgres) => {
            postgres::data_dictionary(&cfg, pwd.as_deref(), &schema, only.as_ref()).await
        }
        Some(Engine::Duckdb) => {
            duckdb::data_dictionary(&id, &cfg, &schema, only.as_ref(), &duck_pool, &registry).await
        }
        Some(Engine::Sqlite) => sqlite::data_dictionary(&cfg, &schema, only.as_ref()).await,
        Some(Engine::Oracle) => {
            oracle::data_dictionary(&cfg, pwd, &schema, only.as_ref(), &registry).await
        }
        Some(Engine::SqlServer) => {
            sqlserver::data_dictionary(
                &id,
                &cfg,
                &schema,
                only.as_ref(),
                ss_schema.as_deref(),
                &ss_pool,
            )
            .await
        }
        Some(Engine::ClickHouse) => {
            clickhouse::data_dictionary(&cfg, pwd.as_deref(), &schema, only.as_ref()).await
        }
        None => Err("不支持的连接类型".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_instance_metrics_impl(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<InstanceMetrics, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    match route(Command::InstanceMetrics, &config.conn_type) {
        Some(Engine::Mysql) => mysql::instance_metrics(&config, password.as_deref()).await,
        Some(Engine::Postgres) => postgres::instance_metrics(&config, password.as_deref()).await,
        _ => Err("不支持的连接类型".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_er_data_impl(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<ErData, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    match route(Command::ErData, &config.conn_type) {
        Some(Engine::Mysql) => mysql::er_data(&config, password.as_deref(), &schema).await,
        Some(Engine::Postgres) => postgres::er_data(&config, password.as_deref(), &schema).await,
        Some(Engine::Oracle) => oracle::er_data(&config, password, &schema, &registry).await,
        Some(Engine::SqlServer) => sqlserver::er_data(&id, &config, &schema, &ss_pool).await,
        Some(Engine::ClickHouse) => {
            clickhouse::er_data(&config, password.as_deref(), &schema).await
        }
        Some(Engine::Duckdb) => duckdb::er_data(&id, &config, &schema, &duck_pool, &registry).await,
        Some(Engine::Sqlite) => sqlite::er_data(&config).await,
        None => Err("不支持的连接类型".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_fulltext_search_impl(
    id: String,
    schema: String,
    tables: Vec<String>,
    search: String,
    limit_per_table: Option<i64>,
    storage: State<'_, StorageState>,
) -> Result<Vec<SearchHit>, String> {
    if search.is_empty() {
        return Ok(vec![]);
    }
    let per = limit_per_table.unwrap_or(20).min(100);
    let (config, password) = load_conn(&id, &storage).await?;
    match route(Command::FulltextSearch, &config.conn_type) {
        Some(Engine::Mysql) => {
            mysql::fulltext_search(&config, password.as_deref(), &schema, tables, &search, per)
                .await
        }
        Some(Engine::Postgres) => {
            postgres::fulltext_search(&config, password.as_deref(), &schema, tables, &search, per)
                .await
        }
        _ => Err("不支持的连接类型".into()),
    }
}

// 通用：把列结果行（name,dtype,nullable,keyType,default,comment）解析为 DictColumn
fn dict_cols(rows: Vec<Vec<Option<String>>>) -> Vec<DictColumn> {
    rows.into_iter()
        .map(|r| {
            let g = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
            let n = g(2);
            DictColumn {
                name: g(0),
                data_type: g(1),
                nullable: n.eq_ignore_ascii_case("YES") || n.eq_ignore_ascii_case("Y") || n == "1",
                key_type: g(3),
                default_val: g(4),
                extra: String::new(),
                comment: g(5),
            }
        })
        .collect()
}

// 把标准结果行（tname,cname,dtype,nullable,keyflag）/（ftable,fcol,ttable,tcol）解析为 ErData。
// 供 Oracle / SQLServer / ClickHouse / DuckDB / SQLite 等走通用查询分发的分支复用。
fn build_tables(rows: Vec<Vec<Option<String>>>) -> Vec<ErTable> {
    let mut map: std::collections::BTreeMap<String, Vec<ErColumn>> =
        std::collections::BTreeMap::new();
    for r in rows {
        let g = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
        let n = g(3);
        map.entry(g(0)).or_default().push(ErColumn {
            name: g(1),
            data_type: g(2),
            is_pk: g(4) == "PRI",
            is_nullable: n.eq_ignore_ascii_case("YES") || n.eq_ignore_ascii_case("Y") || n == "1",
        });
    }
    map.into_iter()
        .map(|(name, columns)| ErTable { name, columns })
        .collect()
}
fn build_fks(rows: Vec<Vec<Option<String>>>) -> Vec<ErFk> {
    rows.into_iter()
        .map(|r| {
            let g = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
            ErFk {
                from_table: g(0),
                from_col: g(1),
                to_table: g(2),
                to_col: g(3),
            }
        })
        .collect()
}

fn empty_query_result() -> crate::models::QueryResult {
    crate::models::QueryResult {
        columns: vec![],
        rows: vec![],
        rows_affected: 0,
        execution_time_ms: 0,
        truncated: false,
        is_select: false,
    }
}

#[cfg(test)]
mod tests;
