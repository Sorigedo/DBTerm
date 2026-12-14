mod clickhouse;
mod postgres;
mod sqlite;
mod sqlserver;

use super::super::ExportStrategy;
use crate::{commands::sqlserver::SsPool, models::ConnConfig};

pub async fn discover(
    strategy: ExportStrategy,
    id: &str,
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    ss_pool: &SsPool,
) -> Result<Vec<String>, String> {
    match strategy {
        ExportStrategy::Postgres => postgres::discover(config, password, schema, table).await,
        ExportStrategy::Sqlite => sqlite::discover(config, table).await,
        ExportStrategy::SqlServer => sqlserver::discover(id, config, schema, table, ss_pool).await,
        ExportStrategy::ClickHouse => clickhouse::discover(config, password, schema, table).await,
        ExportStrategy::Duckdb | ExportStrategy::Oracle => {
            Err("此驱动尚无无损 SQL 值编码器；请使用 CSV/JSON 导出或数据库原生备份工具".into())
        }
        ExportStrategy::Mysql | ExportStrategy::Unsupported => {
            Err("此连接类型暂不支持导出操作".into())
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn column_discovery_sql_is_engine_specific_and_byte_exact() {
        assert_eq!(
            super::postgres::query().as_bytes(),
            b"SELECT column_name FROM information_schema.columns WHERE table_schema=$1 AND table_name=$2 AND is_generated='NEVER' ORDER BY ordinal_position"
        );
        assert_eq!(
            super::sqlite::query().as_bytes(),
            b"SELECT name FROM pragma_table_xinfo(?) WHERE hidden=0 ORDER BY cid"
        );
        assert_eq!(
            super::sqlserver::query("sales]db", "odd'table").as_bytes(),
            b"USE [sales]]db]; SELECT name FROM sys.columns WHERE object_id=OBJECT_ID(N'[dbo].[odd''table]') AND is_computed=0 AND generated_always_type=0 AND system_type_id<>189 ORDER BY column_id"
        );
        assert_eq!(
            super::clickhouse::query("sales", "odd`table").as_bytes(),
            b"SELECT name FROM system.columns WHERE database=unhex('73616c6573') AND table=unhex('6f6464607461626c65') AND default_kind NOT IN ('ALIAS','MATERIALIZED') ORDER BY position"
        );
    }
}
