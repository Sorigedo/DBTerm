use super::{route, Command, ConnType, Engine};

#[test]
fn routes_each_metadata_command_for_every_conn_type() {
    use Engine::{ClickHouse, Duckdb, Mysql, Oracle, Postgres, SqlServer, Sqlite};

    let commands = [
        Command::DataDictionary,
        Command::InstanceMetrics,
        Command::ErData,
        Command::FulltextSearch,
    ];
    let cases = [
        (ConnType::Local, [None; 4]),
        (ConnType::Ssh, [None; 4]),
        (ConnType::Mysql, [Some(Mysql); 4]),
        (ConnType::Postgres, [Some(Postgres); 4]),
        (ConnType::Sqlite, [Some(Sqlite), None, Some(Sqlite), None]),
        (ConnType::Redis, [None; 4]),
        (ConnType::Tidb, [Some(Mysql); 4]),
        (ConnType::OceanBase, [Some(Mysql); 4]),
        (ConnType::Mariadb, [Some(Mysql); 4]),
        (ConnType::KingBase, [Some(Postgres); 4]),
        (ConnType::OpenGauss, [Some(Postgres); 4]),
        (
            ConnType::ClickHouse,
            [Some(ClickHouse), None, Some(ClickHouse), None],
        ),
        (ConnType::Mongodb, [None; 4]),
        (ConnType::Duckdb, [Some(Duckdb), None, Some(Duckdb), None]),
        (
            ConnType::SqlServer,
            [Some(SqlServer), None, Some(SqlServer), None],
        ),
        (ConnType::Oracle, [Some(Oracle), None, Some(Oracle), None]),
    ];
    for (conn_type, expected) in cases {
        for (command, engine) in commands.into_iter().zip(expected) {
            assert_eq!(
                route(command, &conn_type),
                engine,
                "{command:?} on {conn_type:?}"
            );
        }
    }
}
