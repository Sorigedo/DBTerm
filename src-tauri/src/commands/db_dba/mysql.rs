use crate::models::ConnType;

pub(super) fn query_sql(conn_type: &ConnType, kind: &str) -> Option<String> {
    let sql = match kind {
        "sessions" => "SELECT CAST(ID AS CHAR) AS `会话ID`, USER AS `用户`, HOST AS `来源`, IFNULL(DB,'') AS `数据库`, COMMAND AS `命令`, CAST(TIME AS CHAR) AS `时长(s)`, IFNULL(STATE,'') AS `状态`, IFNULL(LEFT(INFO,300),'') AS `SQL` FROM information_schema.PROCESSLIST ORDER BY TIME DESC",
        "metrics" => "SHOW GLOBAL STATUS WHERE Variable_name IN ('Uptime','Threads_connected','Threads_running','Max_used_connections','Questions','Queries','Slow_queries','Com_select','Com_insert','Com_update','Com_delete','Innodb_buffer_pool_read_requests','Innodb_buffer_pool_reads','Bytes_sent','Bytes_received','Aborted_connects','Aborted_clients','Open_tables','Table_locks_waited','Created_tmp_disk_tables')",
        "space" => "SELECT TABLE_SCHEMA AS `数据库`, TABLE_NAME AS `表`, CAST(ROUND((DATA_LENGTH+INDEX_LENGTH)/1048576,2) AS CHAR) AS `总大小(MB)`, CAST(ROUND(DATA_LENGTH/1048576,2) AS CHAR) AS `数据(MB)`, CAST(ROUND(INDEX_LENGTH/1048576,2) AS CHAR) AS `索引(MB)`, CAST(IFNULL(TABLE_ROWS,0) AS CHAR) AS `估算行数`, IFNULL(ENGINE,'') AS `引擎` FROM information_schema.TABLES WHERE TABLE_TYPE='BASE TABLE' AND TABLE_SCHEMA NOT IN ('mysql','information_schema','performance_schema','sys') ORDER BY (DATA_LENGTH+INDEX_LENGTH) DESC LIMIT 200",
        "topsql" => "SELECT IFNULL(SCHEMA_NAME,'') AS `库`, LEFT(DIGEST_TEXT,300) AS `SQL摘要`, CAST(COUNT_STAR AS CHAR) AS `执行次数`, CAST(ROUND(SUM_TIMER_WAIT/1e12,3) AS CHAR) AS `总耗时(s)`, CAST(ROUND(AVG_TIMER_WAIT/1e9,3) AS CHAR) AS `平均(ms)`, CAST(SUM_ROWS_EXAMINED AS CHAR) AS `扫描行`, CAST(SUM_ROWS_SENT AS CHAR) AS `返回行` FROM performance_schema.events_statements_summary_by_digest WHERE DIGEST_TEXT IS NOT NULL ORDER BY SUM_TIMER_WAIT DESC LIMIT 50",
        "locks" if matches!(conn_type, ConnType::Mariadb) => "SELECT CAST(r.trx_mysql_thread_id AS CHAR) AS `等待线程`, IFNULL(LEFT(r.trx_query,200),'') AS `等待SQL`, CAST(b.trx_mysql_thread_id AS CHAR) AS `阻塞线程`, IFNULL(LEFT(b.trx_query,200),'') AS `阻塞SQL`, CAST(TIMESTAMPDIFF(SECOND,r.trx_wait_started,NOW()) AS CHAR) AS `等待(s)` FROM information_schema.INNODB_LOCK_WAITS w JOIN information_schema.INNODB_TRX r ON r.trx_id=w.requesting_trx_id JOIN information_schema.INNODB_TRX b ON b.trx_id=w.blocking_trx_id",
        "locks" => "SELECT CAST(r.trx_mysql_thread_id AS CHAR) AS `等待线程`, IFNULL(LEFT(r.trx_query,200),'') AS `等待SQL`, CAST(b.trx_mysql_thread_id AS CHAR) AS `阻塞线程`, IFNULL(LEFT(b.trx_query,200),'') AS `阻塞SQL`, CAST(TIMESTAMPDIFF(SECOND,r.trx_wait_started,NOW()) AS CHAR) AS `等待(s)` FROM performance_schema.data_lock_waits w JOIN information_schema.innodb_trx r ON r.trx_id=w.requesting_engine_transaction_id JOIN information_schema.innodb_trx b ON b.trx_id=w.blocking_engine_transaction_id",
        _ => return None,
    };
    Some(sql.to_string())
}

pub(super) fn kill_sql(session_id: &str) -> String {
    format!("KILL {session_id}")
}

pub(super) fn health_status_sql() -> [&'static str; 2] {
    [
        "SHOW GLOBAL STATUS",
        "SHOW GLOBAL VARIABLES WHERE Variable_name IN ('max_connections','version')",
    ]
}
