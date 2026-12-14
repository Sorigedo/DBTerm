use crate::{
    commands::{clickhouse, clickhouse_tcp},
    models::ConnConfig,
};

pub(super) fn query(schema: &str, table: &str) -> String {
    format!("SELECT name FROM system.columns WHERE database=unhex('{}') AND table=unhex('{}') AND default_kind NOT IN ('ALIAS','MATERIALIZED') ORDER BY position", hex::encode(schema), hex::encode(table))
}

pub(super) async fn discover(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<Vec<String>, String> {
    let database = if schema.is_empty() {
        config.database.as_deref().unwrap_or("default")
    } else {
        schema
    };
    let sql = query(database, table);
    let result = if clickhouse_tcp::use_tcp(config) {
        clickhouse_tcp::query(config, password, &sql).await?
    } else {
        clickhouse::query(config, password, &sql).await?
    };
    Ok(result
        .rows
        .into_iter()
        .filter_map(|row| row.into_iter().next().flatten())
        .collect())
}
