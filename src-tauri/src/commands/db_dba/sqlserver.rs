pub(super) fn query_sql(kind: &str) -> Option<String> {
    let sql = match kind {
        "sessions" => "SELECT s.session_id AS [会话ID], s.login_name AS [登录名], ISNULL(s.host_name,'') AS [主机], ISNULL(s.program_name,'') AS [程序], s.status AS [状态], ISNULL(r.command,'') AS [命令], ISNULL(SUBSTRING(t.text,1,300),'') AS [SQL] FROM sys.dm_exec_sessions s LEFT JOIN sys.dm_exec_requests r ON r.session_id=s.session_id OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) t WHERE s.is_user_process=1 ORDER BY s.session_id",
        "metrics" => "SELECT [指标],[值] FROM (SELECT 1 o,'版本' AS [指标], CAST(SERVERPROPERTY('ProductVersion') AS varchar(50)) AS [值] UNION ALL SELECT 2,'版次', CAST(SERVERPROPERTY('Edition') AS varchar(80)) UNION ALL SELECT 3,'用户连接数', CAST(COUNT(*) AS varchar(20)) FROM sys.dm_exec_sessions WHERE is_user_process=1 UNION ALL SELECT 4,'活动请求', CAST(COUNT(*) AS varchar(20)) FROM sys.dm_exec_requests WHERE session_id>50 UNION ALL SELECT 5,'阻塞请求', CAST(COUNT(*) AS varchar(20)) FROM sys.dm_exec_requests WHERE blocking_session_id<>0) x ORDER BY o",
        "space" => "SELECT DB_NAME() AS [库], t.name AS [表], CAST(CAST(SUM(a.total_pages)*8/1024.0 AS decimal(12,2)) AS varchar(30)) AS [大小MB], CAST(SUM(CASE WHEN p.index_id IN (0,1) THEN p.rows ELSE 0 END) AS varchar(20)) AS [行数] FROM sys.tables t JOIN sys.partitions p ON p.object_id=t.object_id JOIN sys.allocation_units a ON a.container_id=p.partition_id GROUP BY t.name ORDER BY SUM(a.total_pages) DESC",
        "topsql" => "SELECT TOP 50 SUBSTRING(t.text,1,300) AS [SQL], CAST(qs.execution_count AS varchar(20)) AS [执行次数], CAST(qs.total_elapsed_time/1000 AS varchar(20)) AS [总耗时ms], CAST(qs.total_elapsed_time/NULLIF(qs.execution_count,0)/1000 AS varchar(20)) AS [平均ms], CAST(qs.total_logical_reads AS varchar(20)) AS [逻辑读] FROM sys.dm_exec_query_stats qs CROSS APPLY sys.dm_exec_sql_text(qs.sql_handle) t ORDER BY qs.total_elapsed_time DESC",
        "locks" => "SELECT CAST(r.session_id AS varchar(20)) AS [等待会话], CAST(r.blocking_session_id AS varchar(20)) AS [阻塞会话], r.wait_type AS [等待类型], CAST(r.wait_time AS varchar(20)) AS [等待ms], ISNULL(SUBSTRING(t.text,1,200),'') AS [SQL] FROM sys.dm_exec_requests r OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) t WHERE r.blocking_session_id<>0",
        _ => return None,
    };
    Some(sql.to_string())
}

pub(super) fn health_sql() -> Option<&'static str> {
    Some("SELECT [类别],[检查项],[状态],[详情] FROM (\
        SELECT 1 o,'实例' [类别],'版本' [检查项],'信息' [状态], CAST(SERVERPROPERTY('ProductVersion') AS varchar(50)) [详情] \
        UNION ALL SELECT 2,'连接','用户连接数','信息', CAST((SELECT COUNT(*) FROM sys.dm_exec_sessions WHERE is_user_process=1) AS varchar(20)) \
        UNION ALL SELECT 3,'锁','阻塞请求', CASE WHEN (SELECT COUNT(*) FROM sys.dm_exec_requests WHERE blocking_session_id<>0)>0 THEN '警告' ELSE '正常' END, CAST((SELECT COUNT(*) FROM sys.dm_exec_requests WHERE blocking_session_id<>0) AS varchar(20)) \
        ) x ORDER BY o")
}

pub(super) fn kill_sql(session_id: &str) -> String {
    format!("KILL {session_id}")
}
