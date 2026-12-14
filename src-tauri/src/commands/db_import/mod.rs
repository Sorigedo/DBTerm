use super::ImportResult;
use super::{DriverRegistry, DuckPool};
use crate::storage::StorageState;
use tauri::State;

mod strategies;
pub use strategies::{
    duck_import_file, duck_import_rows, import_rows_stop, mysql_import_rows, pg_import_rows,
    sqlite_import_rows,
};

use self::strategies::{select_import_strategy, ImportStrategy};

pub(super) async fn db_import_csv(
    id: String,
    schema: String,
    table: String,
    path: String,
    columns: Vec<String>,
    has_header: bool,
    null_value: String,
    on_error: String,
    format: Option<String>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<ImportResult, String> {
    if !matches!(on_error.as_str(), "stop" | "skip") {
        return Err("无效的导入错误处理策略，未执行写入".into());
    }
    if columns.is_empty()
        || columns
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != columns.len()
    {
        return Err("目标列不能为空或重复，未执行写入".into());
    }
    super::validate_ident(&table)?;
    if !schema.is_empty() {
        super::validate_ident(&schema)?;
    }
    for column in &columns {
        super::validate_ident(column)?;
    }
    super::validate_path(&path)?;
    let input = super::read_import_file(&path)?;

    let format = format.as_deref().unwrap_or("csv");
    let is_excel = matches!(format, "excel" | "xlsx" | "xls");
    let rows: Vec<Vec<Option<String>>> = if is_excel {
        use calamine::Reader;
        let mut workbook = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(input))
            .map_err(|e| format!("打开 Excel 失败: {e}"))?;
        let range = workbook
            .worksheet_range_at(0)
            .ok_or("Excel 无工作表")?
            .map_err(|e| format!("读取工作表失败: {e}"))?;
        super::super::import_excel::records(&range, &columns, has_header, &null_value)?
    } else {
        let content = String::from_utf8(input)
            .map_err(|e| format!("读取导入文件失败，必须是UTF-8文本: {e}"))?;
        if format == "json" {
            super::super::import_json::records(&content, &columns, &null_value)?
        } else if format == "xml" {
            super::super::import_xml::records(&content, &columns, &null_value)?
        } else {
            super::super::import_records::records(
                content.as_bytes(),
                format,
                has_header,
                columns.len(),
                &null_value,
            )?
        }
    };

    if rows.is_empty() {
        return Ok(ImportResult {
            inserted: 0,
            skipped: 0,
            errors: Vec::new(),
        });
    }

    let (config, password) = super::load_conn(&id, &storage).await?;
    super::ensure_writable(&config)?;
    let strategy = select_import_strategy(&config.conn_type);

    if on_error == "stop" && strategy.transactional_stop() {
        return import_rows_stop(
            &config,
            password.as_deref(),
            &schema,
            &table,
            &columns,
            &rows,
        )
        .await;
    }

    return match strategy {
        ImportStrategy::Mysql => {
            mysql_import_rows(
                &config,
                password.as_deref(),
                &schema,
                &table,
                &columns,
                &rows,
                has_header,
                &on_error,
            )
            .await
        }
        ImportStrategy::Postgres => {
            pg_import_rows(
                &config,
                password.as_deref(),
                &schema,
                &table,
                &columns,
                &rows,
                has_header,
                &on_error,
            )
            .await
        }
        ImportStrategy::Sqlite => {
            sqlite_import_rows(
                &config, &schema, &table, &columns, &rows, has_header, &on_error,
            )
            .await
        }
        ImportStrategy::Duckdb => {
            super::ensure_writable(&config)?;
            if matches!(format, "excel" | "xlsx" | "xls" | "xml" | "json") || on_error == "skip" {
                let header_rows = if matches!(format, "json" | "xml") {
                    0
                } else {
                    usize::from(has_header)
                };
                duck_import_rows(
                    &id,
                    &config,
                    &schema,
                    &table,
                    &columns,
                    &rows,
                    header_rows,
                    &on_error,
                    &duck_pool,
                    &registry,
                )
                .await
            } else {
                duck_import_file(
                    &id,
                    &config,
                    &schema,
                    &table,
                    &path,
                    &columns,
                    format,
                    has_header,
                    &null_value,
                    &on_error,
                    &duck_pool,
                    &registry,
                )
                .await
            }
        }
        ImportStrategy::Unsupported => Err("此连接类型不支持 CSV 导入操作".into()),
    };
}

#[cfg(test)]
mod tests {
    use super::strategies::{select_import_strategy, ImportStrategy};
    use crate::models::ConnType;

    #[test]
    fn connection_type_support_matrix_matches_file_import_routes() {
        let cases = [
            (ConnType::Mysql, ImportStrategy::Mysql),
            (ConnType::Mariadb, ImportStrategy::Mysql),
            (ConnType::Tidb, ImportStrategy::Mysql),
            (ConnType::OceanBase, ImportStrategy::Mysql),
            (ConnType::Postgres, ImportStrategy::Postgres),
            (ConnType::KingBase, ImportStrategy::Postgres),
            (ConnType::OpenGauss, ImportStrategy::Postgres),
            (ConnType::Sqlite, ImportStrategy::Sqlite),
            (ConnType::Duckdb, ImportStrategy::Duckdb),
            (ConnType::Redis, ImportStrategy::Unsupported),
            (ConnType::Mongodb, ImportStrategy::Unsupported),
            (ConnType::SqlServer, ImportStrategy::Unsupported),
            (ConnType::ClickHouse, ImportStrategy::Unsupported),
            (ConnType::Oracle, ImportStrategy::Unsupported),
            (ConnType::Local, ImportStrategy::Unsupported),
            (ConnType::Ssh, ImportStrategy::Unsupported),
        ];

        for (conn_type, expected) in cases {
            assert_eq!(
                select_import_strategy(&conn_type),
                expected,
                "{conn_type:?}"
            );
        }
    }

    #[test]
    fn transactional_stop_support_is_limited_to_mysql_postgres_and_sqlite() {
        for conn_type in [
            ConnType::Mysql,
            ConnType::Mariadb,
            ConnType::Tidb,
            ConnType::OceanBase,
            ConnType::Postgres,
            ConnType::KingBase,
            ConnType::OpenGauss,
            ConnType::Sqlite,
        ] {
            assert!(
                select_import_strategy(&conn_type).transactional_stop(),
                "{conn_type:?}"
            );
        }
        for conn_type in [
            ConnType::Duckdb,
            ConnType::Redis,
            ConnType::Mongodb,
            ConnType::SqlServer,
            ConnType::ClickHouse,
            ConnType::Oracle,
            ConnType::Local,
            ConnType::Ssh,
        ] {
            assert!(
                !select_import_strategy(&conn_type).transactional_stop(),
                "{conn_type:?}"
            );
        }
    }
}
