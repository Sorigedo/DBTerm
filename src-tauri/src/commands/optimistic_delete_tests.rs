use super::*;
#[tokio::test]
#[ignore = "requires disposable local MySQL DBTERM_TEST_MYSQL_PORT"]
async fn mysql_myisam_delete_succeeds_and_failure_does_not_claim_rollback() {
    let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let cfg: ConnConfig = serde_json::from_value(serde_json::json!({"id":"myisam-delete","name":"delete","type":"mysql","host":"127.0.0.1","port":port,"username":"root","useSsl":false,"createdAt":0,"updatedAt":0})).unwrap();
    let (mut conn, _) = mysql_connect(&cfg, None).await.unwrap();
    let db = format!("dbterm_myisam_delete_{}", uuid::Uuid::new_v4().simple());
    sqlx::raw_sql(&format!("CREATE DATABASE `{db}`; CREATE TABLE `{db}`.t(id INT PRIMARY KEY, v VARCHAR(20)) ENGINE=MyISAM; INSERT INTO `{db}`.t VALUES(1,'a'),(2,'b'),(3,'new')"))
        .execute(&mut conn).await.unwrap();
    let keys = vec!["id".into()];
    let success = optimistic_delete::mysql_delete_rows(
        &cfg,
        None,
        &db,
        "t",
        &keys,
        &[vec![Some("1".into())]],
        &DeleteBaseline {
            columns: vec!["id".into(), "v".into()],
            rows: vec![vec![Some("1".into()), Some("a".into())]],
        },
    )
    .await;
    let failure = optimistic_delete::mysql_delete_rows(
        &cfg,
        None,
        &db,
        "t",
        &keys,
        &[vec![Some("2".into())], vec![Some("3".into())]],
        &DeleteBaseline {
            columns: vec!["id".into(), "v".into()],
            rows: vec![
                vec![Some("2".into()), Some("b".into())],
                vec![Some("3".into()), Some("old".into())],
            ],
        },
    )
    .await;
    let remaining: Vec<i32> = sqlx::query_scalar(&format!("SELECT id FROM `{db}`.t ORDER BY id"))
        .fetch_all(&mut conn)
        .await
        .unwrap();
    sqlx::query(&format!("DROP DATABASE `{db}`"))
        .execute(&mut conn)
        .await
        .unwrap();
    assert_eq!(success.unwrap(), 1);
    let message = failure.unwrap_err();
    assert!(!message.contains("已回滚"), "{message}");
    assert!(message.contains("不支持事务回滚"), "{message}");
    assert_eq!(remaining, vec![3]);
}

#[tokio::test]
#[ignore = "requires disposable local MySQL DBTERM_TEST_MYSQL_PORT"]
async fn mysql_wide_batch_delete_reads_column_metadata_once() {
    let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let cfg: ConnConfig = serde_json::from_value(serde_json::json!({"id":"delete-perf","name":"delete-perf","type":"mysql","host":"127.0.0.1","port":port,"username":"root","useSsl":false,"createdAt":0,"updatedAt":0})).unwrap();
    let (mut c, _) = mysql_connect(&cfg, None).await.unwrap();
    let db = format!("dbterm_delete_perf_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE `{db}`"))
        .execute(&mut c)
        .await
        .unwrap();
    let defs = (0..24)
        .map(|i| format!("v{i} VARCHAR(20) DEFAULT 'x'"))
        .collect::<Vec<_>>()
        .join(",");
    sqlx::query(&format!(
        "CREATE TABLE `{db}`.t(id INT PRIMARY KEY,{defs}) ENGINE=InnoDB"
    ))
    .execute(&mut c)
    .await
    .unwrap();
    sqlx::query(&format!("INSERT INTO `{db}`.t(id) VALUES(1),(2),(3)"))
        .execute(&mut c)
        .await
        .unwrap();
    let baseline = DeleteBaseline {
        columns: std::iter::once("id".into())
            .chain((0..24).map(|i| format!("v{i}")))
            .collect(),
        rows: (1..=3)
            .map(|id| {
                std::iter::once(Some(id.to_string()))
                    .chain((0..24).map(|_| Some("x".into())))
                    .collect()
            })
            .collect(),
    };
    let values = (1..=3)
        .map(|id| vec![Some(id.to_string())])
        .collect::<Vec<_>>();
    let old_log: i64 = sqlx::query_scalar("SELECT @@GLOBAL.general_log")
        .fetch_one(&mut c)
        .await
        .unwrap();
    let old_output: String = sqlx::query_scalar("SELECT @@GLOBAL.log_output")
        .fetch_one(&mut c)
        .await
        .unwrap();
    sqlx::query("SET GLOBAL log_output='TABLE'")
        .execute(&mut c)
        .await
        .unwrap();
    sqlx::query("SET GLOBAL general_log=ON")
        .execute(&mut c)
        .await
        .unwrap();
    let started = std::time::Instant::now();
    let result = optimistic_delete::mysql_delete_rows(
        &cfg,
        None,
        &db,
        "t",
        &["id".into()],
        &values,
        &baseline,
    )
    .await;
    let elapsed = started.elapsed();
    let statements: Vec<String> = sqlx::query_scalar(
        "SELECT CAST(argument AS CHAR) FROM mysql.general_log WHERE command_type='Execute'",
    )
    .fetch_all(&mut c)
    .await
    .unwrap();
    sqlx::query("SET GLOBAL general_log=?")
        .bind(old_log)
        .execute(&mut c)
        .await
        .unwrap();
    sqlx::query("SET GLOBAL log_output=?")
        .bind(&old_output)
        .execute(&mut c)
        .await
        .unwrap();
    let metadata = statements
        .iter()
        .filter(|sql| sql.contains("information_schema.COLUMNS") && sql.contains(&db))
        .count();
    let remaining: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{db}`.t"))
        .fetch_one(&mut c)
        .await
        .unwrap();
    sqlx::query(&format!("DROP DATABASE `{db}`"))
        .execute(&mut c)
        .await
        .unwrap();
    assert_eq!(result.unwrap(), 3);
    assert_eq!(remaining, 0);
    println!("3 rows × 25 columns: {metadata} metadata queries, elapsed {elapsed:?}");
    assert_eq!(metadata, 1, "metadata must be read once per delete batch");
}
#[tokio::test]
async fn sqlite_delete_refuses_row_changed_after_grid_read() {
    let path =
        std::env::temp_dir().join(format!("dbterm-delete-opt-{}.sqlite", uuid::Uuid::new_v4()));
    std::fs::File::create(&path).unwrap();
    let config:ConnConfig=serde_json::from_value(serde_json::json!({"id":"delete-opt","name":"delete-opt","type":"sqlite","filePath":path.to_str().unwrap(),"useSsl":false,"createdAt":0,"updatedAt":0})).unwrap();
    let pool = sqlx::SqlitePool::connect(&super::super::query::sqlite_url(&config).unwrap())
        .await
        .unwrap();
    sqlx::raw_sql("CREATE TABLE t(id INTEGER PRIMARY KEY,v TEXT);INSERT INTO t VALUES(1,'newer')")
        .execute(&pool)
        .await
        .unwrap();
    let result = optimistic_delete::sqlite_delete_rows_impl(
        &config,
        "main",
        "t",
        &["id".into()],
        &[vec![Some("1".into())]],
        &DeleteBaseline {
            columns: vec!["id".into(), "v".into()],
            rows: vec![vec![Some("1".into()), Some("old".into())]],
        },
    )
    .await;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM t")
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    std::fs::remove_file(path).unwrap();
    assert!(
        result.is_err(),
        "row read as old but now newer must not be deleted"
    );
    assert_eq!(count, 1);
}
#[tokio::test]
async fn sqlite_routed_delete_refuses_stale_pk_only_baseline() {
    let path = std::env::temp_dir().join(format!(
        "dbterm-delete-legacy-{}.sqlite",
        uuid::Uuid::new_v4()
    ));
    std::fs::File::create(&path).unwrap();
    let cfg:ConnConfig=serde_json::from_value(serde_json::json!({"id":"legacy-delete","name":"delete","type":"sqlite","filePath":path.to_str().unwrap(),"useSsl":false,"createdAt":0,"updatedAt":0})).unwrap();
    let pool = sqlx::SqlitePool::connect(&super::super::query::sqlite_url(&cfg).unwrap())
        .await
        .unwrap();
    sqlx::raw_sql("CREATE TABLE t(id INTEGER PRIMARY KEY,v TEXT);INSERT INTO t VALUES(1,'newer')")
        .execute(&pool)
        .await
        .unwrap();
    let result = delete_rows_for_test(
        cfg,
        "main",
        "t",
        &["id".into()],
        &[vec![Some("1".into())]],
        DeleteBaseline {
            columns: vec!["id".into(), "v".into()],
            rows: vec![vec![Some("1".into()), Some("old".into())]],
        },
    )
    .await;
    assert!(result.is_err(), "stale baseline must not delete the row");
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM t")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    pool.close().await;
    remove_sqlite_test_file(&path).await;
}
#[tokio::test]
#[ignore = "requires disposable local MySQL DBTERM_TEST_MYSQL_PORT"]
async fn mysql_delete_baseline_is_exact_and_later_stale_row_rolls_back() {
    let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let cfg:ConnConfig=serde_json::from_value(serde_json::json!({"id":"delete-opt","name":"delete","type":"mysql","host":"127.0.0.1","port":port,"username":"root","useSsl":false,"createdAt":0,"updatedAt":0})).unwrap();
    let (mut c, _) = mysql_connect(&cfg, None).await.unwrap();
    let db = format!("dbterm_delete_opt_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE {db}"))
        .execute(&mut c)
        .await
        .unwrap();
    sqlx::query(&format!("CREATE TABLE {db}.t(id INT PRIMARY KEY,v VARCHAR(30) COLLATE utf8mb4_0900_ai_ci) ENGINE=InnoDB")).execute(&mut c).await.unwrap();
    sqlx::query(&format!("INSERT INTO {db}.t VALUES(1,'newer'),(2,'keep')"))
        .execute(&mut c)
        .await
        .unwrap();
    let base = DeleteBaseline {
        columns: vec!["id".into(), "v".into()],
        rows: vec![
            vec![Some("2".into()), Some("keep".into())],
            vec![Some("1".into()), Some("old".into())],
        ],
    };
    let keys = vec!["id".into()];
    let values = vec![vec![Some("2".into())], vec![Some("1".into())]];
    assert!(
        optimistic_delete::mysql_delete_rows(&cfg, None, &db, "t", &keys, &values, &base)
            .await
            .unwrap_err()
            .contains("已回滚")
    );
    let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {db}.t"))
        .fetch_one(&mut c)
        .await
        .unwrap();
    assert_eq!(count, 2);
    let base = DeleteBaseline {
        columns: vec!["id".into(), "v".into()],
        rows: vec![vec![Some("1".into()), Some("NEWER".into())]],
    };
    assert!(
        optimistic_delete::mysql_delete_rows(&cfg, None, &db, "t", &keys, &values[1..], &base)
            .await
            .is_err()
    );
    let base = DeleteBaseline {
        columns: vec!["id".into(), "v".into()],
        rows: vec![vec![Some("1".into()), Some("newer".into())]],
    };
    assert_eq!(
        optimistic_delete::mysql_delete_rows(&cfg, None, &db, "t", &keys, &values[1..], &base)
            .await
            .unwrap(),
        1
    );
    sqlx::query(&format!("DROP DATABASE {db}"))
        .execute(&mut c)
        .await
        .unwrap();
}
#[test]
fn delete_baseline_requires_unique_columns_original_keys_and_complete_rows() {
    let keys = vec!["id".into()];
    let values = vec![vec![Some("1".into())]];
    let valid = DeleteBaseline {
        columns: vec!["id".into(), "v".into()],
        rows: vec![vec![Some("1".into()), None]],
    };
    assert!(valid.validate(&keys, &values).is_ok());
    for bad in [
        DeleteBaseline {
            columns: vec!["v".into()],
            rows: vec![vec![None]],
        },
        DeleteBaseline {
            columns: vec!["id".into(), "id".into()],
            rows: vec![vec![Some("1".into()), Some("1".into())]],
        },
        DeleteBaseline {
            columns: vec!["id".into()],
            rows: vec![vec![Some("2".into())]],
        },
    ] {
        assert!(bad.validate(&keys, &values).is_err());
    }
}

#[tokio::test]
#[ignore = "requires disposable local MySQL DBTERM_TEST_MYSQL_PORT"]
async fn mysql_zero_dates_and_sql_null_have_distinct_delete_baselines() {
    let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT").unwrap().parse().unwrap();
    let cfg: ConnConfig = serde_json::from_value(serde_json::json!({
        "id":"delete-zero-date","name":"delete","type":"mysql","host":"127.0.0.1",
        "port":port,"username":"root","useSsl":false,"createdAt":0,"updatedAt":0
    })).unwrap();
    let (mut conn, _) = mysql_connect(&cfg, None).await.unwrap();
    let db = format!("delete_zero_{}", uuid::Uuid::new_v4().simple());
    sqlx::raw_sql(&format!("CREATE DATABASE {db}; SET SESSION sql_mode='';
        CREATE TABLE {db}.t(id INT PRIMARY KEY, d DATE, dt DATETIME, ts TIMESTAMP NULL) ENGINE=InnoDB;
        INSERT INTO {db}.t VALUES(1,'0000-00-00','0000-00-00 00:00:00','0000-00-00 00:00:00'),(2,NULL,NULL,NULL)"))
        .execute(&mut conn).await.unwrap();
    let rows = sqlx::query(&format!("SELECT * FROM {db}.t ORDER BY id"))
        .fetch_all(&mut conn).await.unwrap();
    let base = DeleteBaseline {
        columns: ["id","d","dt","ts"].map(String::from).to_vec(),
        rows: rows.iter().map(|row| (0..4).map(|i| super::super::query::mysql_cell(row, i)).collect()).collect(),
    };
    let keys = vec!["id".into()];
    let values = vec![vec![Some("1".into())],vec![Some("2".into())]];
    let stale = DeleteBaseline { columns: base.columns.clone(), rows: vec![vec![Some("1".into()), None, None, None]] };
    let conflict = optimistic_delete::mysql_delete_rows(&cfg, None, &db, "t", &keys, &values[..1], &stale).await;
    let deleted = optimistic_delete::mysql_delete_rows(&cfg, None, &db, "t", &keys, &values, &base).await;
    sqlx::query(&format!("DROP DATABASE {db}")).execute(&mut conn).await.unwrap();
    assert!(conflict.is_err());
    assert_eq!(deleted.unwrap(), 2);
    assert_eq!(base.rows[0][1].as_deref(), Some("0000-00-00"));
    assert_eq!(base.rows[0][2].as_deref(), Some("0000-00-00 00:00:00"));
    assert_eq!(base.rows[0][3], base.rows[0][2]);
    assert_eq!(base.rows[1][1..], [None, None, None]);
}
