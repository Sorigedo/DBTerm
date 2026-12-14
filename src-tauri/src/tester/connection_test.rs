use std::time::Duration;

use crate::{
    commands::driver::DriverRegistry,
    models::{ConnConfig, ConnType, TestResult},
};

pub(super) enum Outcome {
    Standard(Result<String, String>),
    Complete(TestResult),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Engine {
    Mysql,
    Postgres,
    Sqlite,
    Redis,
    ClickHouse,
    Mongo,
    Duckdb,
    SqlServer,
    Oracle,
}

fn engine_for(conn_type: &ConnType) -> Option<Engine> {
    match conn_type {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
            Some(Engine::Mysql)
        }
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => Some(Engine::Postgres),
        ConnType::Sqlite => Some(Engine::Sqlite),
        ConnType::Redis => Some(Engine::Redis),
        ConnType::ClickHouse => Some(Engine::ClickHouse),
        ConnType::Mongodb => Some(Engine::Mongo),
        ConnType::Duckdb => Some(Engine::Duckdb),
        ConnType::SqlServer => Some(Engine::SqlServer),
        ConnType::Oracle => Some(Engine::Oracle),
        ConnType::Ssh | ConnType::Local => None,
    }
}

pub(super) async fn test(
    config: &ConnConfig,
    password: Option<&str>,
    registry: &DriverRegistry,
) -> Option<Outcome> {
    let result = match engine_for(&config.conn_type)? {
        Engine::Mysql => Outcome::Standard(test_mysql(config, password).await),
        Engine::Postgres => Outcome::Standard(test_postgres(config, password).await),
        Engine::Sqlite => Outcome::Standard(test_sqlite(config).await),
        Engine::Redis => Outcome::Standard(test_redis(config, password).await),
        Engine::ClickHouse => {
            Outcome::Standard(crate::commands::clickhouse::test(config, password).await)
        }
        Engine::Mongo => Outcome::Standard(test_mongo(config, password).await),
        Engine::Duckdb => {
            Outcome::Complete(crate::commands::duckdb::test_connection(config, registry).await)
        }
        Engine::SqlServer => {
            Outcome::Standard(crate::commands::sqlserver::test_connection(config, password).await)
        }
        Engine::Oracle => Outcome::Complete(
            crate::commands::oracle::test_connection(config, password, registry).await,
        ),
    };
    Some(result)
}

#[derive(serde::Deserialize, Default)]
struct DbExtraCfg {
    #[serde(rename = "sslMode", default)]
    ssl_mode: String,
    #[serde(rename = "sslCa", default)]
    ssl_ca: String,
    #[serde(rename = "sslCert", default)]
    ssl_cert: String,
    #[serde(rename = "sslKey", default)]
    ssl_key: String,
    #[serde(rename = "sshTunnel", default)]
    ssh_tunnel: bool,
    #[serde(rename = "sshHost", default)]
    ssh_host: String,
    #[serde(rename = "sshPort", default)]
    ssh_port: u16,
    #[serde(rename = "sshUser", default)]
    ssh_user: String,
    #[serde(rename = "sshAuthType", default)]
    ssh_auth_type: String,
    #[serde(rename = "sshPassword", default)]
    ssh_password: String,
    #[serde(rename = "sshKeyPath", default)]
    ssh_key_path: String,
}

impl DbExtraCfg {
    fn from_config(config: &ConnConfig) -> Result<Self, String> {
        let Some(raw) = config
            .extra_json
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        else {
            return Ok(Self::default());
        };
        let value: serde_json::Value = serde_json::from_str(raw)
            .map_err(|_| "数据库连接配置格式错误，已拒绝连接".to_string())?;
        if !value.is_object() {
            return Err("数据库连接配置格式错误，已拒绝连接".into());
        }
        serde_json::from_value(value).map_err(|_| "数据库连接配置格式错误，已拒绝连接".to_string())
    }

    fn tunnel_config_with(
        &self,
        id: &str,
        lookup: impl FnOnce(&str) -> Result<Option<String>, String>,
    ) -> Result<crate::db_tunnel::DbTunnelCfg, String> {
        let password = if matches!(self.ssh_auth_type.as_str(), "agent" | "none") {
            String::new()
        } else if !self.ssh_password.is_empty() {
            self.ssh_password.clone()
        } else {
            lookup(&format!("{id}::ssh-tunnel"))
                .map_err(|_| "读取数据库 SSH 隧道凭据失败，已拒绝连接".to_string())?
                .unwrap_or_default()
        };
        Ok(crate::db_tunnel::DbTunnelCfg {
            host: self.ssh_host.clone(),
            port: self.ssh_port,
            user: self.ssh_user.clone(),
            auth_type: self.ssh_auth_type.clone(),
            password,
            key_path: self.ssh_key_path.clone(),
        })
    }
}

async fn test_mongo(config: &ConnConfig, password: Option<&str>) -> Result<String, String> {
    use mongodb::{options::ClientOptions, Client};

    let host = config.host.as_deref().unwrap_or("127.0.0.1");
    let port = config.port.unwrap_or(27017);
    let uri = match (&config.username, password) {
        (Some(user), Some(password)) if !user.is_empty() => format!(
            "mongodb://{}:{}@{}:{}/",
            urlencoding::encode(user),
            urlencoding::encode(password),
            host,
            port
        ),
        _ => format!("mongodb://{}:{}/", host, port),
    };
    let options = ClientOptions::parse(&uri)
        .await
        .map_err(|error| format!("URI 解析失败: {error}"))?;
    let client =
        Client::with_options(options).map_err(|error| format!("客户端初始化失败: {error}"))?;
    client
        .database("admin")
        .run_command(bson::doc! { "ping": 1 })
        .await
        .map_err(|error| format!("MongoDB 连接失败: {error}"))?;
    Ok(format!("MongoDB 连接成功 ({}:{})", host, port))
}

async fn test_mysql(config: &ConnConfig, password: Option<&str>) -> Result<String, String> {
    use crate::{commands::query::MySqlPwdExt, db_tunnel::DbTunnel};
    use sqlx::{mysql::MySqlConnectOptions, ConnectOptions};

    let host = config.host.as_deref().unwrap_or("127.0.0.1");
    let port = config.port.unwrap_or(3306);
    let user = config.username.as_deref().unwrap_or("root");
    let database = config.database.as_deref().unwrap_or("");
    let password = password.unwrap_or("");
    let extra = DbExtraCfg::from_config(config)?;
    let tls_mode = crate::commands::query::mysql_tls_mode(config, &extra.ssl_mode)?;

    let _tunnel;
    let (connect_host, connect_port) = if extra.ssh_tunnel {
        let tunnel_config = extra.tunnel_config_with(&config.id, crate::keychain::get_password)?;
        let tunnel = DbTunnel::open(&tunnel_config, host, port).await?;
        let local_port = tunnel.local_port;
        _tunnel = Some(tunnel);
        ("127.0.0.1".to_string(), local_port)
    } else {
        _tunnel = None;
        (host.to_string(), port)
    };

    let mut options = MySqlConnectOptions::new()
        .host(&connect_host)
        .port(connect_port)
        .username(user)
        .password_opt(password);
    if !database.is_empty() {
        options = options.database(database);
    }
    options = options.ssl_mode(tls_mode);
    if !extra.ssl_ca.is_empty() {
        options = options.ssl_ca(super::expand_home(&extra.ssl_ca));
    }
    if !extra.ssl_cert.is_empty() {
        options = options.ssl_client_cert(super::expand_home(&extra.ssl_cert));
    }
    if !extra.ssl_key.is_empty() {
        options = options.ssl_client_key(super::expand_home(&extra.ssl_key));
    }

    let mut connection = tokio::time::timeout(Duration::from_secs(10), options.connect())
        .await
        .map_err(|_| "连接超时（10 秒）".to_string())?
        .map_err(friendly_err)?;
    sqlx::query("SELECT 1")
        .execute(&mut connection)
        .await
        .map_err(|error| format!("测试查询失败: {error}"))?;

    let mut notes = Vec::new();
    if extra.ssh_tunnel {
        notes.push("SSH 隧道");
    }
    if extra.ssl_mode != "disabled" && !extra.ssl_mode.is_empty() {
        notes.push(&extra.ssl_mode);
    }
    Ok(if notes.is_empty() {
        "连接成功".to_string()
    } else {
        format!("连接成功（{}）", notes.join("  ·  "))
    })
}

async fn test_postgres(config: &ConnConfig, password: Option<&str>) -> Result<String, String> {
    use crate::db_tunnel::DbTunnel;
    use sqlx::{postgres::PgConnectOptions, ConnectOptions};

    let host = config.host.as_deref().unwrap_or("127.0.0.1");
    let port = config.port.unwrap_or(5432);
    let user = config.username.as_deref().unwrap_or("postgres");
    let database = config.database.as_deref().unwrap_or("postgres");
    let password = password.unwrap_or("");
    let extra = DbExtraCfg::from_config(config)?;
    let tls_mode = crate::commands::query::pg_tls_mode(config, &extra.ssl_mode)?;

    let _tunnel;
    let (connect_host, connect_port) = if extra.ssh_tunnel {
        let tunnel_config = extra.tunnel_config_with(&config.id, crate::keychain::get_password)?;
        let tunnel = DbTunnel::open(&tunnel_config, host, port).await?;
        let local_port = tunnel.local_port;
        _tunnel = Some(tunnel);
        ("127.0.0.1".to_string(), local_port)
    } else {
        _tunnel = None;
        (host.to_string(), port)
    };

    let mut options = PgConnectOptions::new()
        .host(&connect_host)
        .port(connect_port)
        .username(user)
        .password(password)
        .database(database)
        .ssl_mode(tls_mode);
    if !extra.ssl_ca.is_empty() {
        options = options.ssl_root_cert(super::expand_home(&extra.ssl_ca));
    }
    if !extra.ssl_cert.is_empty() {
        options = options.ssl_client_cert(super::expand_home(&extra.ssl_cert));
    }
    if !extra.ssl_key.is_empty() {
        options = options.ssl_client_key(super::expand_home(&extra.ssl_key));
    }

    let mut connection = tokio::time::timeout(Duration::from_secs(10), options.connect())
        .await
        .map_err(|_| "连接超时（10 秒）".to_string())?
        .map_err(friendly_err)?;
    sqlx::query("SELECT 1")
        .execute(&mut connection)
        .await
        .map_err(|error| format!("测试查询失败: {error}"))?;

    let mut notes = Vec::new();
    if extra.ssh_tunnel {
        notes.push("SSH 隧道");
    }
    if extra.ssl_mode != "disabled" && !extra.ssl_mode.is_empty() {
        notes.push(&extra.ssl_mode);
    }
    Ok(if notes.is_empty() {
        "连接成功".to_string()
    } else {
        format!("连接成功（{}）", notes.join("  ·  "))
    })
}

async fn test_sqlite(config: &ConnConfig) -> Result<String, String> {
    use sqlx::Connection;

    let path = config
        .file_path
        .as_deref()
        .filter(|path| !path.is_empty())
        .ok_or_else(|| "SQLite 文件路径不能为空".to_string())?;
    let url = format!("sqlite://{path}");
    let mut connection = tokio::time::timeout(
        Duration::from_secs(5),
        sqlx::sqlite::SqliteConnection::connect(&url),
    )
    .await
    .map_err(|_| "打开文件超时".to_string())?
    .map_err(|error| format!("打开数据库失败: {error}"))?;
    sqlx::query("SELECT 1")
        .execute(&mut connection)
        .await
        .map_err(|error| format!("测试查询失败: {error}"))?;
    Ok("连接成功".to_string())
}

async fn test_redis(config: &ConnConfig, password: Option<&str>) -> Result<String, String> {
    let host = config.host.as_deref().unwrap_or("127.0.0.1");
    let port = config.port.unwrap_or(6379);
    let database = config.database.as_deref().unwrap_or("0");
    let url = match password.filter(|password| !password.is_empty()) {
        Some(password) => format!(
            "redis://:{}@{}:{}/{}",
            encode(password),
            host,
            port,
            database
        ),
        None => format!("redis://{}:{}/{}", host, port, database),
    };
    let client =
        redis::Client::open(url.as_str()).map_err(|error| format!("Redis URL 无效: {error}"))?;
    let mut connection = tokio::time::timeout(
        Duration::from_secs(10),
        client.get_multiplexed_async_connection(),
    )
    .await
    .map_err(|_| "连接超时（10 秒）".to_string())?
    .map_err(friendly_err)?;
    let pong: String = redis::cmd("PING")
        .query_async(&mut connection)
        .await
        .map_err(|error| format!("PING 失败: {error}"))?;
    if pong.to_uppercase() != "PONG" {
        return Err(format!("服务端响应异常: {pong}"));
    }
    Ok("连接成功".to_string())
}

fn encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char)
            }
            byte => {
                use std::fmt::Write;
                write!(encoded, "%{byte:02X}").unwrap();
            }
        }
    }
    encoded
}

fn mask_pwd(message: String) -> String {
    if !message.contains("://") {
        return message;
    }
    if let Some(at) = message.find('@') {
        if let Some(colon) = message[..at].rfind(':') {
            let after_colon = &message[colon + 1..];
            if after_colon.starts_with("//") {
                return message;
            }
            return format!("{}[已隐藏]{}", &message[..=colon], &message[at..]);
        }
    }
    message
}

fn friendly_err(error: impl std::fmt::Display) -> String {
    let message = mask_pwd(error.to_string());
    if message.contains("Connection refused")
        || message.contains("os error 61")
        || message.contains("os error 111")
    {
        return "连接被拒绝：目标主机拒绝了 TCP 连接。\n请确认：① 数据库服务已启动  ② 端口号正确  ③ 防火墙已放行该端口".to_string();
    }
    if message.contains("timed out")
        || message.contains("os error 110")
        || message.contains("os error 60")
        || message.contains("ETIMEDOUT")
    {
        return "连接超时：无法到达目标主机。\n请确认：① IP 地址正确  ② 网络可达  ③ 防火墙/安全组已放行".to_string();
    }
    if message.contains("Access denied")
        || message.contains("access denied")
        || message.contains("password") && message.contains("denied")
    {
        return "认证失败：用户名或密码错误，或该用户没有从当前 IP 连接的权限".to_string();
    }
    if message.contains("No such host")
        || message.contains("Name or service not known")
        || message.contains("nodename nor servname")
        || message.contains("failed to lookup")
    {
        return "主机名无法解析：请检查主机地址是否拼写正确，或改用 IP 直连".to_string();
    }
    if message.contains("Unknown database") {
        let database = message.split('\'').nth(1).unwrap_or("?");
        return format!("数据库「{database}」不存在，请填写已存在的数据库名或留空");
    }
    if message.contains("SSL") || message.contains("TLS") || message.contains("certificate") {
        return format!("SSL/TLS 握手失败：{message}");
    }
    if message.contains("hostgroup") || message.contains("Max connect timeout") {
        return format!("ProxySQL 无法路由到后端数据库（hostgroup 超时）：{message}");
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(conn_type: ConnType, extra_json: &str) -> ConnConfig {
        serde_json::from_value(serde_json::json!({
            "id": "connection-test-fixture",
            "name": "fixture",
            "type": conn_type,
            "host": "127.0.0.1",
            "port": 1,
            "useSsl": false,
            "extraJson": extra_json,
            "createdAt": 0,
            "updatedAt": 0
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn mysql_and_postgres_tls_validation_happens_before_networking() {
        let mut config = fixture(ConnType::Mysql, r#"{"sslMode":"typo"}"#);
        assert!(test_mysql(&config, None)
            .await
            .unwrap_err()
            .contains("TLS 模式"));
        config.conn_type = ConnType::Postgres;
        assert!(test_postgres(&config, None)
            .await
            .unwrap_err()
            .contains("TLS 模式"));
    }

    #[test]
    fn all_database_types_route_to_a_database_strategy() {
        for (conn_type, expected) in [
            (ConnType::Mysql, Engine::Mysql),
            (ConnType::Mariadb, Engine::Mysql),
            (ConnType::Tidb, Engine::Mysql),
            (ConnType::OceanBase, Engine::Mysql),
            (ConnType::Postgres, Engine::Postgres),
            (ConnType::KingBase, Engine::Postgres),
            (ConnType::OpenGauss, Engine::Postgres),
            (ConnType::Sqlite, Engine::Sqlite),
            (ConnType::Redis, Engine::Redis),
            (ConnType::ClickHouse, Engine::ClickHouse),
            (ConnType::Mongodb, Engine::Mongo),
            (ConnType::Duckdb, Engine::Duckdb),
            (ConnType::SqlServer, Engine::SqlServer),
            (ConnType::Oracle, Engine::Oracle),
        ] {
            assert_eq!(engine_for(&conn_type), Some(expected));
        }
        assert_eq!(engine_for(&ConnType::Ssh), None);
        assert_eq!(engine_for(&ConnType::Local), None);
    }

    #[test]
    fn redis_password_encoding_preserves_url_safe_characters() {
        assert_eq!(encode("abc-_.~"), "abc-_.~");
        assert_eq!(encode("p:@/中"), "p%3A%40%2F%E4%B8%AD");
    }

    #[test]
    fn password_masking_only_changes_url_credentials() {
        assert_eq!(
            mask_pwd("mysql://user:secret@db:3306/schema".to_string()),
            "mysql://user:[已隐藏]@db:3306/schema"
        );
        assert_eq!(
            mask_pwd("ProxySQL Error:user@host".to_string()),
            "ProxySQL Error:user@host"
        );
    }

    #[tokio::test]
    async fn sqlite_missing_path_keeps_existing_error() {
        let mut config = fixture(ConnType::Sqlite, "{}");
        assert_eq!(
            test_sqlite(&config).await.unwrap_err(),
            "SQLite 文件路径不能为空"
        );
        config.file_path = Some(String::new());
        assert_eq!(
            test_sqlite(&config).await.unwrap_err(),
            "SQLite 文件路径不能为空"
        );
    }

    #[tokio::test]
    async fn malformed_tunnel_policy_is_rejected_before_connecting() {
        for extra in [
            r#"{"sshTunnel":true,"sshPort":"bad"}"#,
            r#"{"sshTunnel":true,"sshPassword":42}"#,
        ] {
            let config = fixture(ConnType::Mysql, extra);
            let mysql = test_mysql(&config, None).await.unwrap_err();
            assert!(mysql.contains("配置格式错误"), "{mysql}");
            let mut postgres_config = config.clone();
            postgres_config.conn_type = ConnType::Postgres;
            let postgres = test_postgres(&postgres_config, None).await.unwrap_err();
            assert!(postgres.contains("配置格式错误"), "{postgres}");
        }
    }

    #[test]
    fn malformed_policy_objects_reject_without_losing_defaults() {
        for raw in ["[]", "null", "{", r#"{"sshTunnel":"true"}"#] {
            assert!(DbExtraCfg::from_config(&fixture(ConnType::Mysql, raw)).is_err());
        }
        for raw in ["", "  ", "{}"] {
            assert!(DbExtraCfg::from_config(&fixture(ConnType::Mysql, raw)).is_ok());
        }
    }

    #[test]
    fn extra_config_defaults_are_preserved() {
        let config: DbExtraCfg = serde_json::from_str("{}").unwrap();
        assert_eq!(config.ssl_mode, "");
        assert!(!config.ssh_tunnel);
        assert_eq!(config.ssh_port, 0);
    }

    #[test]
    fn extra_config_ssh_tunnel_fields_are_preserved() {
        let config: DbExtraCfg = serde_json::from_str(
            r#"{
                "sshTunnel": true,
                "sshHost": "jump.example.com",
                "sshPort": 22,
                "sshUser": "admin",
                "sshAuthType": "password"
            }"#,
        )
        .unwrap();
        assert!(config.ssh_tunnel);
        assert_eq!(config.ssh_host, "jump.example.com");
        assert_eq!(config.ssh_port, 22);
        assert_eq!(config.ssh_user, "admin");
        assert_eq!(config.ssh_auth_type, "password");
    }

    #[test]
    fn extra_config_ssl_fields_are_preserved() {
        let config: DbExtraCfg = serde_json::from_str(
            r#"{
                "sslMode": "require",
                "sslCa": "/path/to/ca.pem",
                "sslCert": "/path/to/cert.pem",
                "sslKey": "/path/to/key.pem"
            }"#,
        )
        .unwrap();
        assert_eq!(config.ssl_mode, "require");
        assert_eq!(config.ssl_ca, "/path/to/ca.pem");
        assert_eq!(config.ssl_cert, "/path/to/cert.pem");
        assert_eq!(config.ssl_key, "/path/to/key.pem");
    }

    #[test]
    fn tunnel_password_lookup_keeps_authentication_policy() {
        let config = DbExtraCfg {
            ssh_auth_type: "password".into(),
            ..Default::default()
        };
        let tunnel = config
            .tunnel_config_with("r20", |key| {
                assert_eq!(key, "r20::ssh-tunnel");
                Ok(Some("fixture secret".into()))
            })
            .unwrap();
        assert_eq!(tunnel.password, "fixture secret");
        assert!(config
            .tunnel_config_with("r20", |_| Err("backend failure".into()))
            .is_err());

        let inline_config = DbExtraCfg {
            ssh_auth_type: "password".into(),
            ssh_password: "inline secret".into(),
            ..Default::default()
        };
        assert_eq!(
            inline_config
                .tunnel_config_with("r20", |_| panic!("stored password takes precedence"))
                .unwrap()
                .password,
            "inline secret"
        );

        for auth_type in ["agent", "none"] {
            let config = DbExtraCfg {
                ssh_auth_type: auth_type.into(),
                ..Default::default()
            };
            assert!(config
                .tunnel_config_with("r20", |_| panic!("credential lookup must not run"))
                .unwrap()
                .password
                .is_empty());
        }
    }
}
