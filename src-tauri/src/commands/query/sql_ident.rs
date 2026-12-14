pub(super) fn quote_double(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}
