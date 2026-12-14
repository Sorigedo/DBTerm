#[cfg(test)]
mod selector_tests {
    use super::{select_import_strategy, ImportStrategy};
    use crate::models::ConnType;

    #[test]
    fn production_selector_preserves_all_connection_routes() {
        let cases = [
            (ConnType::Mysql, ImportStrategy::Mysql),
            (ConnType::Mariadb, ImportStrategy::Mysql),
            (ConnType::Tidb, ImportStrategy::Mysql),
            (ConnType::OceanBase, ImportStrategy::Mysql),
            (ConnType::Postgres, ImportStrategy::Postgres),
            (ConnType::KingBase, ImportStrategy::Postgres),
            (ConnType::OpenGauss, ImportStrategy::Postgres),
            (ConnType::Sqlite, ImportStrategy::Sqlite),
            (ConnType::Duckdb, ImportStrategy::Duckdb),
            (ConnType::Redis, ImportStrategy::Unsupported),
            (ConnType::Mongodb, ImportStrategy::Unsupported),
            (ConnType::SqlServer, ImportStrategy::Unsupported),
            (ConnType::ClickHouse, ImportStrategy::Unsupported),
            (ConnType::Oracle, ImportStrategy::Unsupported),
            (ConnType::Local, ImportStrategy::Unsupported),
            (ConnType::Ssh, ImportStrategy::Unsupported),
        ];

        for (conn_type, expected) in cases {
            assert_eq!(
                select_import_strategy(&conn_type),
                expected,
                "{conn_type:?}"
            );
        }
    }

    #[test]
    fn stop_mode_uses_transactional_writers_only_for_supported_engines() {
        for conn_type in [
            ConnType::Mysql,
            ConnType::Mariadb,
            ConnType::Tidb,
            ConnType::OceanBase,
            ConnType::Postgres,
            ConnType::KingBase,
            ConnType::OpenGauss,
            ConnType::Sqlite,
        ] {
            assert!(
                select_import_strategy(&conn_type).transactional_stop(),
                "{conn_type:?}"
            );
        }
        for conn_type in [
            ConnType::Duckdb,
            ConnType::Redis,
            ConnType::Mongodb,
            ConnType::SqlServer,
            ConnType::ClickHouse,
            ConnType::Oracle,
            ConnType::Local,
            ConnType::Ssh,
        ] {
            assert!(
                !select_import_strategy(&conn_type).transactional_stop(),
                "{conn_type:?}"
            );
        }
    }
}
use crate::models::ConnType;

mod duckdb;
mod mysql;
mod postgres;
mod sqlite;
pub use duckdb::{duck_import_file, duck_import_rows};
pub use mysql::mysql_import_rows;
pub use postgres::pg_import_rows;
pub use sqlite::sqlite_import_rows;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImportStrategy {
    Mysql,
    Postgres,
    Sqlite,
    Duckdb,
    Unsupported,
}

impl ImportStrategy {
    pub(super) fn transactional_stop(self) -> bool {
        matches!(self, Self::Mysql | Self::Postgres | Self::Sqlite)
    }
}

pub(super) fn select_import_strategy(conn_type: &ConnType) -> ImportStrategy {
    match conn_type {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
            ImportStrategy::Mysql
        }
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => ImportStrategy::Postgres,
        ConnType::Sqlite => ImportStrategy::Sqlite,
        ConnType::Duckdb => ImportStrategy::Duckdb,
        ConnType::Redis
        | ConnType::Mongodb
        | ConnType::SqlServer
        | ConnType::ClickHouse
        | ConnType::Oracle
        | ConnType::Local
        | ConnType::Ssh => ImportStrategy::Unsupported,
    }
}

pub async fn import_rows_stop(
    config: &super::super::ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
) -> Result<super::super::ImportResult, String> {
    let inserted = match select_import_strategy(&config.conn_type) {
        ImportStrategy::Mysql => {
            super::super::mysql_insert_rows(config, password, schema, table, columns, rows).await?
        }
        ImportStrategy::Postgres => {
            super::super::pg_insert_rows(config, password, schema, table, columns, rows).await?
        }
        ImportStrategy::Sqlite => {
            super::super::sqlite_insert_rows_impl(config, schema, table, columns, rows).await?
        }
        ImportStrategy::Duckdb | ImportStrategy::Unsupported => {
            return Err("此连接类型不支持此事务导入路径".into());
        }
    };
    Ok(super::super::ImportResult {
        inserted,
        skipped: 0,
        errors: Vec::new(),
    })
}
