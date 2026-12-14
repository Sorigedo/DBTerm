use crate::models::ConnType;

mod export;
mod strategies;
pub(super) use export::db_export_table_impl;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExportStrategy {
    Mysql,
    Postgres,
    Sqlite,
    Duckdb,
    Oracle,
    SqlServer,
    ClickHouse,
    Unsupported,
}

impl ExportStrategy {
    fn for_conn_type(conn_type: &ConnType) -> Self {
        match conn_type {
            ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
                Self::Mysql
            }
            ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => Self::Postgres,
            ConnType::Sqlite => Self::Sqlite,
            ConnType::Duckdb => Self::Duckdb,
            ConnType::Oracle => Self::Oracle,
            ConnType::SqlServer => Self::SqlServer,
            ConnType::ClickHouse => Self::ClickHouse,
            ConnType::Redis | ConnType::Mongodb | ConnType::Local | ConnType::Ssh => {
                Self::Unsupported
            }
        }
    }

    fn for_format(conn_type: &ConnType, format: &str) -> Self {
        if format == "xlsx" && Self::for_conn_type(conn_type) == Self::Unsupported {
            Self::Unsupported
        } else {
            Self::for_conn_type(conn_type)
        }
    }
}

#[cfg(test)]
mod selector_tests {
    use super::ExportStrategy;
    use crate::models::ConnType;

    #[test]
    fn production_selector_covers_all_connection_types() {
        let cases = [
            (ConnType::Mysql, ExportStrategy::Mysql),
            (ConnType::Mariadb, ExportStrategy::Mysql),
            (ConnType::Tidb, ExportStrategy::Mysql),
            (ConnType::OceanBase, ExportStrategy::Mysql),
            (ConnType::Postgres, ExportStrategy::Postgres),
            (ConnType::KingBase, ExportStrategy::Postgres),
            (ConnType::OpenGauss, ExportStrategy::Postgres),
            (ConnType::Sqlite, ExportStrategy::Sqlite),
            (ConnType::Duckdb, ExportStrategy::Duckdb),
            (ConnType::Oracle, ExportStrategy::Oracle),
            (ConnType::SqlServer, ExportStrategy::SqlServer),
            (ConnType::ClickHouse, ExportStrategy::ClickHouse),
            (ConnType::Redis, ExportStrategy::Unsupported),
            (ConnType::Mongodb, ExportStrategy::Unsupported),
            (ConnType::Local, ExportStrategy::Unsupported),
            (ConnType::Ssh, ExportStrategy::Unsupported),
        ];

        for (conn_type, expected) in cases {
            assert_eq!(
                ExportStrategy::for_conn_type(&conn_type),
                expected,
                "{conn_type:?}"
            );
        }
    }

    #[test]
    fn format_selector_preserves_supported_and_unsupported_routes() {
        let cases = [
            (ConnType::Mysql, ExportStrategy::Mysql),
            (ConnType::Mariadb, ExportStrategy::Mysql),
            (ConnType::Tidb, ExportStrategy::Mysql),
            (ConnType::OceanBase, ExportStrategy::Mysql),
            (ConnType::Postgres, ExportStrategy::Postgres),
            (ConnType::KingBase, ExportStrategy::Postgres),
            (ConnType::OpenGauss, ExportStrategy::Postgres),
            (ConnType::Sqlite, ExportStrategy::Sqlite),
            (ConnType::Duckdb, ExportStrategy::Duckdb),
            (ConnType::Oracle, ExportStrategy::Oracle),
            (ConnType::SqlServer, ExportStrategy::SqlServer),
            (ConnType::ClickHouse, ExportStrategy::ClickHouse),
            (ConnType::Redis, ExportStrategy::Unsupported),
            (ConnType::Mongodb, ExportStrategy::Unsupported),
            (ConnType::Local, ExportStrategy::Unsupported),
            (ConnType::Ssh, ExportStrategy::Unsupported),
        ];

        for (conn_type, expected) in cases {
            for format in ["xlsx", "sql", "csv"] {
                assert_eq!(
                    ExportStrategy::for_format(&conn_type, format),
                    expected,
                    "{conn_type:?} {format}"
                );
            }
        }
    }
}
