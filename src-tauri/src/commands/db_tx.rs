// db_tx.rs — 持久事务支持
//
// 每个连接 ID 最多持有一个活跃事务连接。
// 所有事务期间的查询都通过持久连接执行，而非新建连接。
// 专用连接关闭会由数据库终止未提交事务；关闭并不等同于收到回滚确认。
//
// 与 SSH 侧完全无关，只操作 DB 连接。

use super::driver::DriverRegistry;
use super::oracle::OracleTxPool;
use crate::{
    models::{ConnConfig, ConnType, QueryResult},
    storage::StorageState,
    tracing_utils::Timer,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tauri::{ipc::Channel, State};
use tokio::sync::Mutex as AsyncMutex;
use tracing::{info, instrument};
mod strategy;
use strategy::FinishOutcome;
pub use strategy::TxConn;

// ── 事务连接类型 ─────────────────────────────────────────────────────────────

#[allow(dead_code)]
pub struct ActiveTx {
    pub conn: TxConn,
    pub started_at: Instant,
    /// 最近一次执行语句的时刻：僵尸回收按「空闲时长」判定，避免误杀活跃的长事务。
    pub last_used: Instant,
    /// 事务级只读：连接标记只读时，BEGIN 用 READ ONLY 起，并在 exec 处拦截写语句（双保险）。
    pub read_only: bool,
    /// Retain the exact tunnel even if its shared cache entry is invalidated.
    pub _tunnel_guard: Option<Arc<crate::db_tunnel::DbTunnel>>,
}

/// 全局事务状态：每个 DB 连接 ID 最多一个活跃事务。
/// 两级锁：外层 map 锁只在「取出/插入/移除 per-连接锁」时瞬时持有；
/// DB 查询 / COMMIT / ROLLBACK 的 await 只持有内层 per-连接锁。
/// 这样连接 A 的事务语句在 DB 层阻塞（等行锁）时，不会占住全局锁把连接 B 的
/// commit/rollback 也挡住——避免「A 等 B 的行锁、B 等 A 的应用锁」式应用级死锁。
pub type TxState = Arc<AsyncMutex<HashMap<String, Arc<AsyncMutex<ActiveTx>>>>>;

fn transaction_gate(id: &str) -> Arc<AsyncMutex<()>> {
    static GATES: std::sync::OnceLock<
        std::sync::Mutex<HashMap<String, std::sync::Weak<AsyncMutex<()>>>>,
    > = std::sync::OnceLock::new();
    let mut gates = GATES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    gates.retain(|_, gate| gate.strong_count() > 0);
    if let Some(gate) = gates.get(id).and_then(|gate| gate.upgrade()) {
        return gate;
    }
    let gate = Arc::new(AsyncMutex::new(()));
    gates.insert(id.into(), Arc::downgrade(&gate));
    gate
}

async fn ensure_current_transaction(
    state: &TxState,
    id: &str,
    expected: &Arc<AsyncMutex<ActiveTx>>,
) -> Result<(), String> {
    if state
        .lock()
        .await
        .get(id)
        .is_some_and(|current| Arc::ptr_eq(current, expected))
    {
        Ok(())
    } else {
        Err("原事务已结束或已更换，已拒绝执行排队的旧操作".into())
    }
}

// ── 辅助 ─────────────────────────────────────────────────────────────────────

async fn load_conn(
    id: &str,
    storage: &State<'_, StorageState>,
) -> Result<(ConnConfig, Option<String>), String> {
    let cfg = storage.lock().unwrap().load()?;
    let config = cfg
        .into_iter()
        .find(|c| c.id == id)
        .ok_or_else(|| format!("连接不存在: {id}"))?;
    let password = crate::keychain::get_password(id)?;
    Ok((config, password))
}

/// Classify only. Execute the original text, never a reserialized AST.
fn validate_manual_tx_sql(sql: &str, kind: &ConnType) -> Result<(), String> {
    strategy::validate_manual_tx_sql(sql, kind)
}

#[cfg(test)]
use strategy::FinishOutcome as PgFinishOutcome;

#[cfg(test)]
async fn run_on_pg(
    conn: &mut sqlx::postgres::PgConnection,
    sql: &str,
) -> Result<QueryResult, String> {
    strategy::postgres::execute(conn, sql).await
}

#[cfg(test)]
async fn finish_pg_transaction(
    conn: &mut sqlx::postgres::PgConnection,
    commit: bool,
) -> Result<PgFinishOutcome, String> {
    strategy::postgres::finish(conn, commit).await
}

// ── Tauri 命令 ────────────────────────────────────────────────────────────────

/// 开始事务：建立持久连接并执行 BEGIN
#[tauri::command]
#[instrument(skip(storage, tx_state, oracle_tx_pool, registry), fields(conn_id = %id))]
pub async fn db_begin_tx(
    id: String,
    database: Option<String>,
    preamble: Option<Vec<String>>,
    storage: State<'_, StorageState>,
    tx_state: State<'_, TxState>,
    oracle_tx_pool: State<'_, OracleTxPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<(), String> {
    let _timer = Timer::new("db_begin_tx");
    info!("Starting transaction");
    let gate = transaction_gate(&id);
    let _operation_guard = gate.lock().await;
    // 检查是否已有活跃事务
    {
        let guard = tx_state.lock().await;
        if guard.contains_key(&id) {
            return Err("此连接已有活跃事务，请先提交或回滚".to_string());
        }
    }

    let (mut config, password) = load_conn(&id, &storage).await?;
    let selected_schema =
        super::query::apply_selected_query_target(&mut config, database.as_deref())?;
    let preamble = preamble.unwrap_or_default();
    // 只读连接：事务整体以 READ ONLY 起，写操作由引擎直接拒绝（最强保证）
    let read_only = config.read_only == Some(true);
    let (conn, tunnel_guard) = strategy::begin(
        &id,
        config,
        password,
        database,
        preamble,
        read_only,
        selected_schema,
        &registry,
        &oracle_tx_pool,
    )
    .await?;

    // 二次检查：并发 begin 时避免覆盖（极小概率，但保持与池一致的语义）
    let mut guard = tx_state.lock().await;
    if guard.contains_key(&id) {
        return Err("此连接已有活跃事务，请先提交或回滚".to_string());
    }
    let now = Instant::now();
    guard.insert(
        id,
        Arc::new(AsyncMutex::new(ActiveTx {
            conn,
            started_at: now,
            last_used: now,
            read_only,
            _tunnel_guard: tunnel_guard,
        })),
    );
    Ok(())
}

/// 在当前事务连接上执行 SQL（事务期间所有语句必须走此命令）
#[tauri::command]
#[instrument(skip(tx_state, oracle_tx_pool, sql), fields(conn_id = %id, sql_len = sql.len()))]
pub async fn db_exec_in_tx(
    id: String,
    sql: String,
    cancel_token: Option<String>,
    row_limit: Option<u64>,
    tx_state: State<'_, TxState>,
    oracle_tx_pool: State<'_, OracleTxPool>,
) -> Result<QueryResult, String> {
    execute_transaction(
        id,
        sql,
        cancel_token,
        row_limit,
        &tx_state,
        &oracle_tx_pool,
        None,
    )
    .await
}

#[tauri::command]
pub async fn db_exec_in_tx_stream(
    id: String,
    sql: String,
    cancel_token: Option<String>,
    row_limit: Option<u64>,
    tx_state: State<'_, TxState>,
    oracle_tx_pool: State<'_, OracleTxPool>,
    rows_channel: Channel<super::query::QueryRowsChunk>,
) -> Result<QueryResult, String> {
    let mut sink = super::query::QueryRowSink::new(rows_channel);
    let result = execute_transaction(
        id,
        sql,
        cancel_token,
        row_limit,
        &tx_state,
        &oracle_tx_pool,
        Some(&mut sink),
    )
    .await?;
    sink.finish().await?;
    Ok(result)
}

async fn execute_transaction(
    id: String,
    sql: String,
    cancel_token: Option<String>,
    row_limit: Option<u64>,
    tx_state: &TxState,
    oracle_tx_pool: &OracleTxPool,
    mut rows_sink: Option<&mut super::query::QueryRowSink>,
) -> Result<QueryResult, String> {
    let _timer = Timer::new("db_exec_in_tx");
    super::query::validate_cancel_token(cancel_token.as_deref())?;

    // 瞬时持外层锁取出 per-连接锁后立即释放；DB 执行只持内层锁
    let tx_arc = {
        let guard = tx_state.lock().await;
        guard
            .get(&id)
            .cloned()
            .ok_or("没有活跃事务，请先执行 BEGIN")?
    };
    let registration = cancel_token
        .as_ref()
        .map(|token| super::query::abort_register_for(token, &id))
        .transpose()?;
    let (_abort_guard, mut abort_rx) = registration.map_or((None, None), |(guard, receiver)| {
        (Some(guard), Some(receiver))
    });
    let gate = transaction_gate(&id);
    let _operation_guard = if let Some(rx) = abort_rx.as_mut() {
        tokio::select! {biased; _=rx=>return Err("查询已取消；排队语句未执行，原事务保持不变".into()),guard=gate.lock()=>guard}
    } else {
        gate.lock().await
    };
    ensure_current_transaction(&tx_state, &id, &tx_arc).await?;
    let mut tx = if let Some(rx) = abort_rx.as_mut() {
        tokio::select! {biased; _=rx=>return Err("查询已取消；排队语句未执行，原事务保持不变".into()),guard=tx_arc.lock()=>guard}
    } else {
        tx_arc.lock().await
    };

    let tx_kind = strategy::conn_type(&tx.conn);
    validate_manual_tx_sql(&sql, &tx_kind)?;
    // 只读事务沿用普通查询的 fail-closed 规则。SQL Server/ClickHouse/DuckDB
    // 依赖应用层保护，WITH/EXPLAIN 前缀不能绕过 DML 关键字检查。
    if tx.read_only && !super::query::is_read_only_safe_stmt(&sql, &tx_kind) {
        return Err("只读连接：事务中不允许写操作".to_string());
    }
    tx.last_used = Instant::now();

    let (sql, limit_applied) = super::query::apply_query_row_limit(&sql, row_limit, &tx_kind);
    let pg_cancel = match &tx.conn {
        TxConn::Pg(conn) => Some(conn.cancel_token()),
        _ => None,
    };
    let run = strategy::execute(&mut tx.conn, sql, oracle_tx_pool, rows_sink.as_deref_mut());
    let mut cancelled = false;
    let result = if let Some(rx) = abort_rx {
        if let Some(token) = pg_cancel {
            let (result, was_cancelled) = super::pg_cancel::run(run, rx, token).await;
            cancelled = was_cancelled;
            result
        } else {
            tokio::pin!(run);
            tokio::select! {biased;
                _ = rx => { cancelled = true; Err("查询已取消；客户端事务连接已作废，但服务端语句和锁不保证立即结束，请核查数据库状态，勿重复写入".to_string()) },
                result = &mut run => result,
            }
        }
    } else {
        run.await
    };
    tx.last_used = Instant::now();
    if cancelled {
        // The per-id operation gate and exact Arc check prevent cancelling a
        // replacement transaction. Dropping this owner closes SQLx connections.
        let mut map = tx_state.lock().await;
        if map
            .get(&id)
            .is_some_and(|current| Arc::ptr_eq(current, &tx_arc))
        {
            map.remove(&id);
        }
        drop(map);
        if let TxConn::Oracle(native_id) = &tx.conn {
            if let Err(error) = strategy::rollback_oracle(native_id, oracle_tx_pool).await {
                return Err(format!(
                    "查询已取消；Oracle 回滚未确认: {error}；请核查数据库，勿重复写入"
                ));
            }
        }
    }
    result.map(|mut result| {
        result.truncated = limit_applied;
        result
    })
}

async fn finish_transaction(
    id: &str,
    state: &TxState,
    oracle: &OracleTxPool,
    commit: bool,
) -> Result<(), String> {
    // Capture identity before queueing: never finalize a replacement transaction.
    let expected = state.lock().await.get(id).cloned().ok_or("没有活跃事务")?;
    let gate = transaction_gate(id);
    let _operation_guard = gate.lock().await;
    ensure_current_transaction(state, id, &expected).await?;
    let mut tx = expected.lock().await;
    let sql = if commit { "COMMIT" } else { "ROLLBACK" };
    let result = strategy::finish(&mut tx.conn, commit, oracle).await;
    let confirmed_rollback = matches!(&result, Ok(FinishOutcome::RolledBack));
    // Keep the old identity registered until its operation completes. Errors must
    // not permit another queued SQL statement to run on an uncertain connection.
    let mut map = state.lock().await;
    if map
        .get(id)
        .is_some_and(|current| Arc::ptr_eq(current, &expected))
    {
        map.remove(id);
    }
    if confirmed_rollback {
        return Err(
            "DBTERM_TX_ROLLED_BACK:事务此前发生错误，PostgreSQL 已回滚，本次未提交任何变更".into(),
        );
    }
    result
        .map(|_| ())
        .map_err(|e| format!("{sql} 未得到成功确认: {e}；结果不确定，请核查数据库，勿重复写入"))
}

/// Roll back and release a connection's retained manual transaction before its
/// saved connection configuration is deleted. A failure is returned to the
/// caller so deletion does not silently abandon an uncertain transaction.
pub async fn cleanup_connection_transaction(
    id: &str,
    state: &TxState,
    oracle: &OracleTxPool,
) -> Result<(), String> {
    if state.lock().await.contains_key(id) {
        finish_transaction(id, state, oracle, false).await?;
    }
    // Oracle transactions can be opened through the Oracle transaction path
    // independently of the generic transaction map.
    if oracle.contains(id)? {
        strategy::rollback_oracle(id, oracle).await?;
    }
    Ok(())
}

/// 提交事务
#[tauri::command]
#[instrument(skip(tx_state, oracle_tx_pool), fields(conn_id = %id))]
pub async fn db_commit_tx(
    id: String,
    tx_state: State<'_, TxState>,
    oracle_tx_pool: State<'_, OracleTxPool>,
) -> Result<(), String> {
    finish_transaction(&id, &tx_state, &oracle_tx_pool, true).await
}

/// 回滚事务
#[tauri::command]
#[instrument(skip(tx_state, oracle_tx_pool), fields(conn_id = %id))]
pub async fn db_rollback_tx(
    id: String,
    tx_state: State<'_, TxState>,
    oracle_tx_pool: State<'_, OracleTxPool>,
) -> Result<(), String> {
    finish_transaction(&id, &tx_state, &oracle_tx_pool, false).await
}

/// 查询当前连接是否有活跃事务（前端刷新时检查）
#[tauri::command]
pub async fn db_tx_status(id: String, tx_state: State<'_, TxState>) -> Result<bool, String> {
    Ok(tx_state.lock().await.contains_key(&id))
}

/// 清理「空闲」超过 30 分钟的僵尸事务，返回清理数量。命令与后台定时任务共用。
/// 关键：按 last_used（最近一次执行）判定空闲，而非 started_at（BEGIN 时刻）——
/// 正在执行的连接跳过；Oracle 通过原生池回滚，其余专用连接关闭后由数据库终止事务。
/// 清理计数表示客户端状态已移除，不等于收到所有数据库回滚成功确认。
#[allow(dead_code)]
pub async fn cleanup_stale_txns(tx_state: &TxState) -> u32 {
    cleanup_stale_transactions(tx_state, None).await
}

pub async fn cleanup_stale_txns_with_oracle(tx_state: &TxState, oracle: &OracleTxPool) -> u32 {
    cleanup_stale_transactions(tx_state, Some(oracle)).await
}

async fn cleanup_stale_transactions(state: &TxState, oracle: Option<&OracleTxPool>) -> u32 {
    let candidates: Vec<_> = state
        .lock()
        .await
        .iter()
        .map(|(id, tx)| (id.clone(), tx.clone()))
        .collect();
    let threshold = std::time::Duration::from_secs(30 * 60);
    let mut cleaned = 0;
    for (id, expected) in candidates {
        let gate = transaction_gate(&id);
        let Ok(_operation) = gate.try_lock() else {
            continue;
        };
        let Ok(tx) = expected.try_lock() else {
            continue;
        };
        if tx.last_used.elapsed() < threshold {
            continue;
        }
        if ensure_current_transaction(state, &id, &expected)
            .await
            .is_err()
        {
            continue;
        }
        // Oracle owns a separate native pool. Removing only its string leaks that
        // connection; never remove Oracle without access to the actual pool.
        if let TxConn::Oracle(native_id) = &tx.conn {
            let Some(pool) = oracle else {
                continue;
            };
            if let Err(error) = strategy::rollback_oracle(native_id, pool).await {
                tracing::warn!("Oracle idle rollback unconfirmed: {error}");
            }
        }
        let mut map = state.lock().await;
        if map
            .get(&id)
            .is_some_and(|current| Arc::ptr_eq(current, &expected))
        {
            map.remove(&id);
            cleaned += 1;
        }
    }
    cleaned
}

#[tauri::command]
pub async fn db_cleanup_stale_tx(
    tx_state: State<'_, TxState>,
    oracle_tx_pool: State<'_, OracleTxPool>,
) -> Result<u32, String> {
    Ok(cleanup_stale_txns_with_oracle(&tx_state, &oracle_tx_pool).await)
}

// ── 测试模块 ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use crate::commands::query::{mysql_connect as open_mysql, pg_connect as open_pg};
    use crate::commands::{duckdb::DuckConnState, sqlserver::SsEntry};

    #[tokio::test]
    async fn streamed_sqlite_transaction_results_do_not_materialize_all_rows() {
        use sqlx::{Connection, Executor};
        use std::time::Instant;

        let received = Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
        let output = Arc::clone(&received);
        let channel = tauri::ipc::Channel::new(move |body| {
            let json = match body {
                tauri::ipc::InvokeResponseBody::Json(json) => json,
                tauri::ipc::InvokeResponseBody::Raw(_) => unreachable!(),
            };
            let chunk: serde_json::Value = serde_json::from_str(&json)?;
            super::super::query::ack_query_rows(chunk["streamId"].as_str().unwrap().to_string(), chunk["sequence"].as_u64().unwrap());
            output.lock().unwrap().push(chunk);
            Ok(())
        });
        let mut sink = crate::commands::query::QueryRowSink::new(channel);
        let mut conn = sqlx::SqliteConnection::connect(":memory:").await.unwrap();
        conn.execute("BEGIN").await.unwrap();
        let now = Instant::now();
        let state: TxState = Arc::new(AsyncMutex::new(HashMap::new()));
        state.lock().await.insert(
            "streamed-tx".into(),
            Arc::new(AsyncMutex::new(ActiveTx {
                conn: TxConn::Sqlite(conn),
                started_at: now,
                last_used: now,
                read_only: false,
                _tunnel_guard: None,
            })),
        );

        let result = super::execute_transaction(
            "streamed-tx".into(),
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 600) SELECT x FROM n".into(),
            None,
            None,
            &state,
            &OracleTxPool::new(),
            Some(&mut sink),
        )
        .await
        .unwrap();
        sink.finish().await.unwrap();

        assert_eq!(result.columns, ["x"]);
        assert!(result.rows.is_empty());
        assert_eq!(result.rows_affected, 0);
        let chunks = received.lock().unwrap();
        assert_eq!(
            chunks
                .iter()
                .map(|chunk| chunk["rows"].as_array().unwrap().len())
                .collect::<Vec<_>>(),
            [256, 256, 88]
        );
        let values = chunks
            .iter()
            .flat_map(|chunk| chunk["rows"].as_array().unwrap())
            .map(|row| row[0].as_str().unwrap().parse::<u32>().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(values, (1..=600).collect::<Vec<_>>());
        assert_eq!(chunks.last().unwrap()["done"], true);
    }

    #[test]
    fn transaction_engine_selection_preserves_supported_database_groups() {
        use super::strategy::{transaction_engine, TransactionEngine};
        use crate::models::ConnType;

        for kind in [
            ConnType::Mysql,
            ConnType::Mariadb,
            ConnType::Tidb,
            ConnType::OceanBase,
        ] {
            assert_eq!(transaction_engine(&kind), Some(TransactionEngine::MySql));
        }
        for kind in [ConnType::Postgres, ConnType::KingBase, ConnType::OpenGauss] {
            assert_eq!(transaction_engine(&kind), Some(TransactionEngine::Postgres));
        }
        assert_eq!(
            transaction_engine(&ConnType::Sqlite),
            Some(TransactionEngine::Sqlite)
        );
        assert_eq!(
            transaction_engine(&ConnType::Duckdb),
            Some(TransactionEngine::DuckDb)
        );
        assert_eq!(
            transaction_engine(&ConnType::SqlServer),
            Some(TransactionEngine::SqlServer)
        );
        assert_eq!(
            transaction_engine(&ConnType::Oracle),
            Some(TransactionEngine::Oracle)
        );
        assert_eq!(transaction_engine(&ConnType::Local), None);
        assert_eq!(transaction_engine(&ConnType::Ssh), None);
        assert_eq!(transaction_engine(&ConnType::Redis), None);
        assert_eq!(transaction_engine(&ConnType::ClickHouse), None);
        assert_eq!(transaction_engine(&ConnType::Mongodb), None);
    }

    #[test]
    fn manual_tx_rejects_implicit_commit_controls_and_multiple_statements() {
        for sql in [
            "ALTER TABLE t ADD COLUMN c INT",
            "CREATE TEMPORARY TABLE x(id INT)",
            "SET autocommit=1",
            "COMMIT",
            "CALL p()",
            "EXECUTE prepared",
            "SELECT 1; COMMIT",
            "/*! COMMIT */ SELECT 1",
        ] {
            assert!(
                super::validate_manual_tx_sql(sql, &crate::models::ConnType::Mysql).is_err(),
                "{sql}"
            );
        }
        for sql in [
            "SELECT '; COMMIT' AS text",
            "UPDATE t SET value=1 WHERE id=2",
            "WITH x AS (SELECT 1) SELECT * FROM x",
        ] {
            assert!(
                super::validate_manual_tx_sql(sql, &crate::models::ConnType::Mysql).is_ok(),
                "{sql}"
            );
        }
        assert!(super::validate_manual_tx_sql(
            "CREATE TABLE x(id INT)",
            &crate::models::ConnType::Postgres
        )
        .is_ok());
        assert!(super::validate_manual_tx_sql(
            "CREATE TABLE x(id INT)",
            &crate::models::ConnType::Sqlite
        )
        .is_ok());
    }

    #[test]
    fn manual_tx_validation_routes_each_engine_to_its_strategy() {
        use crate::models::ConnType;

        for kind in [
            ConnType::Mysql,
            ConnType::Mariadb,
            ConnType::Tidb,
            ConnType::OceanBase,
        ] {
            assert!(strategy::validate_manual_tx_sql("SELECT 1", &kind).is_ok());
            assert!(strategy::validate_manual_tx_sql("CREATE TABLE t(id INT)", &kind).is_err());
            assert!(
                strategy::validate_manual_tx_sql("/*!40101 SET @x = 1 */ SELECT 1", &kind).is_err()
            );
        }

        assert!(strategy::validate_manual_tx_sql("SELECT 1", &ConnType::Oracle).is_ok());
        assert!(
            strategy::validate_manual_tx_sql("CREATE TABLE t(id INT)", &ConnType::Oracle).is_err()
        );

        assert!(strategy::validate_manual_tx_sql("SELECT 1", &ConnType::SqlServer).is_ok());
        assert!(strategy::validate_manual_tx_sql(
            "EXEC sp_executesql N'SELECT 1'",
            &ConnType::SqlServer
        )
        .is_err());
        assert!(
            strategy::validate_manual_tx_sql("EXECUTE (N'SELECT 1')", &ConnType::SqlServer)
                .is_err()
        );
    }

    #[test]
    fn manual_tx_validation_preserves_non_implicit_commit_engine_rules() {
        use crate::models::ConnType;

        for kind in [ConnType::Postgres, ConnType::KingBase, ConnType::OpenGauss] {
            assert!(strategy::validate_manual_tx_sql("CREATE TABLE t(id INT)", &kind).is_ok());
            assert!(strategy::validate_manual_tx_sql("SET search_path TO app", &kind).is_ok());
        }
        assert!(
            strategy::validate_manual_tx_sql("CREATE TABLE t(id INT)", &ConnType::Sqlite).is_ok()
        );
        assert!(
            strategy::validate_manual_tx_sql("CREATE TABLE t(id INT)", &ConnType::Duckdb).is_ok()
        );
    }
    use super::*;

    #[test]
    fn mysql_payment_migration_preamble_statements_are_accepted() {
        for sql in [
            "SET @payment_from_id = NULL",
            "SELECT DATABASE() AS target_database, VERSION() AS mysql_version",
            "SELECT MIN(id) AS min_session_id, MAX(id) AS max_session_id, COUNT(*) AS historical_sessions FROM mc_order_session",
            "DROP TEMPORARY TABLE IF EXISTS tmp_payment_history_source",
            "CREATE TEMPORARY TABLE tmp_payment_history_expected LIKE mc_order_payment",
            "CREATE TEMPORARY TABLE tmp_payment_history_source ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci AS SELECT x.* FROM source x",
            "INSERT INTO tmp_payment_history_expected (id, operation_no) SELECT x.id, x.operation_no FROM tmp_payment_history_source x WHERE x.blocking_reason = ''",
        ] {
            assert!(strategy::mysql::is_transaction_preamble(sql), "should allow: {sql}");
        }
        for sql in [
            "CREATE TABLE permanent_table (id INT)",
            "INSERT INTO mc_order_payment (id) VALUES (1)",
            "INSERT INTO mc_order_payment (id) SELECT id FROM tmp_payment_history_expected",
            "UPDATE mc_order_payment SET state = 'DONE'",
            "DELETE FROM mc_order_payment",
        ] {
            assert!(
                !strategy::mysql::is_transaction_preamble(sql),
                "should reject: {sql}"
            );
        }
    }
    use std::time::{Duration, Instant};

    #[tokio::test]
    async fn queued_sqlite_execution_cannot_run_after_commit_or_enter_new_transaction() {
        use sqlx::{Connection, Executor};
        let state: TxState = Arc::new(AsyncMutex::new(HashMap::new()));
        let mut conn = sqlx::SqliteConnection::connect(":memory:").await.unwrap();
        conn.execute("CREATE TABLE data(id INT); BEGIN; INSERT INTO data VALUES(1)")
            .await
            .unwrap();
        let now = Instant::now();
        let original = Arc::new(AsyncMutex::new(ActiveTx {
            conn: TxConn::Sqlite(conn),
            started_at: now,
            last_used: now,
            read_only: false,
            _tunnel_guard: None,
        }));
        state.lock().await.insert("race".into(), original.clone());
        let stale = original.clone();
        super::finish_transaction("race", &state, &OracleTxPool::new(), true)
            .await
            .unwrap();
        assert!(super::ensure_current_transaction(&state, "race", &stale)
            .await
            .is_err());
        let mut old = original.lock().await;
        let TxConn::Sqlite(conn) = &mut old.conn else {
            panic!("sqlite expected")
        };
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM data")
            .fetch_one(conn)
            .await
            .unwrap();
        assert_eq!(rows, 1);
        let replacement = Arc::new(AsyncMutex::new(ActiveTx {
            conn: TxConn::Oracle("new-identity".into()),
            started_at: now,
            last_used: now,
            read_only: false,
            _tunnel_guard: None,
        }));
        state.lock().await.insert("race".into(), replacement);
        assert!(super::ensure_current_transaction(&state, "race", &stale)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn same_connection_operations_share_gate_but_other_connections_proceed() {
        let first = super::transaction_gate("gate-a");
        let repeated = super::transaction_gate("gate-a");
        let other = super::transaction_gate("gate-b");
        let _guard = first.lock().await;
        assert!(repeated.try_lock().is_err());
        assert!(other.try_lock().is_ok());
    }

    #[tokio::test]
    async fn commit_keeps_identity_registered_while_waiting_for_execution() {
        use sqlx::{Connection, Executor};
        let state: TxState = Arc::new(AsyncMutex::new(HashMap::new()));
        let mut conn = sqlx::SqliteConnection::connect(":memory:").await.unwrap();
        conn.execute("BEGIN").await.unwrap();
        let now = Instant::now();
        let active = Arc::new(AsyncMutex::new(ActiveTx {
            conn: TxConn::Sqlite(conn),
            started_at: now,
            last_used: now,
            read_only: false,
            _tunnel_guard: None,
        }));
        state
            .lock()
            .await
            .insert("commit-wait".into(), active.clone());
        let held = active.lock().await;
        let worker_state = state.clone();
        let task = tokio::spawn(async move {
            super::finish_transaction("commit-wait", &worker_state, &OracleTxPool::new(), true)
                .await
        });
        tokio::task::yield_now().await;
        assert!(state.lock().await.contains_key("commit-wait"));
        drop(held);
        task.await.unwrap().unwrap();
        assert!(!state.lock().await.contains_key("commit-wait"));
    }

    #[tokio::test]
    async fn stale_oracle_is_preserved_when_native_pool_is_unavailable() {
        let state: TxState = Arc::new(AsyncMutex::new(HashMap::new()));
        let old = Instant::now() - Duration::from_secs(31 * 60);
        state.lock().await.insert(
            "oracle-stale".into(),
            Arc::new(AsyncMutex::new(ActiveTx {
                conn: TxConn::Oracle("native".into()),
                started_at: old,
                last_used: old,
                read_only: false,
                _tunnel_guard: None,
            })),
        );
        assert_eq!(super::cleanup_stale_txns(&state).await, 0);
        assert!(state.lock().await.contains_key("oracle-stale"));
    }

    #[tokio::test]
    async fn transaction_connectors_reuse_read_only_init_sql_guard_before_network() {
        let mut config: ConnConfig = serde_json::from_value(serde_json::json!({"id":"tx-policy-test","name":"test","type":"mysql","host":"127.0.0.1","port":1,"username":"test","useSsl":true,"readOnly":true,"extraJson":"{\"initSql\":\"SET autocommit=1\"}","createdAt":0,"updatedAt":0})).unwrap();
        let error = match open_mysql(&config, None).await {
            Ok(_) => panic!("unsafe initialization accepted"),
            Err(error) => error,
        };
        assert!(error.contains("初始化 SQL"), "{error}");
        config.conn_type = ConnType::Postgres;
        let error = match open_pg(&config, None).await {
            Ok(_) => panic!("unsafe initialization accepted"),
            Err(error) => error,
        };
        assert!(error.contains("初始化 SQL"), "{error}");
    }

    #[tokio::test]
    async fn empty_sqlite_transaction_result_preserves_column_names() {
        use sqlx::Connection;
        let mut conn = sqlx::SqliteConnection::connect(":memory:").await.unwrap();
        let result = strategy::sqlite::execute(&mut conn, "SELECT 1 AS value WHERE 0")
            .await
            .unwrap();
        assert_eq!(result.columns, vec!["value"]);
        assert!(result.rows.is_empty());
        assert!(result.is_select);
    }

    #[test]
    fn test_tag_sql() {
        assert_eq!(strategy::tag("SELECT 1"), "/* DBTerm */ SELECT 1");
        assert_eq!(strategy::tag("BEGIN"), "/* DBTerm */ BEGIN");
        assert_eq!(strategy::tag(""), "/* DBTerm */ ");
    }

    #[test]
    fn duckdb_transaction_variant_owns_retained_handle() {
        fn accepts_retained(handle: Arc<AsyncMutex<DuckConnState>>) -> TxConn {
            TxConn::Duckdb(handle)
        }
        let _constructor = accepts_retained;
    }

    #[test]
    fn sqlserver_transaction_variant_owns_retained_handle() {
        fn accepts_retained(handle: Arc<AsyncMutex<SsEntry>>) -> TxConn {
            TxConn::SqlServer(handle)
        }
        let _constructor = accepts_retained;
    }

    #[test]
    fn test_tx_conn_oracle_variant() {
        let conn = TxConn::Oracle("oracle-id".to_string());
        if let TxConn::Oracle(id) = conn {
            assert_eq!(id, "oracle-id");
        } else {
            panic!("Expected TxConn::Oracle");
        }
    }

    #[test]
    fn test_active_tx_structure() {
        let now = Instant::now();
        let tx = ActiveTx {
            conn: TxConn::Oracle("test-id".to_string()),
            started_at: now,
            last_used: now,
            read_only: false,
            _tunnel_guard: None,
        };

        assert!(!tx.read_only);
        assert_eq!(tx.started_at, now);
        assert_eq!(tx.last_used, now);
    }

    #[test]
    fn test_active_tx_read_only() {
        let now = Instant::now();
        let tx = ActiveTx {
            conn: TxConn::Oracle("test-id".to_string()),
            started_at: now,
            last_used: now,
            read_only: true,
            _tunnel_guard: None,
        };

        assert!(tx.read_only);
    }

    #[tokio::test]
    async fn test_tx_state_creation() {
        let tx_state: TxState = Arc::new(AsyncMutex::new(HashMap::new()));
        assert_eq!(tx_state.lock().await.len(), 0);
    }

    #[tokio::test]
    async fn test_tx_state_insert_and_retrieve() {
        let tx_state: TxState = Arc::new(AsyncMutex::new(HashMap::new()));
        let conn_id = "test-conn-1".to_string();

        let tx = Arc::new(AsyncMutex::new(ActiveTx {
            conn: TxConn::Oracle(conn_id.clone()),
            started_at: Instant::now(),
            last_used: Instant::now(),
            read_only: false,
            _tunnel_guard: None,
        }));

        tx_state.lock().await.insert(conn_id.clone(), tx);
        assert_eq!(tx_state.lock().await.len(), 1);
        assert!(tx_state.lock().await.contains_key(&conn_id));
    }

    #[tokio::test]
    async fn test_tx_state_remove() {
        let tx_state: TxState = Arc::new(AsyncMutex::new(HashMap::new()));
        let conn_id = "test-conn-2".to_string();

        let tx = Arc::new(AsyncMutex::new(ActiveTx {
            conn: TxConn::Oracle(conn_id.clone()),
            started_at: Instant::now(),
            last_used: Instant::now(),
            read_only: false,
            _tunnel_guard: None,
        }));

        tx_state.lock().await.insert(conn_id.clone(), tx);
        assert_eq!(tx_state.lock().await.len(), 1);

        tx_state.lock().await.remove(&conn_id);
        assert_eq!(tx_state.lock().await.len(), 0);
    }

    #[tokio::test]
    async fn test_tx_state_multiple_connections() {
        let tx_state: TxState = Arc::new(AsyncMutex::new(HashMap::new()));

        for i in 0..5 {
            let conn_id = format!("test-conn-{}", i);
            let tx = Arc::new(AsyncMutex::new(ActiveTx {
                conn: TxConn::Oracle(conn_id.clone()),
                started_at: Instant::now(),
                last_used: Instant::now(),
                read_only: i % 2 == 0, // 交替设置只读
                _tunnel_guard: None,
            }));
            tx_state.lock().await.insert(conn_id, tx);
        }

        assert_eq!(tx_state.lock().await.len(), 5);
    }

    #[tokio::test]
    async fn test_cleanup_stale_txns_no_stale() {
        let tx_state: TxState = Arc::new(AsyncMutex::new(HashMap::new()));

        // 添加一个刚刚活跃的事务
        let conn_id = "fresh-conn".to_string();
        let tx = Arc::new(AsyncMutex::new(ActiveTx {
            conn: TxConn::Oracle(conn_id.clone()),
            started_at: Instant::now(),
            last_used: Instant::now(), // 刚刚使用
            read_only: false,
            _tunnel_guard: None,
        }));
        tx_state.lock().await.insert(conn_id, tx);

        // 清理应该不会删除任何东西
        let cleaned = cleanup_stale_txns_with_oracle(&tx_state, &OracleTxPool::new()).await;
        assert_eq!(cleaned, 0);
        assert_eq!(tx_state.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn test_cleanup_stale_txns_with_stale() {
        let tx_state: TxState = Arc::new(AsyncMutex::new(HashMap::new()));

        // 添加一个老旧的事务（模拟超过30分钟）
        let conn_id = "stale-conn".to_string();
        let old_time = Instant::now() - Duration::from_secs(31 * 60);
        let tx = Arc::new(AsyncMutex::new(ActiveTx {
            conn: TxConn::Oracle(conn_id.clone()),
            started_at: old_time,
            last_used: old_time, // 31分钟前最后使用
            read_only: false,
            _tunnel_guard: None,
        }));
        tx_state.lock().await.insert(conn_id, tx);

        // 清理应该删除过期事务
        let cleaned = cleanup_stale_txns_with_oracle(&tx_state, &OracleTxPool::new()).await;
        assert_eq!(cleaned, 1);
        assert_eq!(tx_state.lock().await.len(), 0);
    }

    #[tokio::test]
    async fn test_cleanup_stale_txns_mixed() {
        let tx_state: TxState = Arc::new(AsyncMutex::new(HashMap::new()));

        // 添加2个新鲜的事务
        for i in 0..2 {
            let conn_id = format!("fresh-conn-{}", i);
            let tx = Arc::new(AsyncMutex::new(ActiveTx {
                conn: TxConn::Oracle(conn_id.clone()),
                started_at: Instant::now(),
                last_used: Instant::now(),
                read_only: false,
                _tunnel_guard: None,
            }));
            tx_state.lock().await.insert(conn_id, tx);
        }

        // 添加3个过期的事务
        let old_time = Instant::now() - Duration::from_secs(31 * 60);
        for i in 0..3 {
            let conn_id = format!("stale-conn-{}", i);
            let tx = Arc::new(AsyncMutex::new(ActiveTx {
                conn: TxConn::Oracle(conn_id.clone()),
                started_at: old_time,
                last_used: old_time,
                read_only: false,
                _tunnel_guard: None,
            }));
            tx_state.lock().await.insert(conn_id, tx);
        }

        assert_eq!(tx_state.lock().await.len(), 5);

        // 清理应该只删除过期的3个
        let cleaned = cleanup_stale_txns_with_oracle(&tx_state, &OracleTxPool::new()).await;
        assert_eq!(cleaned, 3);
        assert_eq!(tx_state.lock().await.len(), 2);
    }

    #[tokio::test]
    async fn test_cleanup_long_running_active_tx() {
        let tx_state: TxState = Arc::new(AsyncMutex::new(HashMap::new()));

        // 模拟一个长时间运行的事务：started_at很早，但last_used是最近的
        let conn_id = "long-running".to_string();
        let old_start = Instant::now() - Duration::from_secs(60 * 60); // 1小时前开始
        let recent_use = Instant::now() - Duration::from_secs(5 * 60); // 5分钟前使用

        let tx = Arc::new(AsyncMutex::new(ActiveTx {
            conn: TxConn::Oracle(conn_id.clone()),
            started_at: old_start,
            last_used: recent_use,
            read_only: false,
            _tunnel_guard: None,
        }));
        tx_state.lock().await.insert(conn_id, tx);

        // 清理不应该删除这个事务（因为last_used是最近的）
        let cleaned = cleanup_stale_txns_with_oracle(&tx_state, &OracleTxPool::new()).await;
        assert_eq!(cleaned, 0);
        assert_eq!(tx_state.lock().await.len(), 1);
    }

    #[test]
    fn test_mysql_cfg_deserialization() {
        let json = r#"{
            "connectTimeout": 45,
            "sslMode": "require",
            "sslCa": "/path/to/ca.pem",
            "sshTunnel": true,
            "sshHost": "jump.example.com",
            "sshPort": 2222,
            "sshUser": "tunneluser"
        }"#;

        #[derive(serde::Deserialize, Default)]
        struct Cfg {
            #[serde(rename = "connectTimeout", default)]
            connect_timeout: u64,
            #[serde(rename = "sslMode", default)]
            ssl_mode: String,
            #[serde(rename = "sslCa", default)]
            ssl_ca: String,
            #[serde(rename = "sshTunnel", default)]
            ssh_tunnel: bool,
            #[serde(rename = "sshHost", default)]
            ssh_host: String,
            #[serde(rename = "sshPort", default)]
            ssh_port: u16,
            #[serde(rename = "sshUser", default)]
            ssh_user: String,
        }

        let cfg: Cfg = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.connect_timeout, 45);
        assert_eq!(cfg.ssl_mode, "require");
        assert_eq!(cfg.ssl_ca, "/path/to/ca.pem");
        assert!(cfg.ssh_tunnel);
        assert_eq!(cfg.ssh_host, "jump.example.com");
        assert_eq!(cfg.ssh_port, 2222);
        assert_eq!(cfg.ssh_user, "tunneluser");
    }

    #[test]
    fn test_pg_cfg_deserialization() {
        let json = r#"{
            "connectTimeout": 60,
            "sslMode": "verify-full",
            "pgSearchPath": "app,public"
        }"#;

        #[derive(serde::Deserialize, Default)]
        struct Cfg {
            #[serde(rename = "connectTimeout", default)]
            connect_timeout: u64,
            #[serde(rename = "sslMode", default)]
            ssl_mode: String,
            #[serde(rename = "pgSearchPath", default)]
            pg_search_path: String,
        }

        let cfg: Cfg = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.connect_timeout, 60);
        assert_eq!(cfg.ssl_mode, "verify-full");
        assert_eq!(cfg.pg_search_path, "app,public");
    }
}

#[cfg(test)]
#[path = "pg_tx_finish_tests.rs"]
mod pg_tx_finish_tests;

#[cfg(test)]
#[path = "tx_cancel_tests.rs"]
mod tx_cancel_tests;
