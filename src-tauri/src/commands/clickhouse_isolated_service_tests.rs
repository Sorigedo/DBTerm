//! Explicit disposable service coverage through the production query helper.
use super::*;

#[tokio::test]
#[ignore = "requires disposable loopback DBTERM_TEST_CH_TCP_PORT and DBTERM_TEST_CH_HTTP_PORT"]
async fn isolated_clickhouse_tcp_http_crud_and_cache_invalidation() {
    let tcp_port: u16 = std::env::var("DBTERM_TEST_CH_TCP_PORT").unwrap().parse().unwrap();
    let http_port: u16 = std::env::var("DBTERM_TEST_CH_HTTP_PORT").unwrap().parse().unwrap();
    let database = format!("dbterm_isolated_{}", uuid::Uuid::new_v4().simple());
    let tcp: ConnConfig = serde_json::from_value(serde_json::json!({
        "id":format!("ch-tcp-{database}"),"name":"clickhouse-isolated-service-test","type":"clickHouse",
        "host":"127.0.0.1","port":tcp_port,"username":"default","useSsl":false,"createdAt":0,"updatedAt":0
    })).unwrap();
    let mut http = tcp.clone();
    http.id = format!("ch-http-{database}"); http.port = Some(http_port);
    http.extra_json = Some(serde_json::json!({"chProtocol":"http"}).to_string());
    query(&tcp, None, &format!("CREATE DATABASE {database}")).await.unwrap();
    let result: Result<(), String> = async {
        query(&tcp, None, &format!("CREATE TABLE {database}.sample (id UInt32, label String) ENGINE=Memory")).await?;
        query(&http, None, &format!("INSERT INTO {database}.sample VALUES (1,'中文'),(2,'two')")).await?;
        for config in [&tcp, &http] {
            let rows = query(config, None, &format!("SELECT id,label FROM {database}.sample ORDER BY id")).await?;
            assert_eq!(rows.rows.len(), 2); assert_eq!(rows.rows[0][1].as_deref(), Some("中文"));
            assert!(schemas(config, None).await?.contains(&database));
            assert_eq!(tables(config, None, &database).await?.len(), 1);
            assert_eq!(columns(config, None, &database, "sample").await?.len(), 2);
        }
        super::super::clickhouse_tcp::invalidate(&tcp.id);
        invalidate_client(&http.id);
        for config in [&tcp, &http] {
            let count = query(config, None, &format!("SELECT count() AS n FROM {database}.sample")).await?;
            assert_eq!(count.rows[0][0].as_deref(), Some("2"));
        }
        Ok(())
    }.await;
    query(&tcp, None, &format!("DROP DATABASE IF EXISTS {database}")).await.unwrap();
    super::super::clickhouse_tcp::invalidate(&tcp.id); invalidate_client(&http.id);
    result.unwrap();
}
