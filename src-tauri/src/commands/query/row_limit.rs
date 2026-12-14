use crate::models::ConnType;

fn top_level_words(sql: &str) -> Vec<String> {
    use sqlparser::{dialect::GenericDialect, tokenizer::{Token, Tokenizer}};
    let Ok(tokens) = Tokenizer::new(&GenericDialect {}, sql).tokenize() else { return Vec::new(); };
    let mut words = Vec::new();
    let mut depth = 0usize;
    for token in tokens {
        match token {
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.saturating_sub(1),
            Token::Word(word) if depth == 0 && word.quote_style.is_none() => words.push(word.value.to_ascii_uppercase()),
            _ => {}
        }
    }
    words
}

fn has_fetch_clause(sql: &str, kind: &ConnType) -> bool {
    let words = top_level_words(sql);
    (*kind == ConnType::Oracle && words.iter().any(|w| w == "ROWNUM"))
        || words.windows(2).any(|w| w[0] == "FETCH" && (w[1] == "FIRST" || w[1] == "NEXT"))
}

fn has_locking_clause(sql: &str) -> bool {
    let words = top_level_words(sql);
    words.windows(2).any(|w| w[0] == "FOR" && matches!(w[1].as_str(), "UPDATE" | "SHARE"))
        || words.windows(4).any(|w| w == ["LOCK", "IN", "SHARE", "MODE"])
        || words.windows(4).any(|w| w == ["FOR", "NO", "KEY", "UPDATE"])
        || words.windows(3).any(|w| w == ["FOR", "KEY", "SHARE"])
        || words.windows(4).any(|w| w == ["FOR", "NO", "KEY", "SHARE"])
}

pub(crate) fn has_limit_clause(sql: &str) -> bool {
    top_level_words(sql).iter().any(|w| w == "LIMIT")
}

pub(crate) fn apply_query_row_limit(sql: &str, row_limit: Option<u64>, kind: &ConnType) -> (String, bool) {
    if *kind == ConnType::SqlServer { return apply_sqlserver_row_limit(sql, row_limit); }
    if !supports_auto_row_limit(sql) || has_limit_clause(sql) || has_fetch_clause(sql, kind) || has_locking_clause(sql) {
        return (sql.to_string(), false);
    }
    let Some(limit) = row_limit else { return (sql.to_string(), false); };
    let base = sql.trim_end().trim_end_matches(';').trim_end();
    if *kind == ConnType::Oracle {
        (format!("{base}\nFETCH FIRST {limit} ROWS ONLY"), true)
    } else {
        (format!("{base}\nLIMIT {limit}"), true)
    }
}

fn has_sqlserver_row_limit(sql: &str) -> bool {
    let words = top_level_words(sql);
    words.iter().any(|w| matches!(w.as_str(), "TOP" | "FETCH" | "OFFSET"))
}

fn sqlserver_top_insert_at(sql: &str) -> Option<usize> {
    use sqlparser::{dialect::MsSqlDialect, tokenizer::{Location, Token, Tokenizer}};
    let tokens = Tokenizer::new(&MsSqlDialect {}, sql).tokenize_with_location().ok()?;
    let mut top = Vec::new();
    let mut depth = 0usize;
    for token in tokens {
        match token.token {
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.checked_sub(1)?,
            Token::Whitespace(_) => {},
            other if depth == 0 => top.push((other, token.span.end)),
            _ => {},
        }
    }
    if depth != 0 { return None; }
    let head = match &top.first()?.0 {
        Token::Word(word) if word.quote_style.is_none() => word.value.to_ascii_uppercase(),
        _ => return None,
    };
    if head != "SELECT" && head != "WITH" { return None; }
    if top.iter().enumerate().any(|(i, (token, _))| {
        matches!(token, Token::SemiColon) && i + 1 != top.len()
            || matches!(token, Token::Word(word) if word.quote_style.is_none()
                && matches!(word.value.to_ascii_uppercase().as_str(), "UNION" | "EXCEPT" | "INTERSECT" | "INTO"))
    }) { return None; }
    let select = if head == "SELECT" { 0 } else {
        let command = top.iter().position(|(token, _)| matches!(token, Token::Word(word)
            if word.quote_style.is_none() && matches!(word.value.to_ascii_uppercase().as_str(),
                "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "MERGE"))
        )?;
        if !matches!(&top[command].0, Token::Word(word) if word.value.eq_ignore_ascii_case("SELECT")) {
            return None;
        }
        command
    };
    let mut end = top[select].1;
    if let Some((Token::Word(word), modifier_end)) = top.get(select + 1) {
        if word.quote_style.is_none() && (word.value.eq_ignore_ascii_case("DISTINCT")
            || word.value.eq_ignore_ascii_case("ALL")) {
            end = *modifier_end;
        }
    }
    let mut line = 1u64;
    let mut column = 1u64;
    for (offset, ch) in sql.char_indices() {
        if Location::new(line, column) == end { return Some(offset); }
        if ch == '\n' { line += 1; column = 1; } else { column += 1; }
    }
    (Location::new(line, column) == end).then_some(sql.len())
}

pub(crate) fn apply_sqlserver_row_limit(sql: &str, row_limit: Option<u64>) -> (String, bool) {
    let Some(lim) = row_limit else { return (sql.to_string(), false) };
    if lim == 0 || !supports_auto_row_limit(sql) || has_sqlserver_row_limit(sql) {
        return (sql.to_string(), false);
    }
    if let Some(pos) = sqlserver_top_insert_at(sql) {
        let mut out = String::with_capacity(sql.len() + 16);
        out.push_str(&sql[..pos]);
        out.push_str(&format!(" TOP {lim}"));
        out.push_str(&sql[pos..]);
        (out, true)
    } else {
        (sql.to_string(), false)
    }
}

pub(crate) fn is_query_stmt(sql: &str) -> bool {
    let up = super::strip_leading_comments(sql).to_uppercase();
    up.starts_with("SELECT")
        || up.starts_with("SHOW")
        || up.starts_with("DESC")
        || up.starts_with("EXPLAIN")
        || up.starts_with("WITH")
        || up.starts_with("PRAGMA")
}

pub(crate) fn supports_auto_row_limit(sql: &str) -> bool {
    let up = super::strip_leading_comments(sql).to_uppercase();
    up.starts_with("SELECT") || up.starts_with("WITH")
}
