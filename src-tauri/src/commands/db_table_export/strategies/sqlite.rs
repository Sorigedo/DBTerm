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

pub(super) fn build_table_reference(_schema: &str, table: &str) -> (String, String, String) {
    (String::new(), table.to_string(), quote_identifier(table))
}
