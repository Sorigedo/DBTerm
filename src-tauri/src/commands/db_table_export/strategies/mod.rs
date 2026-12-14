use super::ExportStrategy;

mod clickhouse;
mod columns;
mod duckdb;
mod mysql;
mod oracle;
pub(super) mod postgres;
mod query;
pub(super) mod sqlite;
mod sqlserver;

pub(super) use columns::discover as discover_columns;
pub(super) use mysql::{
    open_export_session as open_mysql_export_session,
    prepare_sql_export as prepare_mysql_sql_export, read_create_table as mysql_read_create_table,
    session_header as mysql_session_header, sql_footer as mysql_sql_footer,
    sql_header as mysql_sql_header, table_ddl_section as mysql_table_ddl_section,
};

pub(super) fn build_table_reference(
    strategy: ExportStrategy,
    schema: &str,
    table: &str,
) -> (String, String, String) {
    match strategy {
        ExportStrategy::Mysql => mysql::build_table_reference(schema, table),
        ExportStrategy::Postgres => postgres::build_table_reference(schema, table),
        ExportStrategy::Sqlite => sqlite::build_table_reference(schema, table),
        ExportStrategy::Duckdb => duckdb::build_table_reference(schema, table),
        ExportStrategy::Oracle => oracle::build_table_reference(schema, table),
        ExportStrategy::SqlServer => sqlserver::build_table_reference(schema, table),
        ExportStrategy::ClickHouse => clickhouse::build_table_reference(schema, table),
        ExportStrategy::Unsupported => (schema.to_string(), table.to_string(), String::new()),
    }
}

pub(super) fn quote_identifier(strategy: ExportStrategy, name: &str) -> String {
    match strategy {
        ExportStrategy::Mysql => mysql::quote_identifier(name),
        ExportStrategy::Postgres => postgres::quote_identifier(name),
        ExportStrategy::Sqlite => sqlite::quote_identifier(name),
        ExportStrategy::Duckdb => duckdb::quote_identifier(name),
        ExportStrategy::Oracle => oracle::quote_identifier(name),
        ExportStrategy::SqlServer => sqlserver::quote_identifier(name),
        ExportStrategy::ClickHouse => clickhouse::quote_identifier(name),
        ExportStrategy::Unsupported => String::new(),
    }
}

pub(super) fn transaction_begin(strategy: ExportStrategy) -> &'static str {
    match strategy {
        ExportStrategy::Mysql => mysql::transaction_begin(),
        ExportStrategy::Postgres => postgres::transaction_begin(),
        ExportStrategy::Sqlite => sqlite::transaction_begin(),
        ExportStrategy::Duckdb => duckdb::transaction_begin(),
        ExportStrategy::Oracle => oracle::transaction_begin(),
        ExportStrategy::SqlServer => sqlserver::transaction_begin(),
        ExportStrategy::ClickHouse => clickhouse::transaction_begin(),
        ExportStrategy::Unsupported => "",
    }
}

pub(super) fn transaction_commit(strategy: ExportStrategy) -> Option<&'static str> {
    match strategy {
        ExportStrategy::Mysql => mysql::transaction_commit(),
        ExportStrategy::Postgres => postgres::transaction_commit(),
        ExportStrategy::Sqlite => sqlite::transaction_commit(),
        ExportStrategy::Duckdb => duckdb::transaction_commit(),
        ExportStrategy::Oracle => oracle::transaction_commit(),
        ExportStrategy::SqlServer => sqlserver::transaction_commit(),
        ExportStrategy::ClickHouse => clickhouse::transaction_commit(),
        ExportStrategy::Unsupported => None,
    }
}

pub(super) fn sql_value(strategy: ExportStrategy, value: &Option<String>) -> Option<String> {
    match strategy {
        ExportStrategy::Mysql => mysql::sql_value(value),
        ExportStrategy::Postgres => Some(postgres::sql_value(value)),
        ExportStrategy::Sqlite => Some(sqlite::sql_value(value)),
        ExportStrategy::Duckdb => Some(duckdb::sql_value(value)),
        ExportStrategy::Oracle => Some(oracle::sql_value(value)),
        ExportStrategy::SqlServer => Some(sqlserver::sql_value(value)),
        ExportStrategy::ClickHouse => Some(clickhouse::sql_value(value)),
        ExportStrategy::Unsupported => None,
    }
}

pub(super) fn quote_sql_value(value: &Option<String>) -> String {
    match value {
        None => "NULL".to_string(),
        Some(text) => {
            if text.starts_with("0x")
                && text.len() > 2
                && text[2..].chars().all(|c| c.is_ascii_hexdigit())
            {
                text.clone()
            } else {
                format!("'{}'", text.replace('\'', "''"))
            }
        }
    }
}

pub(super) use query::run_query;

#[cfg(test)]
mod tests {
    use super::{build_table_reference, quote_identifier, sql_value};
    use crate::commands::db_extra::db_table_export::ExportStrategy as Strategy;

    #[test]
    fn engine_identifier_quoting_is_byte_exact() {
        let cases = [
            (Strategy::Mysql, "a`中", "`a``中`"),
            (Strategy::Postgres, "a\"中", "\"a\"\"中\""),
            (Strategy::Sqlite, "a\"中", "\"a\"\"中\""),
            (Strategy::Duckdb, "a\"中", "\"a\"\"中\""),
            (Strategy::Oracle, "a\"中", "\"a\"\"中\""),
            (Strategy::SqlServer, "a]中", "[a]]中]"),
            (Strategy::ClickHouse, "a`中", "`a``中`"),
        ];

        for (strategy, input, expected) in cases {
            assert_eq!(
                quote_identifier(strategy, input).as_bytes(),
                expected.as_bytes()
            );
        }
    }

    #[test]
    fn sql_value_encoding_preserves_null_empty_quotes_and_numeric_text() {
        let cases = [
            (None, "NULL"),
            (Some(String::new()), "''"),
            (Some("quote'\\中文".into()), "'quote''\\中文'"),
            (Some("001".into()), "'001'"),
            (Some("1e3".into()), "'1e3'"),
            (Some("0x00ff".into()), "0x00ff"),
        ];

        for strategy in [
            Strategy::Postgres,
            Strategy::Sqlite,
            Strategy::Duckdb,
            Strategy::Oracle,
            Strategy::SqlServer,
            Strategy::ClickHouse,
        ] {
            for (input, expected) in cases.clone() {
                assert_eq!(
                    sql_value(strategy, &input).unwrap().as_bytes(),
                    expected.as_bytes(),
                    "{strategy:?}"
                );
            }
        }
        assert_eq!(sql_value(Strategy::Mysql, &Some("x".into())), None);
    }

    #[test]
    fn table_reference_preserves_engine_specific_names() {
        let cases = [
            (
                Strategy::Mysql,
                "sales",
                "odd`name",
                "sales",
                "odd`name",
                "`sales`.`odd``name`",
            ),
            (
                Strategy::Postgres,
                "",
                "items",
                "public",
                "items",
                "\"public\".\"items\"",
            ),
            (
                Strategy::Duckdb,
                "analytics",
                "items",
                "analytics",
                "items",
                "\"analytics\".\"items\"",
            ),
            (Strategy::Sqlite, "main", "items", "", "items", "\"items\""),
            (
                Strategy::Oracle,
                "sales",
                "item",
                "SALES",
                "ITEM",
                "\"SALES\".\"ITEM\"",
            ),
            (
                Strategy::SqlServer,
                "sales",
                "odd]name",
                "sales",
                "odd]name",
                "[sales].dbo.[odd]]name]",
            ),
            (
                Strategy::ClickHouse,
                "sales",
                "odd`name",
                "sales",
                "odd`name",
                "`sales`.`odd``name`",
            ),
        ];

        for (strategy, schema, table, expected_schema, expected_table, expected_ref) in cases {
            let (actual_schema, actual_table, actual_ref) =
                build_table_reference(strategy, schema, table);
            assert_eq!(actual_schema, expected_schema, "{strategy:?} schema");
            assert_eq!(actual_table, expected_table, "{strategy:?} table");
            assert_eq!(actual_ref, expected_ref, "{strategy:?} reference");
        }
    }

    #[test]
    fn sql_transaction_boundaries_match_each_engine() {
        let cases = [
            (Strategy::Mysql, "BEGIN;\n", Some("COMMIT;\n")),
            (Strategy::Postgres, "BEGIN;\n", Some("COMMIT;\n")),
            (Strategy::Sqlite, "BEGIN;\n", Some("COMMIT;\n")),
            (Strategy::Duckdb, "BEGIN;\n", Some("COMMIT;\n")),
            (Strategy::Oracle, "", None),
            (
                Strategy::SqlServer,
                "BEGIN TRANSACTION;\n",
                Some("COMMIT;\n"),
            ),
            (Strategy::ClickHouse, "BEGIN;\n", Some("COMMIT;\n")),
            (Strategy::Unsupported, "", None),
        ];

        for (strategy, begin, commit) in cases {
            assert_eq!(
                super::transaction_begin(strategy).as_bytes(),
                begin.as_bytes()
            );
            assert_eq!(super::transaction_commit(strategy), commit, "{strategy:?}");
        }
    }
}
