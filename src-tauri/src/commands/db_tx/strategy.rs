use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;

use crate::models::{ConnConfig, ConnType, QueryResult};
use sqlparser::{
    ast::Statement,
    dialect::{Dialect, GenericDialect},
    parser::Parser,
};

use super::super::{
    driver::DriverRegistry, duckdb::DuckConnState, oracle::OracleTxPool, sqlserver::SsEntry,
};

#[path = "duckdb.rs"]
pub(super) mod duckdb;
#[path = "mysql.rs"]
pub(super) mod mysql;
#[path = "oracle.rs"]
pub(super) mod oracle;
#[path = "postgres.rs"]
pub(super) mod postgres;
#[path = "sqlite.rs"]
pub(super) mod sqlite;
#[path = "sqlserver.rs"]
pub(super) mod sqlserver;

pub(super) const CLIENT_TAG: &str = "/* DBTerm */";

const PARSE_ERROR: &str = "无法安全解析手动事务语句，已拒绝执行（原 SQL 未修改）";
const MULTI_STATEMENT_ERROR: &str =
    "事务执行入口仅接受单条语句；请逐条执行，并使用事务按钮或独立 BEGIN/COMMIT/ROLLBACK 控制边界";
const TRANSACTION_BOUNDARY_ERROR: &str =
    "请使用事务按钮或独立 BEGIN/COMMIT/ROLLBACK 控制边界，已拒绝在事务查询内隐式改变状态";
const IMPLICIT_COMMIT_ERROR: &str =
    "当前手动事务仅支持查询与普通增删改；DDL、SET、存储程序及动态命令可能隐式提交，已拒绝执行。请先明确提交或回滚后单独执行原 SQL";

pub(super) fn parse_single_statement(
    sql: &str,
    dialect: &dyn Dialect,
) -> Result<Statement, String> {
    let statements =
        Parser::parse_sql(dialect, sql).map_err(|error| format!("{PARSE_ERROR}: {error}"))?;
    if statements.len() != 1 {
        return Err(MULTI_STATEMENT_ERROR.into());
    }
    Ok(statements
        .into_iter()
        .next()
        .expect("single statement length checked"))
}

pub(super) fn reject_transaction_boundary(statement: &Statement) -> Result<(), String> {
    if matches!(
        statement,
        Statement::StartTransaction { .. }
            | Statement::Commit { .. }
            | Statement::Rollback {
                savepoint: None,
                ..
            }
    ) {
        return Err(TRANSACTION_BOUNDARY_ERROR.into());
    }
    Ok(())
}

pub(super) fn is_query_or_dml(statement: &Statement) -> bool {
    matches!(
        statement,
        Statement::Query(_)
            | Statement::Insert(_)
            | Statement::Update { .. }
            | Statement::Delete(_)
            | Statement::Merge { .. }
    )
}

pub(super) fn reject_implicit_commit_statement(statement: &Statement) -> Result<(), String> {
    if !is_query_or_dml(statement) {
        return Err(IMPLICIT_COMMIT_ERROR.into());
    }
    Ok(())
}

pub(super) fn validate_with_dialect(
    sql: &str,
    dialect: &dyn Dialect,
    reject_implicit_commit: bool,
) -> Result<(), String> {
    let statement = parse_single_statement(sql, dialect)?;
    reject_transaction_boundary(&statement)?;
    if reject_implicit_commit {
        reject_implicit_commit_statement(&statement)?;
    }
    Ok(())
}

pub(super) fn validate_manual_tx_sql(sql: &str, kind: &ConnType) -> Result<(), String> {
    match kind {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
            mysql::validate_manual_tx_sql(sql)
        }
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => {
            postgres::validate_manual_tx_sql(sql)
        }
        ConnType::Sqlite => sqlite::validate_manual_tx_sql(sql),
        ConnType::Duckdb => duckdb::validate_manual_tx_sql(sql),
        ConnType::SqlServer => sqlserver::validate_manual_tx_sql(sql),
        ConnType::Oracle => oracle::validate_manual_tx_sql(sql),
        _ => validate_with_dialect(sql, &GenericDialect {}, false),
    }
}

pub(super) fn tag(sql: &str) -> String {
    format!("{CLIENT_TAG} {sql}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TransactionEngine {
    MySql,
    Postgres,
    Sqlite,
    DuckDb,
    SqlServer,
    Oracle,
}

pub(super) fn transaction_engine(kind: &ConnType) -> Option<TransactionEngine> {
    Some(match kind {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
            TransactionEngine::MySql
        }
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => {
            TransactionEngine::Postgres
        }
        ConnType::Sqlite => TransactionEngine::Sqlite,
        ConnType::Duckdb => TransactionEngine::DuckDb,
        ConnType::SqlServer => TransactionEngine::SqlServer,
        ConnType::Oracle => TransactionEngine::Oracle,
        _ => return None,
    })
}

pub enum TxConn {
    MySql(sqlx::mysql::MySqlConnection),
    Pg(sqlx::postgres::PgConnection),
    Sqlite(sqlx::sqlite::SqliteConnection),
    Duckdb(Arc<AsyncMutex<DuckConnState>>),
    SqlServer(Arc<AsyncMutex<SsEntry>>),
    Oracle(String),
}

pub(super) enum FinishOutcome {
    Finished,
    RolledBack,
}

pub(super) async fn begin(
    id: &str,
    mut config: ConnConfig,
    password: Option<String>,
    database: Option<String>,
    preamble: Vec<String>,
    read_only: bool,
    selected_schema: Option<String>,
    registry: &DriverRegistry,
    oracle_tx_pool: &OracleTxPool,
) -> Result<(TxConn, Option<Arc<crate::db_tunnel::DbTunnel>>), String> {
    match transaction_engine(&config.conn_type).ok_or("此连接类型不支持手动事务")? {
        TransactionEngine::MySql => {
            mysql::begin(
                &mut config,
                password.as_deref(),
                database.as_deref(),
                &preamble,
                read_only,
            )
            .await
        }
        TransactionEngine::Postgres => {
            postgres::begin(
                &config,
                password.as_deref(),
                database.as_deref(),
                &preamble,
                read_only,
            )
            .await
        }
        TransactionEngine::Sqlite => sqlite::begin(&config, &preamble, read_only).await,
        TransactionEngine::DuckDb => {
            duckdb::begin(id, &config, &preamble, selected_schema, registry).await
        }
        TransactionEngine::SqlServer => {
            sqlserver::begin(id, &config, password.as_deref(), &preamble).await
        }
        TransactionEngine::Oracle => {
            oracle::begin(
                id,
                config,
                password,
                &preamble,
                selected_schema,
                registry,
                oracle_tx_pool,
            )
            .await
        }
    }
}

pub(super) fn conn_type(conn: &TxConn) -> ConnType {
    match conn {
        TxConn::MySql(_) => ConnType::Mysql,
        TxConn::Pg(_) => ConnType::Postgres,
        TxConn::Sqlite(_) => ConnType::Sqlite,
        TxConn::Duckdb(_) => ConnType::Duckdb,
        TxConn::SqlServer(_) => ConnType::SqlServer,
        TxConn::Oracle(_) => ConnType::Oracle,
    }
}

pub(super) async fn execute(
    conn: &mut TxConn,
    sql: String,
    oracle_tx_pool: &OracleTxPool,
    mut rows_sink: Option<&mut crate::commands::query::QueryRowSink>,
) -> Result<QueryResult, String> {
    match conn {
        TxConn::MySql(conn) => match rows_sink.as_deref_mut() {
            Some(sink) => mysql::execute_with_sink(conn, &sql, sink).await,
            None => mysql::execute(conn, &sql).await,
        },
        TxConn::Pg(conn) => match rows_sink.as_deref_mut() {
            Some(sink) => postgres::execute_with_sink(conn, &sql, sink).await,
            None => postgres::execute(conn, &sql).await,
        },
        TxConn::Sqlite(conn) => match rows_sink.as_deref_mut() {
            Some(sink) => sqlite::execute_with_sink(conn, &sql, sink).await,
            None => sqlite::execute(conn, &sql).await,
        },
        TxConn::Duckdb(handle) => match rows_sink.as_deref_mut() {
            Some(sink) => duckdb::execute_with_sink(Arc::clone(handle), sql, sink).await,
            None => duckdb::execute(Arc::clone(handle), sql).await,
        },
        TxConn::SqlServer(entry) => match rows_sink.as_deref_mut() {
            Some(sink) => {
                super::super::sqlserver::query_on_entry_with_sink(entry, &sql, sink).await
            }
            None => sqlserver::execute(entry, &sql).await,
        },
        TxConn::Oracle(conn_id) => match rows_sink.as_deref_mut() {
            Some(sink) => oracle::execute_with_sink(conn_id, sql, oracle_tx_pool, sink).await,
            None => oracle::execute(conn_id, sql, oracle_tx_pool).await,
        },
    }
}

pub(super) async fn finish(
    conn: &mut TxConn,
    commit: bool,
    oracle_tx_pool: &OracleTxPool,
) -> Result<FinishOutcome, String> {
    match conn {
        TxConn::MySql(conn) => mysql::finish(conn, commit).await,
        TxConn::Pg(conn) => postgres::finish(conn, commit).await,
        TxConn::Sqlite(conn) => sqlite::finish(conn, commit).await,
        TxConn::Duckdb(handle) => duckdb::finish(Arc::clone(handle), commit).await,
        TxConn::SqlServer(entry) => sqlserver::finish(entry, commit).await,
        TxConn::Oracle(conn_id) => oracle::finish(conn_id, commit, oracle_tx_pool).await,
    }
}

pub(super) async fn rollback_oracle(
    conn_id: &str,
    oracle_tx_pool: &OracleTxPool,
) -> Result<(), String> {
    oracle::rollback(conn_id, oracle_tx_pool).await
}
