use crate::models::ConnType;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TableEngine {
    Mysql,
    Postgres,
    Sqlite,
    Oracle,
    Duckdb,
    SqlServer,
    ClickHouse,
    Other,
}

mod insert;
pub use insert::insert_rows;
#[cfg(test)]
pub use insert::{duck_insert_rows_impl, ss_insert_rows_impl};
pub use insert::{
    execute_ss_batch_statement, mysql_insert_rows, pg_insert_rows, run_atomic_native_batch,
    run_atomic_ss_batch, sqlite_insert_rows_impl, validate_native_insert_rows,
};
mod delete;
pub use delete::delete_rows;
#[cfg(test)]
pub(super) use delete::delete_rows_with_config;
pub(crate) use delete::DeleteBaseline;
mod ddl;
#[cfg(test)]
pub use ddl::sqlite_exec_ddl;
pub use ddl::{drop_table_impl, rename_table_impl, truncate_table_impl};
mod copy;
pub use copy::copy_table_impl;
#[cfg(test)]
pub use copy::mysql_copy_table_atomic;

#[derive(Clone, Copy)]
pub(super) enum TableOperation {
    Insert,
    DraftInsert,
    Delete,
    Truncate,
    Drop,
    Rename,
    Copy,
}

pub(super) fn engine_for(kind: &ConnType) -> TableEngine {
    use TableEngine::*;
    match kind {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => Mysql,
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => Postgres,
        ConnType::Sqlite => Sqlite,
        ConnType::Oracle => Oracle,
        ConnType::Duckdb => Duckdb,
        ConnType::SqlServer => SqlServer,
        ConnType::ClickHouse => ClickHouse,
        ConnType::Redis | ConnType::Mongodb | ConnType::Ssh | ConnType::Local => Other,
    }
}

pub(super) fn supports(engine: TableEngine, operation: TableOperation) -> bool {
    use TableEngine::*;
    use TableOperation::*;
    match operation {
        Insert | DraftInsert | Delete => {
            matches!(
                engine,
                Mysql | Postgres | Sqlite | Oracle | Duckdb | SqlServer
            )
        }
        Truncate | Drop | Rename => {
            matches!(
                engine,
                Mysql | Postgres | Sqlite | Oracle | Duckdb | SqlServer | ClickHouse
            )
        }
        Copy => engine == Mysql,
    }
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod routing_tests;
