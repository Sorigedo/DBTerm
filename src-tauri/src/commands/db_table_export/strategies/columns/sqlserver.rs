use crate::{
    commands::sqlserver::{dispatch_ss_query, SsPool},
    models::ConnConfig,
};

pub(super) fn query(schema: &str, table: &str) -> String {
    let db = if schema.is_empty() {
        String::new()
    } else {
        format!("USE [{}]; ", schema.replace(']', "]]"))
    };
    let object = format!("[dbo].[{}]", table.replace(']', "]]"));
    format!("{db}SELECT name FROM sys.columns WHERE object_id=OBJECT_ID(N'{}') AND is_computed=0 AND generated_always_type=0 AND system_type_id<>189 ORDER BY column_id", object.replace('\'', "''"))
}

pub(super) async fn discover(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    table: &str,
    ss_pool: &SsPool,
) -> Result<Vec<String>, String> {
    Ok(
        dispatch_ss_query(id, config, &query(schema, table), ss_pool)
            .await?
            .rows
            .into_iter()
            .filter_map(|row| row.into_iter().next().flatten())
            .collect(),
    )
}
