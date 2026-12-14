use std::io::BufReader;

use sqlx::{sqlite::SqliteConnection, Connection, Executor};

use super::{strategy::SqlFileStrategy, Reader};
use crate::models::{ConnConfig, ConnType};

struct SqliteStrategy {
    conn: SqliteConnection,
}

pub(super) async fn open(
    config: &ConnConfig,
    file: std::fs::File,
) -> Result<(Box<dyn SqlFileStrategy>, Reader), String> {
    if config.conn_type != ConnType::Sqlite {
        return Err("SQLite SQL 文件策略收到不匹配的数据库类型".into());
    }
    let mut statements = super::super::sql_file_reader::SqlFileReader::new(
        BufReader::with_capacity(65536, file),
        false,
    );
    statements.set_sqlite(true);
    let url = crate::commands::query::sqlite_url(config)?;
    let conn = SqliteConnection::connect(&url)
        .await
        .map_err(|error| format!("SQLite 连接失败: {error}"))?;
    Ok((Box::new(SqliteStrategy { conn }), statements))
}

#[async_trait::async_trait]
impl SqlFileStrategy for SqliteStrategy {
    async fn before_parse(
        &mut self,
        _statements: &mut Reader,
        _executed: u64,
    ) -> Result<(), String> {
        Ok(())
    }

    async fn execute(
        &mut self,
        _id: &str,
        _config: &ConnConfig,
        _registry: &crate::commands::driver::DriverRegistry,
        sql: &str,
    ) -> Result<(), String> {
        self.conn
            .execute(sqlx::raw_sql(&super::super::tag_sql(sql)))
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}
