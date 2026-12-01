use super::*;
use crate::commands::sqlite_performance_support::{fd_count, report, rss_kib, Fixture};

#[tokio::test]
#[ignore = "disposable SQLite scaled performance recheck; run explicitly, test-threads=1"]
async fn sqlite_performance_recheck_insert_delete_import_ddl() {
    use sqlx::Connection;
    let fixture = Fixture::new();
    let config = &fixture.config;
    let url = crate::commands::query::sqlite_url(config).unwrap();
    sqlite_exec_ddl(
        config,
        "CREATE TABLE rows_test(id INTEGER PRIMARY KEY, value TEXT)",
    )
    .await
    .unwrap();
    let fd_before = fd_count();
    let rss_before = rss_kib();
    let columns = vec!["id".into(), "value".into()];
    // 20,000 records with multiline/quoted Chinese text and true NULLs.
    let rows = (1..=20000)
        .map(|id| {
            vec![
                Some(id.to_string()),
                if id % 11 == 0 {
                    None
                } else {
                    Some(format!("中文,\"quoted\"\n{id:06}-{}", "payload".repeat(24)))
                },
            ]
        })
        .collect::<Vec<_>>();
    for round in 0..3 {
        let start = Instant::now();
        assert_eq!(
            sqlite_insert_rows_impl(config, "main", "rows_test", &columns, &rows)
                .await
                .unwrap(),
            20000
        );
        report("insert_atomic", round, 20000, start);
        let start = Instant::now();
        let baseline = DeleteBaseline {
            columns: columns.clone(),
            rows: rows[..2000].to_vec(),
        };
        let keys = rows[..2000]
            .iter()
            .map(|row| vec![row[0].clone()])
            .collect::<Vec<_>>();
        baseline.validate(&["id".into()], &keys).unwrap();
        assert_eq!(
            optimistic_delete::sqlite_delete_rows_impl(
                config,
                "main",
                "rows_test",
                &["id".into()],
                &keys,
                &baseline
            )
            .await
            .unwrap(),
            2000
        );
        report("delete_exact_baseline_atomic", round, 2000, start);
        let mut conn = sqlx::SqliteConnection::connect(&url).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM rows_test")
                .fetch_one(&mut conn)
                .await
                .unwrap(),
            18000
        );
        drop(conn);
        // Same helper and SQL shape as the production SQLite truncate wrapper.
        sqlite_exec_ddl(config, "DELETE FROM \"rows_test\"")
            .await
            .unwrap();
        for mode in ["stop", "skip"] {
            let mut import_rows = rows.clone();
            let rejected = if mode == "skip" { 200 } else { 0 };
            import_rows.extend_from_slice(&rows[..rejected]);
            let start = Instant::now();
            let result = sqlite_import_rows(
                config,
                "main",
                "rows_test",
                &columns,
                &import_rows,
                true,
                mode,
            )
            .await
            .unwrap();
            assert_eq!((result.inserted, result.skipped), (20000, rejected as u64));
            assert_eq!(result.errors.len(), rejected);
            let mut conn = sqlx::SqliteConnection::connect(&url).await.unwrap();
            let actual = sqlx::query_as::<_, (i64, Option<String>)>(
                "SELECT id,value FROM rows_test ORDER BY id",
            )
            .fetch_all(&mut conn)
            .await
            .unwrap();
            assert_eq!(actual.len(), rows.len());
            for (actual, expected) in actual.iter().zip(&rows) {
                assert_eq!(Some(actual.0.to_string()), expected[0]);
                assert_eq!(actual.1, expected[1]);
            }
            drop(conn);
            report(
                &format!("import_{mode}_exact_readback"),
                round,
                import_rows.len(),
                start,
            );
            sqlite_exec_ddl(config, "DELETE FROM \"rows_test\"")
                .await
                .unwrap();
        }
        let start = Instant::now();
        sqlite_exec_ddl(config, "ALTER TABLE \"rows_test\" RENAME TO \"renamed\"")
            .await
            .unwrap();
        sqlite_exec_ddl(config, "DROP TABLE IF EXISTS \"renamed\"")
            .await
            .unwrap();
        let mut conn = sqlx::SqliteConnection::connect(&url).await.unwrap();
        assert_eq!(sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('rows_test','renamed')").fetch_one(&mut conn).await.unwrap(), 0);
        drop(conn);
        sqlite_exec_ddl(
            config,
            "CREATE TABLE rows_test(id INTEGER PRIMARY KEY, value TEXT)",
        )
        .await
        .unwrap();
        report("rename_drop_recreate", round, 0, start);
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    if let (Some(before), Some(after)) = (fd_before, fd_count()) {
        assert!(after <= before + 8, "FD growth: {before} -> {after}");
    }
    println!("PERF_RECHECK resource_summary rss_before_kib={rss_before:?} rss_after_kib={:?} fd_before={fd_before:?} fd_after={:?}", rss_kib(), fd_count());
}
