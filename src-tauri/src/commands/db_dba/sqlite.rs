pub(super) fn query_sql(kind: &str) -> Option<String> {
    let sql = match kind {
        "metrics" => "SELECT '页数' AS 指标, CAST((SELECT page_count FROM pragma_page_count()) AS TEXT) AS 值 \
            UNION ALL SELECT '页大小', CAST((SELECT page_size FROM pragma_page_size()) AS TEXT) \
            UNION ALL SELECT '空闲页', CAST((SELECT freelist_count FROM pragma_freelist_count()) AS TEXT) \
            UNION ALL SELECT '数据库大小(MB)', CAST(ROUND((SELECT page_count FROM pragma_page_count())*(SELECT page_size FROM pragma_page_size())/1048576.0,2) AS TEXT) \
            UNION ALL SELECT '日志模式', (SELECT journal_mode FROM pragma_journal_mode()) \
            UNION ALL SELECT 'SQLite版本', sqlite_version()",
        "space" => "SELECT name AS 名称, type AS 类型, IFNULL(tbl_name,'') AS 所属表 FROM sqlite_master WHERE type IN ('table','index','trigger','view') AND name NOT LIKE 'sqlite_%' ORDER BY type, tbl_name, name",
        "health" => health_sql().expect("SQLite health SQL exists"),
        _ => return None,
    };
    Some(sql.to_string())
}

pub(super) fn health_sql() -> Option<&'static str> {
    Some("SELECT '完整性' AS 类别, '快速校验' AS 检查项, CASE WHEN (SELECT quick_check FROM pragma_quick_check() LIMIT 1)='ok' THEN '正常' ELSE '警告' END AS 状态, (SELECT quick_check FROM pragma_quick_check() LIMIT 1) AS 详情 \
        UNION ALL SELECT '存储','空闲页比例','信息', CAST((SELECT freelist_count FROM pragma_freelist_count()) AS TEXT)||' / '||CAST((SELECT page_count FROM pragma_page_count()) AS TEXT) \
        UNION ALL SELECT '配置','外键约束', CASE WHEN (SELECT foreign_keys FROM pragma_foreign_keys())=1 THEN '正常' ELSE '提示' END, CASE WHEN (SELECT foreign_keys FROM pragma_foreign_keys())=1 THEN '已开启' ELSE '未开启' END")
}
