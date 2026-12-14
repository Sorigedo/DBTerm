pub(super) fn query_sql(kind: &str) -> Option<String> {
    let sql = match kind {
        "sessions" => "SELECT pid::text AS \"会话PID\", usename AS \"用户\", COALESCE(application_name,'') AS \"应用\", COALESCE(client_addr::text,'') AS \"来源\", state AS \"状态\", COALESCE(wait_event_type,'') AS \"等待类型\", COALESCE(left(query,300),'') AS \"SQL\", COALESCE(date_trunc('second', now()-query_start)::text,'') AS \"持续\" FROM pg_stat_activity WHERE backend_type='client backend' ORDER BY query_start NULLS LAST",
        "metrics" => "SELECT '活动连接' AS \"指标\", count(*) FILTER (WHERE state='active')::text AS \"值\" FROM pg_stat_activity UNION ALL SELECT '总连接', count(*)::text FROM pg_stat_activity UNION ALL SELECT 'max_connections', setting FROM pg_settings WHERE name='max_connections' UNION ALL SELECT '事务提交', COALESCE(sum(xact_commit),0)::text FROM pg_stat_database UNION ALL SELECT '事务回滚', COALESCE(sum(xact_rollback),0)::text FROM pg_stat_database UNION ALL SELECT '缓存命中率', COALESCE(round(sum(blks_hit)*100.0/nullif(sum(blks_hit)+sum(blks_read),0),2),0)::text||'%' FROM pg_stat_database UNION ALL SELECT '死锁累计', COALESCE(sum(deadlocks),0)::text FROM pg_stat_database UNION ALL SELECT '当前库大小', pg_size_pretty(pg_database_size(current_database())) UNION ALL SELECT '运行时长', date_trunc('second', now()-pg_postmaster_start_time())::text",
        "space" => "SELECT schemaname AS \"模式\", relname AS \"表\", pg_size_pretty(pg_total_relation_size(relid)) AS \"总大小\", pg_size_pretty(pg_relation_size(relid)) AS \"数据\", pg_size_pretty(pg_indexes_size(relid)) AS \"索引\", COALESCE(n_live_tup,0)::text AS \"估算行数\" FROM pg_stat_user_tables ORDER BY pg_total_relation_size(relid) DESC LIMIT 200",
        "topsql" => "SELECT left(query,300) AS \"SQL\", calls::text AS \"执行次数\", round(total_exec_time::numeric,2)::text AS \"总耗时(ms)\", round(mean_exec_time::numeric,3)::text AS \"平均(ms)\", rows::text AS \"返回行\" FROM pg_stat_statements ORDER BY total_exec_time DESC LIMIT 50",
        "locks" => "SELECT bl.pid::text AS \"等待PID\", a.usename AS \"等待用户\", COALESCE(left(a.query,200),'') AS \"等待SQL\", kl.pid::text AS \"阻塞PID\", ka.usename AS \"阻塞用户\", COALESCE(left(ka.query,200),'') AS \"阻塞SQL\" FROM pg_locks bl JOIN pg_stat_activity a ON a.pid=bl.pid JOIN pg_locks kl ON kl.locktype=bl.locktype AND kl.database IS NOT DISTINCT FROM bl.database AND kl.relation IS NOT DISTINCT FROM bl.relation AND kl.pid<>bl.pid AND kl.granted JOIN pg_stat_activity ka ON ka.pid=kl.pid WHERE NOT bl.granted",
        _ => return None,
    };
    Some(sql.to_string())
}

pub(super) fn health_sql() -> Option<&'static str> {
    Some("SELECT '实例' AS c, '版本' AS i, '信息' AS s, current_setting('server_version') AS d \
        UNION ALL SELECT '实例','运行时长','信息', date_trunc('second', now()-pg_postmaster_start_time())::text \
        UNION ALL SELECT '连接','连接使用率', CASE WHEN (SELECT count(*) FROM pg_stat_activity)::float/NULLIF(current_setting('max_connections')::float,0) >= 0.85 THEN '警告' ELSE '正常' END, (SELECT count(*) FROM pg_stat_activity)::text||' / '||current_setting('max_connections') \
        UNION ALL SELECT '性能','缓存命中率', CASE WHEN COALESCE((SELECT round(sum(blks_hit)*100.0/nullif(sum(blks_hit)+sum(blks_read),0),2) FROM pg_stat_database),100) < 99 THEN '警告' ELSE '正常' END, COALESCE((SELECT round(sum(blks_hit)*100.0/nullif(sum(blks_hit)+sum(blks_read),0),2) FROM pg_stat_database),100)::text||'%' \
        UNION ALL SELECT '性能','累计死锁', CASE WHEN COALESCE((SELECT sum(deadlocks) FROM pg_stat_database),0) > 0 THEN '警告' ELSE '正常' END, COALESCE((SELECT sum(deadlocks) FROM pg_stat_database),0)::text \
        UNION ALL SELECT '事务','空闲事务(idle in transaction)', CASE WHEN (SELECT count(*) FROM pg_stat_activity WHERE state='idle in transaction') > 0 THEN '提示' ELSE '正常' END, (SELECT count(*) FROM pg_stat_activity WHERE state='idle in transaction')::text \
        UNION ALL SELECT '锁','未授予锁(阻塞)', CASE WHEN (SELECT count(*) FROM pg_locks WHERE NOT granted) > 0 THEN '警告' ELSE '正常' END, (SELECT count(*) FROM pg_locks WHERE NOT granted)::text")
}

pub(super) fn kill_sql(session_id: &str) -> String {
    format!("SELECT pg_terminate_backend({session_id})")
}
