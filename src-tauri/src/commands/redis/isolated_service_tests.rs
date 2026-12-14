//! Explicit opt-in tests against a self-created loopback Redis. No saved connections.
use super::*;

#[test]
fn redis_native_support_boundary_keeps_redis_identity_and_capabilities() {
    let conn_type = crate::models::ConnType::Redis;
    assert_eq!(serde_json::to_value(&conn_type).unwrap(), "redis");
    assert_eq!(conn_type.default_port(), 6379);
    assert_eq!(
        super::super::version_to_caps(2, 7, 0) & super::super::CAP_SCAN,
        0
    );
    assert_ne!(
        super::super::version_to_caps(2, 8, 0) & super::super::CAP_SCAN,
        0
    );
}

#[tokio::test]
#[ignore = "requires disposable loopback DBTERM_TEST_REDIS_PORT; no saved connections"]
async fn isolated_redis_real_connection_transfer_and_release() {
    let port: u16 = std::env::var("DBTERM_TEST_REDIS_PORT").unwrap().parse().unwrap();
    let config: crate::models::ConnConfig = serde_json::from_value(serde_json::json!({
        "id":"redis-isolated-service-test","name":"redis-isolated-service-test","type":"redis",
        "host":"127.0.0.1","port":port,"useSsl":false,"createdAt":0,"updatedAt":0
    })).unwrap();
    let mut observer = super::super::open_fresh_conn(&config, None, 0).await.unwrap().conn;
    let prefix = format!("dbterm_isolated_{}", uuid::Uuid::new_v4().simple());
    let mut entry = super::super::open_fresh_conn(&config, None, 0).await.unwrap();
    redis::cmd("CLIENT").arg("SETNAME").arg(&prefix).query_async::<()>(&mut entry.conn).await.unwrap();
    let cases = [
        ("string", serde_json::json!("中文 payload\nwith spaces")),
        ("list", serde_json::json!(["first", "中文", "last"])),
        ("set", serde_json::json!(["a", "中文", "c"])),
        ("zset", serde_json::json!([{"member":"one","score":1.25},{"member":"two","score":2.5}])),
        ("hash", serde_json::json!({"field":"value","中文":"内容"})),
    ];
    for (kind, value) in cases {
        let key = format!("{prefix}:{kind}");
        write_key_value(&mut entry.conn, &key, kind, &value).await.unwrap();
        let actual = read_key_value(&mut entry.conn, &key, kind).await;
        if kind == "set" {
            let mut expected = value.as_array().unwrap().clone();
            let mut actual = actual.as_array().unwrap().clone();
            expected.sort_by_key(|v| v.to_string()); actual.sort_by_key(|v| v.to_string());
            assert_eq!(actual, expected, "set export/import preserves members");
        } else { assert_eq!(actual, value, "{kind} export/import preserves values"); }
        let copy = format!("{key}:copy");
        write_key_value(&mut entry.conn, &copy, kind, &actual).await.unwrap();
        let copy_value = read_key_value(&mut entry.conn, &copy, kind).await;
        if kind != "set" { assert_eq!(copy_value, actual); }
        else { assert_eq!(copy_value.as_array().unwrap().len(), actual.as_array().unwrap().len()); }
        redis::cmd("DEL").arg(&key).arg(&copy).query_async::<i64>(&mut entry.conn).await.unwrap();
    }
    let mut other_db = super::super::open_fresh_conn(&config, None, 1).await.unwrap().conn;
    write_key_value(&mut other_db, &prefix, "string", &serde_json::json!("db1")).await.unwrap();
    let exists: i64 = redis::cmd("EXISTS").arg(&prefix).query_async(&mut entry.conn).await.unwrap();
    assert_eq!(exists, 0, "database selection stays isolated");
    redis::cmd("DEL").arg(&prefix).query_async::<i64>(&mut other_db).await.unwrap();
    drop(other_db);
    let clients: String = redis::cmd("CLIENT").arg("LIST").query_async(&mut observer).await.unwrap();
    assert!(clients.contains(&format!("name={prefix} ")));
    drop(entry);
    let mut released = false;
    for _ in 0..100 {
        let clients: String = redis::cmd("CLIENT").arg("LIST").query_async(&mut observer).await.unwrap();
        if !clients.contains(&format!("name={prefix} ")) { released = true; break; }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(released, "dropping production connection must close its real socket");
}

#[tokio::test]
#[ignore = "requires disposable loopback DBTERM_TEST_REDIS_PORT; full large export/import regression"]
async fn isolated_redis_10001_list_export_import_preserves_every_element() {
    let port: u16 = std::env::var("DBTERM_TEST_REDIS_PORT").unwrap().parse().unwrap();
    let config: crate::models::ConnConfig = serde_json::from_value(serde_json::json!({
        "id":"redis-isolated-large-list","name":"redis-isolated-large-list","type":"redis",
        "host":"127.0.0.1","port":port,"useSsl":false,"createdAt":0,"updatedAt":0
    })).unwrap();
    let mut conn = super::super::open_fresh_conn(&config, None, 0).await.unwrap().conn;
    let mut target = super::super::open_fresh_conn(&config, None, 1).await.unwrap().conn;
    let prefix = format!("dbterm_large_{}", uuid::Uuid::new_v4().simple());
    let file = std::env::temp_dir().join(format!("{prefix}.json"));
    let result: Result<(), String> = async {
        let cases = [
            ("string", serde_json::json!("中文".repeat(10001))),
            ("list", serde_json::json!((0..10001).map(|i| format!("list-{i}")).collect::<Vec<_>>())),
            ("set", serde_json::json!((0..10001).map(|i| format!("set-{i}")).collect::<Vec<_>>())),
            ("zset", serde_json::json!((0..10001).map(|i| serde_json::json!({"member":format!("z-{i}"),"score":i as f64})).collect::<Vec<_>>())),
            ("hash", serde_json::Value::Object((0..10001).map(|i| (format!("field-{i}"),serde_json::json!(format!("value-{i}")))).collect())),
        ];
        for (kind, value) in &cases {
            let key = format!("{prefix}:{kind}");
            write_key_value(&mut conn, &key, kind, value).await?;
            redis::cmd("EXPIRE").arg(&key).arg(120).query_async::<i64>(&mut conn).await.map_err(|e|e.to_string())?;
        }
        assert_eq!(export_keys_to_path(&mut conn, &format!("{prefix}:*"), file.to_str().unwrap(), |_| {}).await?, 5);
        parse_import_file(file.to_str().unwrap(), |_| Ok(()))?;
        let imported = import_keys_from_path(&mut target, file.to_string_lossy().into_owned(), false).await?;
        assert_eq!(imported.imported, 5); assert_eq!(imported.skipped, 0); assert!(imported.errors.is_empty(), "{:?}",imported.errors);
        let again = import_keys_from_path(&mut target, file.to_string_lossy().into_owned(), false).await?;
        assert_eq!(again.imported, 0); assert_eq!(again.skipped, 5);
        for (kind, expected) in cases {
            let key = format!("{prefix}:{kind}");
            let actual = read_key_value(&mut target, &key, kind).await;
            if kind == "set" {
                let mut expected = expected.as_array().unwrap().clone(); let mut actual = actual.as_array().unwrap().clone();
                expected.sort_by_key(|v|v.to_string()); actual.sort_by_key(|v|v.to_string()); assert_eq!(actual,expected);
            } else { assert_eq!(actual, expected, "large {kind} full file roundtrip"); }
            let ttl: i64 = redis::cmd("TTL").arg(&key).query_async(&mut target).await.map_err(|e|e.to_string())?;
            assert!((1..=120).contains(&ttl));
            redis::cmd("DEL").arg(&key).query_async::<i64>(&mut conn).await.map_err(|e|e.to_string())?;
            redis::cmd("DEL").arg(&key).query_async::<i64>(&mut target).await.map_err(|e|e.to_string())?;
            eprintln!("large {kind}: all 10001 values/characters preserved through production file exporter/importer");
        }
        Ok(())
    }.await;
    let _ = std::fs::remove_file(&file); result.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable loopback DBTERM_TEST_REDIS_PORT; export failures preserve destination"]
async fn isolated_redis_export_failure_preserves_existing_file() {
    let port: u16 = std::env::var("DBTERM_TEST_REDIS_PORT").unwrap().parse().unwrap();
    let config: crate::models::ConnConfig = serde_json::from_value(serde_json::json!({
        "id":"redis-isolated-export-failure","name":"redis-isolated-export-failure","type":"redis",
        "host":"127.0.0.1","port":port,"useSsl":false,"createdAt":0,"updatedAt":0
    })).unwrap();
    let mut conn = super::super::open_fresh_conn(&config, None, 0).await.unwrap().conn;
    let key = format!("dbterm_export_fail_{}", uuid::Uuid::new_v4().simple());
    write_key_value(&mut conn, &key, "string", &serde_json::json!("keep-data")).await.unwrap();
    struct FailingWriter;
    impl std::io::Write for FailingWriter {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> { Err(std::io::Error::other("injected writer failure")) }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let error = export_keys_to_writer(&mut conn, &key, &mut FailingWriter, |_| {}).await.unwrap_err();
    assert!(error.contains("injected writer failure"));
    let directory = std::env::temp_dir().join(format!("dbterm-export-failure-{}",uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap(); let destination = directory.join("existing.json");
    std::fs::write(&destination,b"original export").unwrap();
    let name = format!("no_scan_{}",uuid::Uuid::new_v4().simple());
    redis::cmd("ACL").arg("SETUSER").arg(&name).arg("on").arg("nopass").arg("~*").arg("+@all").arg("-scan").query_async::<()>(&mut conn).await.unwrap();
    let mut limited_config = config.clone(); limited_config.username = Some(name.clone());
    let mut denied = super::super::open_fresh_conn(&limited_config, Some("fixture"), 0).await.unwrap().conn;
    let result = export_keys_to_path(&mut denied, &key, destination.to_str().unwrap(), |_| {}).await;
    assert!(result.unwrap_err().contains("NOPERM"),"server permission error must be returned");
    assert_eq!(std::fs::read(&destination).unwrap(),b"original export");
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(),1,"failed staged file removed");
    redis::cmd("ACL").arg("DELUSER").arg(&name).query_async::<i64>(&mut conn).await.unwrap();
    redis::cmd("DEL").arg(&key).query_async::<i64>(&mut conn).await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
#[ignore = "requires disposable loopback DBTERM_TEST_REDIS_PORT; stable snapshot prevents partial invalid import"]
async fn isolated_redis_import_snapshot_survives_source_replacement() {
    let port: u16 = std::env::var("DBTERM_TEST_REDIS_PORT").unwrap().parse().unwrap();
    let config: crate::models::ConnConfig = serde_json::from_value(serde_json::json!({
        "id":"redis-isolated-import-snapshot","name":"redis-isolated-import-snapshot","type":"redis",
        "host":"127.0.0.1","port":port,"useSsl":false,"createdAt":0,"updatedAt":0
    })).unwrap();
    let mut conn = super::super::open_fresh_conn(&config, None, 0).await.unwrap().conn;
    let prefix = format!("dbterm_snapshot_{}",uuid::Uuid::new_v4().simple());
    let source = std::env::temp_dir().join(format!("{prefix}.json"));
    let key = format!("{prefix}:valid"); let bad_key = format!("{prefix}:invalid");
    std::fs::write(&source,serde_json::to_vec(&serde_json::json!([
        {"key":key,"kind":"string","ttl":-1,"value":"original validated value"}
    ])).unwrap()).unwrap();
    let snapshot = ImportSnapshot::validated(source.to_str().unwrap()).unwrap();
    let snapshot_path = snapshot.path.clone();
    // The original path is overwritten after validation and before connecting/importing.
    let partial = format!("[{{\"key\":\"{bad_key}\",\"kind\":\"string\",\"ttl\":-1,\"value\":\"must not write\"}},");
    std::fs::write(&source,partial).unwrap();
    let result = import_keys_from_path(&mut conn,snapshot.path.to_string_lossy().into_owned(),false).await.unwrap();
    assert_eq!(result.imported,1); assert!(result.errors.is_empty());
    assert_eq!(read_key_value(&mut conn,&key,"string").await,serde_json::json!("original validated value"));
    assert!(ImportSnapshot::validated(source.to_str().unwrap()).is_err(),"invalid source must fail before database writes");
    let exists: i64 = redis::cmd("EXISTS").arg(&bad_key).query_async(&mut conn).await.unwrap();
    assert_eq!(exists,0);
    drop(snapshot); assert!(!snapshot_path.exists(),"snapshot is removed after import");
    redis::cmd("DEL").arg(&key).arg(&bad_key).query_async::<i64>(&mut conn).await.unwrap();
    std::fs::remove_file(source).unwrap();
}

#[tokio::test]
#[ignore = "requires disposable loopback DBTERM_TEST_REDIS_PORT; concurrent list/zset export snapshot"]
async fn isolated_redis_list_zset_export_uses_one_atomic_read() {
    let port: u16 = std::env::var("DBTERM_TEST_REDIS_PORT").unwrap().parse().unwrap();
    let config: crate::models::ConnConfig = serde_json::from_value(serde_json::json!({
        "id":"redis-isolated-concurrent-export","name":"redis-isolated-concurrent-export","type":"redis",
        "host":"127.0.0.1","port":port,"useSsl":false,"createdAt":0,"updatedAt":0
    })).unwrap();
    let mut conn = super::super::open_fresh_conn(&config, None, 0).await.unwrap().conn;
    let mut concurrent = super::super::open_fresh_conn(&config, None, 0).await.unwrap().conn;
    let prefix = format!("dbterm_atomic_{}",uuid::Uuid::new_v4().simple());
    let list = format!("{prefix}:list"); let zset = format!("{prefix}:zset");
    write_key_value(&mut conn,&list,"list",&serde_json::json!((0..12000).map(|i|i.to_string()).collect::<Vec<_>>())).await.unwrap();
    write_key_value(&mut conn,&zset,"zset",&serde_json::json!((0..12000).map(|i|serde_json::json!({"member":i.to_string(),"score":i as f64})).collect::<Vec<_>>())).await.unwrap();
    let running = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let flag = running.clone(); let list_key = list.clone(); let zset_key = zset.clone();
    let writer = tokio::spawn(async move {
        let mut next=12000_i64;
        while flag.load(std::sync::atomic::Ordering::Relaxed) {
            redis::Script::new("redis.call('LPOP',KEYS[1]);redis.call('RPUSH',KEYS[1],ARGV[1]);redis.call('ZPOPMIN',KEYS[2]);redis.call('ZADD',KEYS[2],ARGV[1],ARGV[1]);return 1")
                .key(&list_key).key(&zset_key).arg(next).invoke_async::<i64>(&mut concurrent).await.unwrap();
            next+=1; tokio::task::yield_now().await;
        }
    });
    let mut valid=true;
    for _ in 0..10 {
        let values=read_key_value(&mut conn,&list,"list").await;
        let numbers=values.as_array().unwrap().iter().map(|v|v.as_str().unwrap().parse::<i64>().unwrap()).collect::<Vec<_>>();
        valid &= numbers.len()==12000 && numbers.windows(2).all(|p|p[1]==p[0]+1);
        let values=read_key_value(&mut conn,&zset,"zset").await;
        let numbers=values.as_array().unwrap().iter().map(|v|v["score"].as_f64().unwrap() as i64).collect::<Vec<_>>();
        valid &= numbers.len()==12000 && numbers.windows(2).all(|p|p[1]==p[0]+1);
    }
    running.store(false,std::sync::atomic::Ordering::Relaxed);writer.await.unwrap();
    redis::cmd("DEL").arg(&list).arg(&zset).query_async::<i64>(&mut conn).await.unwrap();
    assert!(valid,"concurrent export must keep all 12000 ordered list/zset entries without page duplicates or omissions");
}
