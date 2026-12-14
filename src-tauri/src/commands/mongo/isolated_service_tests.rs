//! Actual MongoDB helper and driver tests; command wrappers are not claimed here.
use super::*;
use bson::{doc, Document};

#[test]
fn mongo_native_support_boundary_keeps_mongodb_identity_and_driver_config() {
    let conn_type = crate::models::ConnType::Mongodb;
    assert_eq!(serde_json::to_value(&conn_type).unwrap(), "mongodb");
    assert_eq!(conn_type.default_port(), 27017);

    let config = ConnConfig {
        id: "mongo-support-matrix".into(),
        name: "MongoDB support matrix".into(),
        conn_type,
        host: Some("127.0.0.1".into()),
        port: Some(27017),
        username: None,
        database: None,
        file_path: None,
        ssh_key_path: None,
        use_ssl: false,
        created_at: 0,
        updated_at: 0,
        color: None,
        extra_json: Some(r#"{"mongoUri":"mongodb://localhost/?directConnection=true","authMechanism":"SCRAM-SHA-256"}"#.into()),
        read_only: None,
        env_label: None,
    };
    let driver_cfg = MongoConnCfg::from_config(&config);
    assert_eq!(
        driver_cfg.mongo_uri,
        "mongodb://localhost/?directConnection=true"
    );
    assert_eq!(driver_cfg.auth_mechanism, "SCRAM-SHA-256");
}

#[tokio::test]
#[ignore = "requires disposable loopback DBTERM_TEST_MONGO_PORT; no saved connections"]
async fn isolated_mongo_real_connection_cache_crud_and_release() {
    let port: u16 = std::env::var("DBTERM_TEST_MONGO_PORT").unwrap().parse().unwrap();
    let id = format!("mongo-isolated-{}", uuid::Uuid::new_v4().simple());
    let database = format!("dbterm_isolated_{}", uuid::Uuid::new_v4().simple());
    let config: ConnConfig = serde_json::from_value(serde_json::json!({
        "id":id,"name":"mongo-isolated-service-test","type":"mongodb",
        "host":"127.0.0.1","port":port,"useSsl":false,"createdAt":0,"updatedAt":0
    })).unwrap();
    let mut config = config;
    config.extra_json = Some(serde_json::json!({"mongoUri":format!("mongodb://127.0.0.1:{port}/?directConnection=true&appName={id}")}).to_string());
    let observer = Client::with_uri_str(format!("mongodb://127.0.0.1:{port}/?directConnection=true&maxPoolSize=1&appName=dbterm-isolated-observer")).await.unwrap();
    async fn owned_connections(client: &Client, app_name: &str) -> i64 {
        let status = client.database("admin").run_command(doc! {"currentOp":1,"$all":true}).await.unwrap();
        status.get_array("inprog").unwrap().iter().filter(|item| {
            item.as_document().and_then(|d|d.get_document("clientMetadata").ok())
                .and_then(|d|d.get_document("application").ok()).and_then(|d|d.get_str("name").ok()) == Some(app_name)
        }).count() as i64
    }
    async fn connection_count(client: &Client) -> i64 {
        let status = client.database("admin").run_command(doc! {"serverStatus":1}).await.unwrap();
        let connections = status.get_document("connections").unwrap();
        match connections.get("current").unwrap() {
            bson::Bson::Int32(v) => *v as i64, bson::Bson::Int64(v) => *v,
            other => panic!("unexpected connection count: {other:?}"),
        }
    }
    // The observer starts its own monitoring sockets asynchronously after ping.
    // Let those settle before comparing another client's actual socket lifetime.
    let mut baseline = connection_count(&observer).await;
    for _ in 0..10 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        baseline = baseline.max(connection_count(&observer).await);
    }
    let pool: MongoPool = Arc::new(Mutex::new(HashMap::new()));
    let client = get_client(&id, &pool, &config, None).await.unwrap();
    let active = connection_count(&observer).await;
    let owned = owned_connections(&observer,&id).await;
    eprintln!("Mongo socket baseline={baseline}, active={active}, owned={owned}");
    assert!(owned > 0, "the unique appName must identify the production client's sockets");
    assert!(active > baseline, "test client has real sockets: baseline={baseline}, active={active}");
    assert_eq!(pool.lock().await.len(), 1);
    for _ in 0..10 {
        let cached = get_client(&id, &pool, &config, None).await.unwrap();
        cached.database("admin").run_command(doc! {"ping":1}).await.unwrap();
        assert_eq!(pool.lock().await.len(), 1, "reuse must not add cached entries");
    }
    let collection = client.database(&database).collection::<Document>("sample");
    let oid = bson::oid::ObjectId::new();
    collection.insert_one(doc! {"_id":oid,"name":"中文","count":1_i32}).await.unwrap();
    let initial = collection.find_one(doc! {"_id":oid}).await.unwrap().unwrap();
    assert_eq!(initial.get_str("name").unwrap(), "中文");
    assert_eq!(collection.update_one(doc! {"_id":oid}, doc! {"$set":{"count":2_i32}}).await.unwrap().modified_count, 1);
    assert_eq!(collection.find_one(doc! {"_id":oid}).await.unwrap().unwrap().get_i32("count").unwrap(), 2);
    let docs = (0..1000_i32).map(|i| doc! {"_id":i,"payload":"x".repeat(1024)}).collect::<Vec<_>>();
    assert_eq!(collection.insert_many(docs).await.unwrap().inserted_ids.len(), 1000);
    assert_eq!(collection.count_documents(doc! {}).await.unwrap(), 1001);
    assert_eq!(collection.delete_one(doc! {"_id":oid}).await.unwrap().deleted_count, 1);
    client.database(&database).drop().await.unwrap();
    drop(collection);
    pool.lock().await.remove(&id);
    assert!(pool.lock().await.is_empty());
    drop(client);
    let mut released = false;
    let mut remaining = 0;
    for _ in 0..1500 {
        remaining = connection_count(&observer).await;
        if owned_connections(&observer,&id).await == 0 { released = true; break; }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(released, "removing the cached entry and dropping the last client must close its real sockets: baseline={baseline}, active={active}, remaining={remaining}");
    observer.shutdown().await;
}
