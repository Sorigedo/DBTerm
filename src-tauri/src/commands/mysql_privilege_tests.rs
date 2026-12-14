use super::*;

#[tokio::test]
#[ignore = "requires self-created disposable loopback MySQL DBTERM_TEST_MYSQL_PORT; no saved connections"]
async fn mysql_grant_revoke_succeeds_without_reload_and_preserves_server_denials() {
    let port: u16 = std::env::var("DBTERM_TEST_MYSQL_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let base: ConnConfig = serde_json::from_value(serde_json::json!({
        "id":"privilege-isolated-test","name":"privilege-isolated-test","type":"mysql",
        "host":"127.0.0.1","port":port,"username":"root","useSsl":false,"createdAt":0,"updatedAt":0
    }))
    .unwrap();
    let (mut root, _) = mysql_connect(&base, None).await.unwrap();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let db = format!("dbterm_priv_{suffix}");
    let manager = format!("grant_{}", &suffix[..16]);
    let reader = format!("read_{}", &suffix[..16]);
    let manager_password = format!("temporary_{}", uuid::Uuid::new_v4().simple());
    let mut limited = base.clone();
    limited.username = Some(manager.clone());
    let result: Result<(), String> = async {
        sqlx::query(&format!("CREATE DATABASE {}", q_mysql(&db)))
            .execute(&mut root)
            .await
            .map_err(|e| e.to_string())?;
        sqlx::query(&format!("CREATE TABLE {}.sample(id INT)", q_mysql(&db)))
            .execute(&mut root)
            .await
            .map_err(|e| e.to_string())?;
        sqlx::query(&format!(
            "CREATE USER '{manager}'@'127.0.0.1' IDENTIFIED BY '{manager_password}'"
        ))
        .execute(&mut root)
        .await
        .map_err(|e| e.to_string())?;
        sqlx::query(&format!("CREATE USER '{reader}'@'127.0.0.1'"))
            .execute(&mut root)
            .await
            .map_err(|e| e.to_string())?;
        sqlx::query(&format!(
            "GRANT SELECT ON {}.* TO '{manager}'@'127.0.0.1' WITH GRANT OPTION",
            q_mysql(&db)
        ))
        .execute(&mut root)
        .await
        .map_err(|e| e.to_string())?;
        let (mut manager_conn, _) = mysql_connect(&limited, Some(&manager_password)).await?;
        assert!(
            sqlx::query("FLUSH PRIVILEGES")
                .execute(&mut manager_conn)
                .await
                .is_err(),
            "fixture manager must not have RELOAD/FLUSH_PRIVILEGES"
        );
        let grant = format!(
            "GRANT SELECT ON {}.sample TO '{reader}'@'127.0.0.1'",
            q_mysql(&db)
        );
        mysql_apply_privilege_sql(&limited, Some(&manager_password), &grant).await?;
        let mut reader_cfg = base.clone();
        reader_cfg.username = Some(reader.clone());
        let (mut reader_conn, _) = mysql_connect(&reader_cfg, None).await?;
        sqlx::query(&format!("SELECT * FROM {}.sample", q_mysql(&db)))
            .fetch_all(&mut reader_conn)
            .await
            .map_err(|e| e.to_string())?;
        let revoke = format!(
            "REVOKE SELECT ON {}.sample FROM '{reader}'@'127.0.0.1'",
            q_mysql(&db)
        );
        mysql_apply_privilege_sql(&limited, Some(&manager_password), &revoke).await?;
        let (mut denied_reader, _) = mysql_connect(&reader_cfg, None).await?;
        assert!(
            sqlx::query(&format!("SELECT * FROM {}.sample", q_mysql(&db)))
                .fetch_all(&mut denied_reader)
                .await
                .is_err()
        );
        let denied = format!(
            "GRANT INSERT ON {}.sample TO '{reader}'@'127.0.0.1'",
            q_mysql(&db)
        );
        assert!(
            mysql_apply_privilege_sql(&limited, Some(&manager_password), &denied)
                .await
                .is_err(),
            "a real server denial must still be returned"
        );
        Ok(())
    }
    .await;
    for statement in [
        format!("DROP USER IF EXISTS '{reader}'@'127.0.0.1'"),
        format!("DROP USER IF EXISTS '{manager}'@'127.0.0.1'"),
        format!("DROP DATABASE IF EXISTS {}", q_mysql(&db)),
    ] {
        sqlx::query(&statement).execute(&mut root).await.unwrap();
    }
    result.unwrap();
}
