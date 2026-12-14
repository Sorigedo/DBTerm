use std::io::BufReader;

use super::{strategy::SqlFileStrategy, Reader};
use crate::models::{ConnConfig, ConnType};

struct DuckdbStrategy {
    import_pool: crate::commands::duckdb::DuckPool,
}

pub(super) fn open(
    _id: &str,
    config: &ConnConfig,
    _registry: &crate::commands::driver::DriverRegistry,
    file: std::fs::File,
) -> Result<(Box<dyn SqlFileStrategy>, Reader), String> {
    if config.conn_type != ConnType::Duckdb {
        return Err("DuckDB SQL 文件策略收到不匹配的数据库类型".into());
    }
    let statements = super::super::sql_file_reader::SqlFileReader::new(
        BufReader::with_capacity(65536, file),
        false,
    );
    super::super::ensure_writable(config)?;
    let import_pool =
        std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
    Ok((Box::new(DuckdbStrategy { import_pool }), statements))
}

#[async_trait::async_trait]
impl SqlFileStrategy for DuckdbStrategy {
    async fn before_parse(
        &mut self,
        _statements: &mut super::Reader,
        _executed: u64,
    ) -> Result<(), String> {
        Ok(())
    }

    async fn execute(
        &mut self,
        id: &str,
        config: &ConnConfig,
        registry: &crate::commands::driver::DriverRegistry,
        sql: &str,
    ) -> Result<(), String> {
        crate::commands::duckdb::dispatch_duck_query(id, config, sql, &self.import_pool, registry)
            .await
            .map(|_| ())
    }
}
