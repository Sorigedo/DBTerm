use super::super::*;

#[path = "users/mysql.rs"]
mod mysql;
#[path = "users/postgres.rs"]
mod postgres;
#[cfg(test)]
#[path = "users/strategy_tests.rs"]
mod strategy_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UserStrategy {
    Mysql,
    Mariadb,
    Tidb,
    OceanBase,
    Postgres,
    KingBase,
    OpenGauss,
    Unsupported,
}

fn strategy_for_conn_type(conn_type: &ConnType) -> UserStrategy {
    match conn_type {
        ConnType::Mysql => UserStrategy::Mysql,
        ConnType::Mariadb => UserStrategy::Mariadb,
        ConnType::Tidb => UserStrategy::Tidb,
        ConnType::OceanBase => UserStrategy::OceanBase,
        ConnType::Postgres => UserStrategy::Postgres,
        ConnType::KingBase => UserStrategy::KingBase,
        ConnType::OpenGauss => UserStrategy::OpenGauss,
        ConnType::Local
        | ConnType::Ssh
        | ConnType::Sqlite
        | ConnType::Redis
        | ConnType::Mongodb
        | ConnType::ClickHouse
        | ConnType::Duckdb
        | ConnType::SqlServer
        | ConnType::Oracle => UserStrategy::Unsupported,
    }
}

impl UserStrategy {
    async fn create_user(
        self,
        cfg: &ConnConfig,
        pwd: Option<&str>,
        username: &str,
        host: &str,
        password: &str,
    ) -> Result<(), String> {
        match self {
            Self::Mysql => mysql::create_user(cfg, pwd, username, host, password).await,
            Self::Mariadb => mysql::create_user(cfg, pwd, username, host, password).await,
            Self::Tidb => mysql::create_user(cfg, pwd, username, host, password).await,
            Self::OceanBase => mysql::create_user(cfg, pwd, username, host, password).await,
            Self::Postgres => postgres::create_user(cfg, pwd, username, password).await,
            Self::KingBase => postgres::create_user(cfg, pwd, username, password).await,
            Self::OpenGauss => postgres::create_user(cfg, pwd, username, password).await,
            Self::Unsupported => Err("不支持的连接类型".into()),
        }
    }

    async fn drop_user(
        self,
        cfg: &ConnConfig,
        pwd: Option<&str>,
        username: &str,
        host: &str,
    ) -> Result<(), String> {
        match self {
            Self::Mysql => mysql::drop_user(cfg, pwd, username, host).await,
            Self::Mariadb => mysql::drop_user(cfg, pwd, username, host).await,
            Self::Tidb => mysql::drop_user(cfg, pwd, username, host).await,
            Self::OceanBase => mysql::drop_user(cfg, pwd, username, host).await,
            Self::Postgres => postgres::drop_user(cfg, pwd, username).await,
            Self::KingBase => postgres::drop_user(cfg, pwd, username).await,
            Self::OpenGauss => postgres::drop_user(cfg, pwd, username).await,
            Self::Unsupported => Err("不支持的连接类型".into()),
        }
    }

    async fn grant_privilege(
        self,
        cfg: &ConnConfig,
        pwd: Option<&str>,
        username: &str,
        host: &str,
        privilege: &str,
        target: &str,
        with_grant: bool,
    ) -> Result<String, String> {
        match self {
            Self::Mysql => {
                mysql::grant_privilege(cfg, pwd, username, host, privilege, target, with_grant)
                    .await
            }
            Self::Mariadb => {
                mysql::grant_privilege(cfg, pwd, username, host, privilege, target, with_grant)
                    .await
            }
            Self::Tidb => {
                mysql::grant_privilege(cfg, pwd, username, host, privilege, target, with_grant)
                    .await
            }
            Self::OceanBase => {
                mysql::grant_privilege(cfg, pwd, username, host, privilege, target, with_grant)
                    .await
            }
            Self::Postgres => {
                postgres::grant_privilege(cfg, pwd, username, privilege, target, with_grant).await
            }
            Self::KingBase => {
                postgres::grant_privilege(cfg, pwd, username, privilege, target, with_grant).await
            }
            Self::OpenGauss => {
                postgres::grant_privilege(cfg, pwd, username, privilege, target, with_grant).await
            }
            Self::Unsupported => Err("不支持的连接类型".into()),
        }
    }

    async fn set_user_lock(
        self,
        cfg: &ConnConfig,
        pwd: Option<&str>,
        username: &str,
        host: &str,
        locked: bool,
    ) -> Result<(), String> {
        match self {
            Self::Mysql => mysql::set_user_lock(cfg, pwd, username, host, locked).await,
            Self::Mariadb => mysql::set_user_lock(cfg, pwd, username, host, locked).await,
            Self::Tidb => mysql::set_user_lock(cfg, pwd, username, host, locked).await,
            Self::OceanBase => mysql::set_user_lock(cfg, pwd, username, host, locked).await,
            Self::Postgres => postgres::set_user_lock(cfg, pwd, username, locked).await,
            Self::KingBase => postgres::set_user_lock(cfg, pwd, username, locked).await,
            Self::OpenGauss => postgres::set_user_lock(cfg, pwd, username, locked).await,
            Self::Unsupported => Err("不支持的连接类型".into()),
        }
    }

    async fn revoke_privilege(
        self,
        cfg: &ConnConfig,
        pwd: Option<&str>,
        username: &str,
        host: &str,
        privilege: &str,
        target: &str,
    ) -> Result<String, String> {
        match self {
            Self::Mysql => {
                mysql::revoke_privilege(cfg, pwd, username, host, privilege, target).await
            }
            Self::Mariadb => {
                mysql::revoke_privilege(cfg, pwd, username, host, privilege, target).await
            }
            Self::Tidb => {
                mysql::revoke_privilege(cfg, pwd, username, host, privilege, target).await
            }
            Self::OceanBase => {
                mysql::revoke_privilege(cfg, pwd, username, host, privilege, target).await
            }
            Self::Postgres => {
                postgres::revoke_privilege(cfg, pwd, username, privilege, target).await
            }
            Self::KingBase => {
                postgres::revoke_privilege(cfg, pwd, username, privilege, target).await
            }
            Self::OpenGauss => {
                postgres::revoke_privilege(cfg, pwd, username, privilege, target).await
            }
            Self::Unsupported => Err("不支持的连接类型".into()),
        }
    }

    async fn change_password(
        self,
        cfg: &ConnConfig,
        pwd: Option<&str>,
        username: &str,
        host: &str,
        new_password: &str,
    ) -> Result<(), String> {
        match self {
            Self::Mysql => mysql::change_password(cfg, pwd, username, host, new_password).await,
            Self::Mariadb => mysql::change_password(cfg, pwd, username, host, new_password).await,
            Self::Tidb => mysql::change_password(cfg, pwd, username, host, new_password).await,
            Self::OceanBase => mysql::change_password(cfg, pwd, username, host, new_password).await,
            Self::Postgres => postgres::change_password(cfg, pwd, username, new_password).await,
            Self::KingBase => postgres::change_password(cfg, pwd, username, new_password).await,
            Self::OpenGauss => postgres::change_password(cfg, pwd, username, new_password).await,
            Self::Unsupported => Err("不支持的连接类型".into()),
        }
    }
}

pub(in crate::commands::db_extra) async fn db_create_user_impl(
    id: String,
    username: String,
    host: String,
    password: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    validate_username(&username)?;
    validate_host(&host)?;
    if password.is_empty() {
        return Err("密码不能为空".to_string());
    }
    let (cfg, pwd) = load_conn(&id, &storage).await?;
    ensure_writable(&cfg)?;
    strategy_for_conn_type(&cfg.conn_type)
        .create_user(&cfg, pwd.as_deref(), &username, &host, &password)
        .await
}

pub(in crate::commands::db_extra) async fn db_drop_user_impl(
    id: String,
    username: String,
    host: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    validate_username(&username)?;
    validate_host(&host)?;
    let (cfg, pwd) = load_conn(&id, &storage).await?;
    ensure_writable(&cfg)?;
    strategy_for_conn_type(&cfg.conn_type)
        .drop_user(&cfg, pwd.as_deref(), &username, &host)
        .await
}

pub(in crate::commands::db_extra) async fn db_grant_privilege_impl(
    id: String,
    username: String,
    host: String,
    privilege: String,
    target: String,
    grant_option: Option<bool>,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    validate_username(&username)?;
    validate_host(&host)?;
    if privilege.contains(';') || privilege.contains('\'') {
        return Err("权限包含非法字符".into());
    }
    if target.contains(';') || target.contains('\'') {
        return Err("目标包含非法字符".into());
    }
    let with_grant = grant_option.unwrap_or(false);
    let (cfg, pwd) = load_conn(&id, &storage).await?;
    ensure_writable(&cfg)?;
    strategy_for_conn_type(&cfg.conn_type)
        .grant_privilege(
            &cfg,
            pwd.as_deref(),
            &username,
            &host,
            &privilege,
            &target,
            with_grant,
        )
        .await
}

pub(in crate::commands::db_extra) async fn db_set_user_lock_impl(
    id: String,
    username: String,
    host: String,
    locked: bool,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    validate_username(&username)?;
    validate_host(&host)?;
    let (cfg, pwd) = load_conn(&id, &storage).await?;
    ensure_writable(&cfg)?;
    strategy_for_conn_type(&cfg.conn_type)
        .set_user_lock(&cfg, pwd.as_deref(), &username, &host, locked)
        .await
}

pub(in crate::commands::db_extra) async fn db_revoke_privilege_impl(
    id: String,
    username: String,
    host: String,
    privilege: String,
    target: String,
    storage: State<'_, StorageState>,
) -> Result<String, String> {
    validate_username(&username)?;
    validate_host(&host)?;
    if privilege.contains(';') || privilege.contains('\'') {
        return Err("权限包含非法字符".into());
    }
    if target.contains(';') || target.contains('\'') {
        return Err("目标包含非法字符".into());
    }
    let (cfg, pwd) = load_conn(&id, &storage).await?;
    ensure_writable(&cfg)?;
    strategy_for_conn_type(&cfg.conn_type)
        .revoke_privilege(&cfg, pwd.as_deref(), &username, &host, &privilege, &target)
        .await
}

pub(in crate::commands::db_extra) async fn db_change_password_impl(
    id: String,
    username: String,
    host: String,
    new_password: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    validate_username(&username)?;
    validate_host(&host)?;
    if new_password.is_empty() {
        return Err("新密码不能为空".to_string());
    }
    let (cfg, pwd) = load_conn(&id, &storage).await?;
    ensure_writable(&cfg)?;
    strategy_for_conn_type(&cfg.conn_type)
        .change_password(&cfg, pwd.as_deref(), &username, &host, &new_password)
        .await
}

#[cfg(test)]
pub(in crate::commands) async fn mysql_apply_privilege_sql(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
) -> Result<(), String> {
    mysql::apply_privilege_sql(config, password, sql).await
}
