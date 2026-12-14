use super::super::*;

mod mysql;
mod postgres;

#[cfg(test)]
#[path = "replication/strategy_tests.rs"]
mod strategy_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Engine {
    Mysql,
    Mariadb,
    Tidb,
    OceanBase,
    Postgres,
    KingBase,
    OpenGauss,
    Sqlite,
    Duckdb,
}

fn route_sql_engine(conn_type: &ConnType) -> Option<Engine> {
    match conn_type {
        ConnType::Mysql => Some(Engine::Mysql),
        ConnType::Mariadb => Some(Engine::Mariadb),
        ConnType::Tidb => Some(Engine::Tidb),
        ConnType::OceanBase => Some(Engine::OceanBase),
        ConnType::Postgres => Some(Engine::Postgres),
        ConnType::KingBase => Some(Engine::KingBase),
        ConnType::OpenGauss => Some(Engine::OpenGauss),
        ConnType::Local
        | ConnType::Ssh
        | ConnType::Sqlite
        | ConnType::Redis
        | ConnType::ClickHouse
        | ConnType::Mongodb
        | ConnType::Duckdb
        | ConnType::SqlServer
        | ConnType::Oracle => None,
    }
}

fn route_replication_status(conn_type: &ConnType) -> Option<Engine> {
    route_sql_engine(conn_type)
}

fn route_backup_integrity(conn_type: &ConnType) -> Option<Engine> {
    match conn_type {
        ConnType::Sqlite => Some(Engine::Sqlite),
        ConnType::Duckdb => Some(Engine::Duckdb),
        _ => route_sql_engine(conn_type),
    }
}

fn route_list_sequences(conn_type: &ConnType) -> Option<Engine> {
    route_sql_engine(conn_type)
}

fn route_set_auto_increment(conn_type: &ConnType) -> Option<Engine> {
    route_sql_engine(conn_type)
}

fn route_list_partitions(conn_type: &ConnType) -> Option<Engine> {
    route_sql_engine(conn_type)
}

fn route_drop_partition(conn_type: &ConnType) -> Option<Engine> {
    route_sql_engine(conn_type)
}

fn route_truncate_partition(conn_type: &ConnType) -> Option<Engine> {
    route_sql_engine(conn_type)
}

impl Engine {
    async fn replication_status(
        self,
        config: &ConnConfig,
        password: Option<&str>,
    ) -> Result<ReplicationStatus, String> {
        match self {
            Self::Mysql | Self::Mariadb | Self::Tidb | Self::OceanBase => {
                mysql::replication_status(config, password).await
            }
            Self::Postgres | Self::KingBase | Self::OpenGauss => {
                postgres::replication_status(config, password).await
            }
            Self::Sqlite | Self::Duckdb => Err("不支持的连接类型".into()),
        }
    }

    async fn backup_table_count(
        self,
        config: &ConnConfig,
        password: Option<&str>,
        schema: &str,
        table: &str,
        duck_pool: &DuckPool,
        registry: &crate::commands::driver::DriverRegistry,
    ) -> Result<i64, String> {
        get_table_count(config, password, schema, table, duck_pool, registry).await
    }

    async fn list_sequences(
        self,
        config: &ConnConfig,
        password: Option<&str>,
        schema: &str,
    ) -> Result<Vec<SequenceInfo>, String> {
        match self {
            Self::Mysql | Self::Mariadb | Self::Tidb | Self::OceanBase => {
                mysql::list_sequences(config, password, schema).await
            }
            Self::Postgres | Self::KingBase | Self::OpenGauss => {
                postgres::list_sequences(config, password, schema).await
            }
            Self::Sqlite | Self::Duckdb => Err("不支持的连接类型".into()),
        }
    }

    async fn set_auto_increment(
        self,
        config: &ConnConfig,
        password: Option<&str>,
        schema: &str,
        table: &str,
        value: i64,
    ) -> Result<(), String> {
        match self {
            Self::Mysql | Self::Mariadb | Self::Tidb | Self::OceanBase => {
                mysql::set_auto_increment(config, password, schema, table, value).await
            }
            Self::Postgres | Self::KingBase | Self::OpenGauss => {
                postgres::set_auto_increment(config, password, schema, table, value).await
            }
            Self::Sqlite | Self::Duckdb => Err("不支持的连接类型".into()),
        }
    }

    async fn list_partitions(
        self,
        config: &ConnConfig,
        password: Option<&str>,
        schema: &str,
        table: &str,
    ) -> Result<Vec<PartitionInfo>, String> {
        match self {
            Self::Mysql | Self::Mariadb | Self::Tidb | Self::OceanBase => {
                mysql::list_partitions(config, password, schema, table).await
            }
            Self::Postgres | Self::KingBase | Self::OpenGauss => {
                postgres::list_partitions(config, password, schema, table).await
            }
            Self::Sqlite | Self::Duckdb => Err("不支持的连接类型".into()),
        }
    }

    async fn drop_partition(
        self,
        config: &ConnConfig,
        password: Option<&str>,
        schema: &str,
        table: &str,
        partition_name: &str,
    ) -> Result<(), String> {
        match self {
            Self::Mysql | Self::Mariadb | Self::Tidb | Self::OceanBase => {
                mysql::drop_partition(config, password, schema, table, partition_name).await
            }
            Self::Postgres | Self::KingBase | Self::OpenGauss => {
                postgres::drop_partition(config, password, schema, partition_name).await
            }
            Self::Sqlite | Self::Duckdb => Err("不支持的连接类型".into()),
        }
    }

    async fn truncate_partition(
        self,
        config: &ConnConfig,
        password: Option<&str>,
        schema: &str,
        table: &str,
        partition_name: &str,
    ) -> Result<(), String> {
        match self {
            Self::Mysql | Self::Mariadb | Self::Tidb | Self::OceanBase => {
                mysql::truncate_partition(config, password, schema, table, partition_name).await
            }
            Self::Postgres | Self::KingBase | Self::OpenGauss => {
                postgres::truncate_partition(config, password, schema, partition_name).await
            }
            Self::Sqlite | Self::Duckdb => Err("不支持的连接类型".into()),
        }
    }
}

pub(in crate::commands::db_extra) async fn db_replication_status_impl(
    id: String,
    storage: State<'_, StorageState>,
) -> Result<ReplicationStatus, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    match route_replication_status(&config.conn_type) {
        Some(engine) => {
            engine
                .replication_status(&config, password.as_deref())
                .await
        }
        None => Err("不支持的连接类型".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_backup_integrity_impl(
    id: String,
    schema: String,
    backup_path: String,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, crate::commands::driver::DriverRegistry>,
) -> Result<Vec<BackupIntegrityItem>, String> {
    validate_path(&backup_path)?;
    let content =
        std::fs::read_to_string(&backup_path).map_err(|e| format!("无法读取备份文件: {e}"))?;

    let mut backup_counts: std::collections::HashMap<String, i64> =
        std::collections::HashMap::new();
    for line in content.lines() {
        let upper = line.trim_start().to_ascii_uppercase();
        if upper.starts_with("INSERT INTO ") {
            if let Some(rest) = upper.strip_prefix("INSERT INTO ") {
                let table = rest
                    .trim_start_matches('`')
                    .trim_start_matches('"')
                    .split(|c: char| c == '`' || c == '"' || c == ' ' || c == '(')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if !table.is_empty() {
                    *backup_counts.entry(table).or_insert(0) += 1;
                }
            }
        }
    }

    if backup_counts.is_empty() {
        return Ok(vec![]);
    }

    let (config, password) = load_conn(&id, &storage).await?;
    let mut results = Vec::new();
    for (table, backup_count) in &backup_counts {
        let db_count = match route_backup_integrity(&config.conn_type) {
            Some(engine) => {
                engine
                    .backup_table_count(
                        &config,
                        password.as_deref(),
                        &schema,
                        table,
                        &duck_pool,
                        &registry,
                    )
                    .await
            }
            None => {
                get_table_count(
                    &config,
                    password.as_deref(),
                    &schema,
                    table,
                    &duck_pool,
                    &registry,
                )
                .await
            }
        };
        results.push(match db_count {
            Ok(count) => BackupIntegrityItem {
                table: table.clone(),
                db_count: count,
                backup_count: *backup_count,
                match_ok: count == *backup_count,
                error: None,
            },
            Err(error) => BackupIntegrityItem {
                table: table.clone(),
                db_count: -1,
                backup_count: *backup_count,
                match_ok: false,
                error: Some(error),
            },
        });
    }
    results.sort_by(|a, b| a.table.cmp(&b.table));
    Ok(results)
}

pub(in crate::commands::db_extra) async fn db_list_sequences_impl(
    id: String,
    schema: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<SequenceInfo>, String> {
    let (config, password) = load_conn(&id, &storage).await?;
    match route_list_sequences(&config.conn_type) {
        Some(engine) => {
            engine
                .list_sequences(&config, password.as_deref(), &schema)
                .await
        }
        None => Err("不支持的连接类型".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_set_auto_increment_impl(
    id: String,
    schema: String,
    table: String,
    value: i64,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    validate_ident(&table)?;
    if value < 1 {
        return Err("AUTO_INCREMENT 值必须大于等于 1".to_string());
    }
    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    match route_set_auto_increment(&config.conn_type) {
        Some(engine) => {
            engine
                .set_auto_increment(&config, password.as_deref(), &schema, &table, value)
                .await
        }
        None => Err("不支持的连接类型".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_list_partitions_impl(
    id: String,
    schema: String,
    table: String,
    storage: State<'_, StorageState>,
) -> Result<Vec<PartitionInfo>, String> {
    validate_ident(&table)?;
    let (config, password) = load_conn(&id, &storage).await?;
    match route_list_partitions(&config.conn_type) {
        Some(engine) => {
            engine
                .list_partitions(&config, password.as_deref(), &schema, &table)
                .await
        }
        None => Err("不支持的连接类型".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_drop_partition_impl(
    id: String,
    schema: String,
    table: String,
    partition_name: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    validate_ident(&table)?;
    validate_ident(&partition_name)?;
    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    match route_drop_partition(&config.conn_type) {
        Some(engine) => {
            engine
                .drop_partition(
                    &config,
                    password.as_deref(),
                    &schema,
                    &table,
                    &partition_name,
                )
                .await
        }
        None => Err("不支持的连接类型".into()),
    }
}

pub(in crate::commands::db_extra) async fn db_truncate_partition_impl(
    id: String,
    schema: String,
    table: String,
    partition_name: String,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    validate_ident(&table)?;
    validate_ident(&partition_name)?;
    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    match route_truncate_partition(&config.conn_type) {
        Some(engine) => {
            engine
                .truncate_partition(
                    &config,
                    password.as_deref(),
                    &schema,
                    &table,
                    &partition_name,
                )
                .await
        }
        None => Err("不支持的连接类型".into()),
    }
}
