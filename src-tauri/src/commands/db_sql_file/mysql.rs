use std::io::BufReader;

use sqlx::Executor;

use super::{strategy::SqlFileStrategy, Reader};
use crate::models::{ConnConfig, ConnType};

struct MysqlStrategy {
    conn: sqlx::mysql::MySqlConnection,
    _tunnel: Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
}

pub(super) async fn open(
    config: &ConnConfig,
    password: Option<&str>,
    schema: Option<&str>,
    file: std::fs::File,
) -> Result<(Box<dyn SqlFileStrategy>, Reader), String> {
    if !matches!(
        config.conn_type,
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
    ) {
        return Err("MySQL SQL 文件策略收到不匹配的数据库类型".into());
    }
    let statements = super::super::sql_file_reader::SqlFileReader::new(
        BufReader::with_capacity(65536, file),
        true,
    );
    let (mut conn, tunnel) = super::super::mysql_connect(config, password).await?;
    if let Some(schema) = schema.filter(|schema| !schema.is_empty()) {
        conn.execute(sqlx::raw_sql(&super::super::tag_sql(&format!(
            "USE {}",
            super::super::q_mysql(schema)
        ))))
        .await
        .map_err(|error| format!("切换数据库 {schema} 失败: {error}"))?;
    }
    Ok((
        Box::new(MysqlStrategy {
            conn,
            _tunnel: tunnel,
        }),
        statements,
    ))
}

#[async_trait::async_trait]
impl SqlFileStrategy for MysqlStrategy {
    async fn before_parse(&mut self, statements: &mut Reader, executed: u64) -> Result<(), String> {
        let mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
            .fetch_one(&mut self.conn)
            .await
            .map_err(|error| {
                format!("读取导入会话 SQL 模式失败；此前执行 {executed} 条，结果请核查: {error}")
            })?;
        statements.set_lexical_mode(
            mode.split(',').any(|mode| mode == "NO_BACKSLASH_ESCAPES"),
            mode.split(',').any(|mode| mode == "ANSI_QUOTES"),
        );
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
