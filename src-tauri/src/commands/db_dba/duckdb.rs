pub(super) fn query_sql(kind: &str) -> Option<String> {
    let sql = match kind {
        "metrics" => "SELECT database_name AS 库, CAST(database_size AS VARCHAR) AS 大小, CAST(memory_usage AS VARCHAR) AS 内存占用, CAST(memory_limit AS VARCHAR) AS 内存上限, CAST(wal_size AS VARCHAR) AS WAL, CAST(block_size AS VARCHAR) AS 块大小 FROM pragma_database_size()",
        "space" => "SELECT schema_name AS 模式, table_name AS 表, CAST(estimated_size AS VARCHAR) AS 估算行数, CAST(column_count AS VARCHAR) AS 列数, CAST(index_count AS VARCHAR) AS 索引数 FROM duckdb_tables() ORDER BY estimated_size DESC LIMIT 200",
        "health" => health_sql().expect("DuckDB health SQL exists"),
        _ => return None,
    };
    Some(sql.to_string())
}

pub(super) fn health_sql() -> Option<&'static str> {
    Some("SELECT '实例' AS 类别, 'DuckDB版本' AS 检查项, '信息' AS 状态, version() AS 详情 UNION ALL SELECT '存储','数据库大小','信息',(SELECT CAST(database_size AS VARCHAR) FROM pragma_database_size() LIMIT 1) UNION ALL SELECT '内存','内存占用','信息',(SELECT CAST(memory_usage AS VARCHAR) FROM pragma_database_size() LIMIT 1)")
}
