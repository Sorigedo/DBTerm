pub(super) fn query_sql(kind: &str) -> Option<String> {
    let sql = match kind {
        "sessions" => "SELECT query_id AS `查询ID`, user AS `用户`, query_kind AS `类型`, formatReadableTimeDelta(elapsed) AS `已运行`, toString(read_rows) AS `读行`, formatReadableSize(memory_usage) AS `内存`, substring(query,1,300) AS `SQL` FROM system.processes ORDER BY elapsed DESC",
        "metrics" => "SELECT metric AS `指标`, toString(value) AS `值` FROM system.metrics WHERE metric IN ('Query','Merge','PartMutation','ReplicatedFetch','ReplicatedSend','BackgroundMergesAndMutationsPoolTask','TCPConnection','HTTPConnection','MemoryTracking','ReadonlyReplica','DistributedSend','DelayedInserts') ORDER BY metric",
        "space" => "SELECT database AS `库`, table AS `表`, formatReadableSize(sum(bytes_on_disk)) AS `磁盘大小`, toString(sum(rows)) AS `行数`, toString(count()) AS `分片数` FROM system.parts WHERE active GROUP BY database, table ORDER BY sum(bytes_on_disk) DESC LIMIT 200",
        "topsql" => "SELECT substring(query,1,300) AS `SQL`, toString(count()) AS `次数`, toString(round(avg(query_duration_ms),2)) AS `平均ms`, toString(sum(read_rows)) AS `读行`, formatReadableSize(sum(read_bytes)) AS `读字节` FROM system.query_log WHERE type=2 AND event_time > now()-3600 GROUP BY query ORDER BY avg(query_duration_ms) DESC LIMIT 50",
        "locks" => "SELECT database AS `库`, table AS `表`, formatReadableTimeDelta(elapsed) AS `已运行`, toString(round(progress,3)) AS `进度`, toString(num_parts) AS `分片数`, is_mutation AS `是否变更` FROM system.merges ORDER BY elapsed DESC",
        _ => return None,
    };
    Some(sql.to_string())
}

pub(super) fn health_sql() -> Option<&'static str> {
    Some("SELECT '实例' AS `类别`,'版本' AS `检查项`,'信息' AS `状态`, version() AS `详情` \
        UNION ALL SELECT '实例','运行时长','信息', formatReadableTimeDelta(uptime()) \
        UNION ALL SELECT '负载','当前查询', if((SELECT count() FROM system.processes)>50,'提示','正常'), toString((SELECT count() FROM system.processes)) \
        UNION ALL SELECT '副本','只读副本', if((SELECT value FROM system.metrics WHERE metric='ReadonlyReplica')>0,'警告','正常'), toString((SELECT value FROM system.metrics WHERE metric='ReadonlyReplica')) \
        UNION ALL SELECT '内存','内存追踪','信息', formatReadableSize((SELECT value FROM system.metrics WHERE metric='MemoryTracking'))")
}

pub(super) fn kill_sql(session_id: &str) -> String {
    format!(
        "KILL QUERY WHERE query_id='{}'",
        session_id.replace('\'', "''")
    )
}
