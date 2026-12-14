pub(super) fn quote_identifier(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

pub(super) fn sql_value(value: &Option<String>) -> String {
    super::quote_sql_value(value)
}

pub(super) fn transaction_begin() -> &'static str {
    "BEGIN TRANSACTION;\n"
}

pub(super) fn transaction_commit() -> Option<&'static str> {
    Some("COMMIT;\n")
}

pub(super) fn build_table_reference(schema: &str, table: &str) -> (String, String, String) {
    let reference = if schema.is_empty() {
        format!("dbo.{}", quote_identifier(table))
    } else {
        format!(
            "{}.dbo.{}",
            quote_identifier(schema),
            quote_identifier(table)
        )
    };
    (schema.to_string(), table.to_string(), reference)
}
