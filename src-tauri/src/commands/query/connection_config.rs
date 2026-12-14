use crate::models::ConnConfig;
use std::time::Duration;

/// Parsed database-specific options shared by the engine connection strategies.
#[derive(serde::Deserialize, Default)]
pub(super) struct DbConnCfg {
    #[serde(rename = "connectTimeout", default)]
    pub(super) connect_timeout: u64,
    #[serde(rename = "encoding", default)]
    pub(super) encoding: String,
    #[serde(rename = "initSql", default)]
    pub(super) init_sql: String,
    #[serde(rename = "sslMode", default)]
    pub(super) ssl_mode: String,
    #[serde(rename = "sslCa", default)]
    pub(super) ssl_ca: String,
    #[serde(rename = "sslCert", default)]
    pub(super) ssl_cert: String,
    #[serde(rename = "sslKey", default)]
    pub(super) ssl_key: String,
    #[serde(rename = "sshTunnel", default)]
    pub(super) ssh_tunnel: bool,
    #[serde(rename = "sshHost", default)]
    pub(super) ssh_host: String,
    #[serde(rename = "sshPort", default)]
    pub(super) ssh_port: u16,
    #[serde(rename = "sshUser", default)]
    pub(super) ssh_user: String,
    #[serde(rename = "sshAuthType", default)]
    pub(super) ssh_auth_type: String,
    #[serde(rename = "sshPassword", default)]
    pub(super) ssh_password: String,
    #[serde(rename = "sshKeyPath", default)]
    pub(super) ssh_key_path: String,
    #[serde(rename = "sqliteReadonly", default)]
    pub(super) sqlite_readonly: bool,
    #[serde(rename = "sqliteBusyTimeout", default)]
    pub(super) sqlite_busy_timeout: u32,
    #[serde(rename = "sqliteForeignKeys", default = "default_true")]
    pub(super) sqlite_foreign_keys: bool,
    #[serde(rename = "sqliteImmutable", default)]
    pub(super) sqlite_immutable: bool,
    #[serde(rename = "pgSearchPath", default)]
    pub(super) pg_search_path: String,
    #[serde(rename = "pgAppName", default)]
    pub(super) pg_app_name: String,
}

fn default_true() -> bool {
    true
}

impl DbConnCfg {
    pub(super) fn from_config(c: &ConnConfig) -> Result<Self, String> {
        let Some(raw) = c.extra_json.as_deref().filter(|s| !s.trim().is_empty()) else {
            return Ok(Self::default());
        };
        let error = || "数据库连接配置格式错误，已拒绝连接；请检查连接设置".to_string();
        let value: serde_json::Value = serde_json::from_str(raw).map_err(|_| error())?;
        if !value.is_object() {
            return Err(error());
        }
        serde_json::from_value(value).map_err(|_| error())
    }

    pub(super) fn timeout(&self) -> Duration {
        Duration::from_secs(if self.connect_timeout == 0 {
            30
        } else {
            self.connect_timeout.clamp(3, 300)
        })
    }

    pub(super) fn tunnel_password(&self, conn_id: &str) -> Result<String, String> {
        self.tunnel_password_with(conn_id, crate::keychain::get_password)
    }

    pub(super) fn tunnel_password_with(
        &self,
        conn_id: &str,
        lookup: impl FnOnce(&str) -> Result<Option<String>, String>,
    ) -> Result<String, String> {
        if matches!(self.ssh_auth_type.as_str(), "agent" | "none") {
            return Ok(String::new());
        }
        if !self.ssh_password.is_empty() {
            return Ok(self.ssh_password.clone());
        }
        lookup(&format!("{conn_id}::ssh-tunnel"))
            .map(|password| password.unwrap_or_default())
            .map_err(|_| {
                "读取数据库 SSH 隧道凭据失败，已拒绝连接；请检查凭据存储后重试".to_string()
            })
    }
}
