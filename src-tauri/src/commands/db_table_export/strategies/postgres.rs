pub(super) fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub(super) fn sql_value(value: &Option<String>) -> String {
    super::quote_sql_value(value)
}

pub(super) fn transaction_begin() -> &'static str {
    "BEGIN;\n"
}

pub(super) fn transaction_commit() -> Option<&'static str> {
    Some("COMMIT;\n")
}

pub(super) fn build_table_reference(schema: &str, table: &str) -> (String, String, String) {
    let schema = if schema.is_empty() { "public" } else { schema };
    (
        schema.to_string(),
        table.to_string(),
        format!("{}.{}", quote_identifier(schema), quote_identifier(table)),
    )
}

pub(super) fn row_to_strings(row: &sqlx::postgres::PgRow) -> Vec<Option<String>> {
    use sqlx::Row;
    (0..row.columns().len())
        .map(|index| {
            if matches!(row.try_get::<Option<String>, _>(index), Ok(None)) {
                return None;
            }
            None.or_else(|| {
                row.try_get::<bool, _>(index)
                    .ok()
                    .map(|value| value.to_string())
            })
            .or_else(|| {
                row.try_get::<i16, _>(index)
                    .ok()
                    .map(|value| value.to_string())
            })
            .or_else(|| {
                row.try_get::<i32, _>(index)
                    .ok()
                    .map(|value| value.to_string())
            })
            .or_else(|| {
                row.try_get::<i64, _>(index)
                    .ok()
                    .map(|value| value.to_string())
            })
            .or_else(|| {
                row.try_get::<f32, _>(index)
                    .ok()
                    .map(crate::commands::db_extra::fmt_f32)
            })
            .or_else(|| {
                row.try_get::<f64, _>(index)
                    .ok()
                    .map(crate::commands::db_extra::fmt_f64)
            })
            .or_else(|| {
                row.try_get::<chrono::NaiveDate, _>(index)
                    .ok()
                    .map(|value| value.to_string())
            })
            .or_else(|| {
                row.try_get::<chrono::NaiveDateTime, _>(index)
                    .ok()
                    .map(|value| value.to_string())
            })
            .or_else(|| {
                row.try_get::<chrono::NaiveTime, _>(index)
                    .ok()
                    .map(|value| value.to_string())
            })
            .or_else(|| {
                row.try_get::<chrono::DateTime<chrono::Utc>, _>(index)
                    .ok()
                    .map(|value| value.to_string())
            })
            .or_else(|| row.try_get::<String, _>(index).ok())
            .or_else(|| {
                row.try_get::<Vec<u8>, _>(index)
                    .ok()
                    .map(|bytes| format!("0x{}", hex::encode(bytes)))
            })
            .or(Some("(bin)".to_string()))
        })
        .collect()
}
