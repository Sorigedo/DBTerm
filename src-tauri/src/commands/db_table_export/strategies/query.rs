use super::ExportStrategy;
use crate::{
    commands::{driver::DriverRegistry, duckdb::DuckPool, sqlserver::SsPool},
    models::ConnConfig,
};

mod clickhouse;
mod duckdb;
mod mysql;
mod oracle;
mod postgres;
mod sqlite;
mod sqlserver;

pub async fn run_query<F>(
    strategy: ExportStrategy,
    id: &str,
    config: &ConnConfig,
    password: Option<&str>,
    select_sql: &str,
    tagged_sql: &str,
    format: &str,
    where_prefix: &str,
    where_clause: Option<&str>,
    mysql_conn: Option<&mut sqlx::mysql::MySqlConnection>,
    duck_pool: &DuckPool,
    ss_pool: &SsPool,
    registry: &DriverRegistry,
    on_row: &mut F,
) -> Result<Vec<String>, String>
where
    F: FnMut(Vec<String>, Vec<Option<String>>, Option<Vec<String>>) -> Result<(), String>,
{
    match strategy {
        ExportStrategy::Mysql => {
            mysql::run_query(mysql_conn, format, where_prefix, where_clause, on_row).await
        }
        ExportStrategy::Postgres => postgres::run_query(config, password, tagged_sql, on_row).await,
        ExportStrategy::Sqlite => sqlite::run_query(select_sql, config, on_row).await,
        ExportStrategy::Duckdb => {
            duckdb::run_query(id, config, select_sql, duck_pool, registry, on_row).await
        }
        ExportStrategy::Oracle => {
            oracle::run_query(config, password, select_sql, registry, on_row).await
        }
        ExportStrategy::SqlServer => {
            sqlserver::run_query(id, config, select_sql, ss_pool, on_row).await
        }
        ExportStrategy::ClickHouse => {
            clickhouse::run_query(config, password, select_sql, on_row).await
        }
        ExportStrategy::Unsupported => Err("此连接类型暂不支持导出操作".into()),
    }
}
