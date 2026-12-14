pub(in crate::commands::db_extra) fn where_clause(
    conn_type: &crate::models::ConnType,
    pk_col: &str,
    last_value: &str,
) -> Option<String> {
    if last_value.is_empty() {
        return None;
    }
    let strategy = super::migration_source_strategy(conn_type);
    let identifier = match strategy {
        super::MigrationDbStrategy::Mysql
        | super::MigrationDbStrategy::MariaDb
        | super::MigrationDbStrategy::TiDb
        | super::MigrationDbStrategy::OceanBase => super::super::q_mysql(pk_col),
        super::MigrationDbStrategy::Postgres
        | super::MigrationDbStrategy::KingBase
        | super::MigrationDbStrategy::OpenGauss
        | super::MigrationDbStrategy::Sqlite
        | super::MigrationDbStrategy::Duckdb
        | super::MigrationDbStrategy::Oracle => super::super::q_dq(pk_col),
        super::MigrationDbStrategy::SqlServer => {
            format!("[{}]", pk_col.replace(']', "]]"))
        }
        super::MigrationDbStrategy::ClickHouse => {
            format!("`{}`", pk_col.replace('`', "``"))
        }
        super::MigrationDbStrategy::Unsupported => return None,
    };
    let literal = match strategy {
        super::MigrationDbStrategy::Mysql
        | super::MigrationDbStrategy::MariaDb
        | super::MigrationDbStrategy::TiDb
        | super::MigrationDbStrategy::OceanBase => {
            format!("CAST(X'{}' AS CHAR)", hex::encode(last_value.as_bytes()))
        }
        super::MigrationDbStrategy::SqlServer => {
            format!("N'{}'", last_value.replace('\'', "''"))
        }
        _ => format!("'{}'", last_value.replace('\'', "''")),
    };
    Some(format!("{identifier} > {literal}"))
}

#[cfg(test)]
mod tests {
    use crate::models::ConnType;

    #[test]
    fn incremental_predicate_preserves_mysql_bytes_and_uses_source_dialects() {
        for conn_type in [
            ConnType::Mysql,
            ConnType::Mariadb,
            ConnType::Tidb,
            ConnType::OceanBase,
        ] {
            assert_eq!(
                super::where_clause(&conn_type, "id", "123"),
                Some("`id` > CAST(X'313233' AS CHAR)".into()),
                "MySQL predicate parity for {conn_type:?}"
            );
        }
        for conn_type in [
            ConnType::Postgres,
            ConnType::KingBase,
            ConnType::OpenGauss,
            ConnType::Sqlite,
            ConnType::Duckdb,
            ConnType::Oracle,
        ] {
            assert_eq!(
                super::where_clause(&conn_type, "id", "123"),
                Some("\"id\" > '123'".into()),
                "ANSI predicate for {conn_type:?}"
            );
        }
        assert_eq!(
            super::where_clause(&ConnType::SqlServer, "id]x", "O'Brien"),
            Some("[id]]x] > N'O''Brien'".into())
        );
        assert_eq!(
            super::where_clause(&ConnType::ClickHouse, "id`x", "O'Brien"),
            Some("`id``x` > 'O''Brien'".into())
        );
        assert_eq!(
            super::where_clause(&ConnType::Postgres, "id", "O'Brien"),
            Some("\"id\" > 'O''Brien'".into())
        );
    }

    #[test]
    fn empty_incremental_checkpoint_keeps_the_unfiltered_behavior() {
        assert_eq!(super::where_clause(&ConnType::Mysql, "id", ""), None);
        assert_eq!(super::where_clause(&ConnType::Postgres, "id", ""), None);
    }

    #[test]
    fn unsupported_incremental_source_keeps_the_existing_rejection_route() {
        assert_eq!(super::where_clause(&ConnType::Redis, "id", "1"), None);
        assert_eq!(super::where_clause(&ConnType::Mongodb, "id", "1"), None);
    }
}
