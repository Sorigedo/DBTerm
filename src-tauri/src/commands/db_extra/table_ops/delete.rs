use super::super::*;

#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeleteBaseline {
    pub(crate) columns: Vec<String>,
    pub(crate) rows: Vec<Vec<Option<String>>>,
}

impl DeleteBaseline {
    pub(crate) fn validate(
        &self,
        keys: &[String],
        values: &[Vec<Option<String>>],
    ) -> Result<(), String> {
        validate_native_insert_rows(&self.columns, &self.rows)?;
        if self.rows.len() != values.len()
            || self.rows.len() > 10000
            || self
                .columns
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != self.columns.len()
        {
            return Err("删除基线数量无效".into());
        }
        for name in &self.columns {
            validate_ident(name)?;
        }
        for (row, pk) in self.rows.iter().zip(values) {
            if pk.len() != keys.len() {
                return Err("删除定位数量无效".into());
            }
            for (key, value) in keys.iter().zip(pk) {
                let i = self
                    .columns
                    .iter()
                    .position(|c| c == key)
                    .ok_or("删除基线缺少定位字段")?;
                if row[i] != *value {
                    return Err("删除定位值与原始结果不一致".into());
                }
            }
        }
        Ok(())
    }
}

pub async fn delete_rows(
    id: String,
    schema: String,
    table: String,
    ss_schema: Option<String>,
    pk_columns: Vec<String>,
    pk_values_list: Vec<Vec<Option<String>>>,
    baseline: Option<DeleteBaseline>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    ss_pool: State<'_, SsPool>,
    registry: State<'_, DriverRegistry>,
) -> Result<u64, String> {
    let _ = (&duck_pool, &ss_pool);
    if pk_columns.is_empty() {
        return Err("主键列名不能为空".to_string());
    }
    if pk_values_list.is_empty() {
        return Ok(0);
    }
    validate_ident(&table)?;
    if !schema.is_empty() {
        validate_ident(&schema)?;
    }
    for column in &pk_columns {
        validate_ident(column)?;
    }

    let baseline = baseline.ok_or("缺少删除原始行基线，请刷新后重试")?;
    baseline.validate(&pk_columns, &pk_values_list)?;
    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    delete_rows_with_config(
        id,
        schema,
        table,
        ss_schema,
        pk_columns,
        pk_values_list,
        baseline,
        config,
        password,
        &duck_pool,
        &ss_pool,
        &registry,
    )
    .await
}

pub(in crate::commands::db_extra) async fn delete_rows_with_config(
    id: String,
    schema: String,
    table: String,
    ss_schema: Option<String>,
    pk_columns: Vec<String>,
    pk_values_list: Vec<Vec<Option<String>>>,
    baseline: DeleteBaseline,
    config: ConnConfig,
    password: Option<String>,
    duck_pool: &DuckPool,
    ss_pool: &SsPool,
    registry: &DriverRegistry,
) -> Result<u64, String> {
    let _ = (duck_pool, ss_pool);
    let engine = super::engine_for(&config.conn_type);
    if !super::supports(engine, super::TableOperation::Delete) {
        return Err("此连接类型不支持行删除操作".into());
    }
    match engine {
        super::TableEngine::Mysql => {
            super::super::optimistic_delete::mysql_delete_rows(
                &config,
                password.as_deref(),
                &schema,
                &table,
                &pk_columns,
                &pk_values_list,
                &baseline,
            )
            .await
        }
        super::TableEngine::Postgres => {
            super::super::optimistic_delete::pg_delete_rows(
                &config,
                password.as_deref(),
                &schema,
                &table,
                &pk_columns,
                &pk_values_list,
                &baseline,
            )
            .await
        }
        super::TableEngine::Sqlite => {
            super::super::optimistic_delete::sqlite_delete_rows_impl(
                &config,
                &schema,
                &table,
                &pk_columns,
                &pk_values_list,
                &baseline,
            )
            .await
        }
        super::TableEngine::Oracle => {
            super::super::super::oracle::delete_rows_impl(
                config,
                password,
                schema,
                table,
                pk_columns,
                pk_values_list,
                Some(baseline),
                registry,
            )
            .await
        }
        super::TableEngine::Duckdb => {
            super::super::optimistic_delete::duck_delete_rows(
                &id,
                &config,
                &table,
                &schema,
                &pk_columns,
                &pk_values_list,
                &baseline,
                registry,
            )
            .await
        }
        super::TableEngine::SqlServer => {
            super::super::optimistic_delete::ss_delete_rows(
                &id,
                &config,
                &schema,
                &table,
                &pk_columns,
                &pk_values_list,
                &baseline,
                ss_schema.as_deref(),
            )
            .await
        }
        super::TableEngine::ClickHouse | super::TableEngine::Other => {
            Err("此连接类型不支持行删除操作".into())
        }
    }
}
