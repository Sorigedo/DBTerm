use super::*;
use crate::commands::sqlite_performance_support::{fd_count, report, rss_kib, Fixture};

#[tokio::test]
#[ignore = "disposable SQLite scaled performance recheck; run explicitly, test-threads=1"]
async fn sqlite_performance_recheck_query_metadata_edit_and_release() {
    let fixture = Fixture::new();
    let config = &fixture.config;
    let url = sqlite_url(config).unwrap();
    let setup = Instant::now();
    let mut conn = sqlite_open(config).await.unwrap();
    // 60 populated tables, 120,000 rows; metadata's exact COUNT path is exercised.
    for index in 0..60 {
        sqlx::query(&format!(
            "CREATE TABLE t{index}(id INTEGER PRIMARY KEY, value TEXT, n REAL)"
        ))
        .execute(&mut conn)
        .await
        .unwrap();
        sqlx::query(&format!("WITH RECURSIVE seq(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM seq WHERE x<2000) INSERT INTO t{index} SELECT x,printf('中文-row-%06d',x),x/10.0 FROM seq")).execute(&mut conn).await.unwrap();
        sqlx::query(&format!("CREATE INDEX idx_{index} ON t{index}(value)"))
            .execute(&mut conn)
            .await
            .unwrap();
    }
    drop(conn);
    report("query_fixture_setup", 0, 120000, setup);
    let fd_before = fd_count();
    let rss_before = rss_kib();
    for round in 0..10 {
        let start = Instant::now();
        let pool = sqlite_browse_pool(config).await.unwrap();
        let again = sqlite_browse_pool(config).await.unwrap();
        let tables = sqlite_tables(&again).await.unwrap();
        assert_eq!(tables.len(), 60);
        let metadata = sqlite_tables_meta(&pool).await.unwrap();
        assert_eq!(metadata.len(), 60);
        assert!(metadata.iter().all(|table| table.row_count == 2000));
        for table in ["t0", "t29", "t59"] {
            assert_eq!(sqlite_columns(&pool, table).await.unwrap().len(), 3);
            assert!(sqlite_ddl(&url, table)
                .await
                .unwrap()
                .contains("PRIMARY KEY"));
        }
        let result = sqlite_query_conn(
            sqlite_open(config).await.unwrap(),
            "SELECT * FROM t0 ORDER BY id",
            None,
            &config.id,
        )
        .await
        .unwrap();
        assert_eq!(result.rows.len(), 2000);
        assert_eq!(result.rows[0][1].as_deref(), Some("中文-row-000001"));
        drop(result);
        // 500 optimistic updates in one production atomic edit, then restore baseline.
        for (expected, replacement) in [("中文-row-", "已编辑-"), ("已编辑-", "中文-row-")]
        {
            let changes = (1..=500)
                .map(|id| CellRowUpdate {
                    columns: vec!["value".into()],
                    values: vec![Some(format!("{replacement}{id:06}"))],
                    pk_columns: vec!["id".into()],
                    pk_values: vec![Some(id.to_string())],
                    expected_values: Some(vec![Some(format!("{expected}{id:06}"))]),
                })
                .collect::<Vec<_>>();
            sqlite_update_cells(&url, "t0", &changes).await.unwrap();
        }
        drop(again);
        invalidate_sqlite_pool(&config.id);
        pool.close().await;
        assert!(!sqlite_pool_reg().lock().unwrap().contains_key(&config.id));
        report(
            "query_metadata_1000_optimistic_edits_release",
            round,
            120000,
            start,
        );
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    if let (Some(before), Some(after)) = (fd_before, fd_count()) {
        assert!(after <= before + 8, "FD growth: {before} -> {after}");
    }
    println!("PERF_RECHECK resource_summary rss_before_kib={rss_before:?} rss_after_kib={:?} fd_before={fd_before:?} fd_after={:?}", rss_kib(), fd_count());
}
