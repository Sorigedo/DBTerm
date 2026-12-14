use std::io::BufReader;

use sqlx::Executor;

use super::{strategy::SqlFileStrategy, Reader};
use crate::models::{ConnConfig, ConnType};

struct PostgresStrategy {
    conn: sqlx::postgres::PgConnection,
    _tunnel: Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
}

pub(super) async fn open(
    config: &ConnConfig,
    password: Option<&str>,
    file: std::fs::File,
) -> Result<(Box<dyn SqlFileStrategy>, super::Reader), String> {
    if !matches!(
        config.conn_type,
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss
    ) {
        return Err("PostgreSQL SQL 文件策略收到不匹配的数据库类型".into());
    }
    let statements = super::super::sql_file_reader::SqlFileReader::new(
        BufReader::with_capacity(65536, file),
        false,
    );
    let (conn, tunnel) = super::super::pg_connect(config, password).await?;
    Ok((
        Box::new(PostgresStrategy {
            conn,
            _tunnel: tunnel,
        }),
        statements,
    ))
}

#[async_trait::async_trait]
impl SqlFileStrategy for PostgresStrategy {
    async fn before_parse(&mut self, statements: &mut Reader, executed: u64) -> Result<(), String> {
        let standard: String = sqlx::query_scalar("SHOW standard_conforming_strings")
            .fetch_one(&mut self.conn)
            .await
            .map_err(|error| {
                format!("读取导入会话字符串模式失败；此前执行 {executed} 条，结果请核查: {error}")
            })?;
        statements.set_postgres_strings(standard == "on");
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
