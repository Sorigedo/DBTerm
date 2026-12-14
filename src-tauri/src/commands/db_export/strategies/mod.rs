use crate::models::ConnType;

pub(super) mod clickhouse;
pub(super) mod connections;
pub(super) mod duckdb;
mod mysql;
pub(super) mod oracle;
mod postgres;
mod sqlite;
pub(super) mod sqlserver;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExportStrategy {
    Mysql,
    Postgres,
    Sqlite,
    SqlServer,
    ClickHouse,
    Duckdb,
    Oracle,
    Unsupported,
}

fn quote_double_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn quote_backtick_identifier(identifier: &str) -> String {
    format!("`{}`", identifier.replace('`', "``"))
}

impl ExportStrategy {
    pub(super) fn for_conn_type(conn_type: &ConnType) -> Self {
        if mysql::supports(conn_type) {
            Self::Mysql
        } else if postgres::supports(conn_type) {
            Self::Postgres
        } else if sqlite::supports(conn_type) {
            Self::Sqlite
        } else if sqlserver::supports(conn_type) {
            Self::SqlServer
        } else if clickhouse::supports(conn_type) {
            Self::ClickHouse
        } else if duckdb::supports(conn_type) {
            Self::Duckdb
        } else if oracle::supports(conn_type) {
            Self::Oracle
        } else {
            Self::Unsupported
        }
    }

    pub(super) fn for_format(conn_type: &ConnType, format: &str) -> Self {
        if format == "parquet" {
            Self::Unsupported
        } else {
            Self::for_conn_type(conn_type)
        }
    }

    pub(super) fn identifier_quote(self) -> super::IdentQuote {
        use super::IdentQuote;
        match self {
            Self::Mysql => IdentQuote::new(mysql::quote_identifier, true),
            Self::ClickHouse => IdentQuote::new(clickhouse::quote_identifier, true),
            Self::SqlServer => IdentQuote::new(sqlserver::quote_identifier, true),
            Self::Postgres | Self::Sqlite | Self::Duckdb | Self::Oracle | Self::Unsupported => {
                IdentQuote::new(quote_double_identifier, false)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ExportStrategy as Strategy;
    use crate::models::ConnType;

    #[test]
    fn identifier_quotes_match_each_export_strategy_and_escape_delimiters() {
        let cases = [
            (ConnType::Mysql, "`na``me]`"),
            (ConnType::Mariadb, "`na``me]`"),
            (ConnType::Tidb, "`na``me]`"),
            (ConnType::OceanBase, "`na``me]`"),
            (ConnType::ClickHouse, "`na``me]`"),
            (ConnType::SqlServer, "[na`me]]]"),
            (ConnType::Postgres, "\"na`me]\""),
            (ConnType::Sqlite, "\"na`me]\""),
        ];

        for (conn_type, expected) in cases {
            let quote = Strategy::for_conn_type(&conn_type).identifier_quote();
            assert_eq!(quote.quote("na`me]"), expected, "{conn_type:?}");
        }

        assert!(Strategy::for_conn_type(&ConnType::SqlServer)
            .identifier_quote()
            .folds_ascii_case());
        assert!(Strategy::for_conn_type(&ConnType::Mysql)
            .identifier_quote()
            .folds_ascii_case());
        assert!(Strategy::for_conn_type(&ConnType::ClickHouse)
            .identifier_quote()
            .folds_ascii_case());
        assert!(!Strategy::for_conn_type(&ConnType::Postgres)
            .identifier_quote()
            .folds_ascii_case());
    }

    #[test]
    fn connection_type_support_matrix_matches_export_backends() {
        let cases = [
            (ConnType::Mysql, Strategy::Mysql),
            (ConnType::Mariadb, Strategy::Mysql),
            (ConnType::Tidb, Strategy::Mysql),
            (ConnType::OceanBase, Strategy::Mysql),
            (ConnType::Postgres, Strategy::Postgres),
            (ConnType::KingBase, Strategy::Postgres),
            (ConnType::OpenGauss, Strategy::Postgres),
            (ConnType::Sqlite, Strategy::Sqlite),
            (ConnType::SqlServer, Strategy::SqlServer),
            (ConnType::ClickHouse, Strategy::ClickHouse),
            (ConnType::Duckdb, Strategy::Duckdb),
            (ConnType::Oracle, Strategy::Oracle),
            (ConnType::Redis, Strategy::Unsupported),
            (ConnType::Mongodb, Strategy::Unsupported),
            (ConnType::Local, Strategy::Unsupported),
            (ConnType::Ssh, Strategy::Unsupported),
        ];

        for (conn_type, expected) in cases {
            assert_eq!(
                Strategy::for_conn_type(&conn_type),
                expected,
                "{conn_type:?}"
            );
        }
    }

    #[test]
    fn text_and_xlsx_routes_share_the_same_connection_strategy() {
        for conn_type in [
            ConnType::Mysql,
            ConnType::Mariadb,
            ConnType::Tidb,
            ConnType::OceanBase,
            ConnType::Postgres,
            ConnType::KingBase,
            ConnType::OpenGauss,
            ConnType::Sqlite,
            ConnType::SqlServer,
            ConnType::ClickHouse,
            ConnType::Duckdb,
            ConnType::Oracle,
            ConnType::Redis,
            ConnType::Mongodb,
            ConnType::Local,
            ConnType::Ssh,
        ] {
            let strategy = Strategy::for_conn_type(&conn_type);
            let text_route = Strategy::for_format(&conn_type, "csv");
            let xlsx_route = Strategy::for_format(&conn_type, "xlsx");
            assert_eq!(text_route, strategy, "text route for {conn_type:?}");
            assert_eq!(xlsx_route, strategy, "XLSX route for {conn_type:?}");
            assert_eq!(
                Strategy::for_format(&conn_type, "parquet"),
                Strategy::Unsupported,
                "parquet rejection for {conn_type:?}"
            );
        }
    }
}
