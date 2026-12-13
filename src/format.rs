//! Offline, token-preserving formatting for ordinary SQL statements.
use anyhow::{Result, ensure};
use nanobug_plugin_sdk::MAX_DOCUMENT_BYTES;

#[cfg(target_arch = "wasm32")]
use nanobug_plugin_sdk::{DocumentSnapshot, Edit, Output};

/// Shared by the main guest and the offline adapter for older packages.
#[cfg(target_arch = "wasm32")]
pub(super) fn format(document: &DocumentSnapshot) -> Output {
    match format_sql(&document.text) {
        Ok(text) => Output {
            edits: (text != document.text)
                .then_some(Edit {
                    start: 0,
                    end: document.text.len(),
                    text,
                })
                .into_iter()
                .collect(),
            ..Output::default()
        },
        Err(error) => format_error(error.to_string()),
    }
}

#[cfg(target_arch = "wasm32")]
/// Return a formatter `message` without an edit.
pub(super) fn format_error(message: impl Into<String>) -> Output {
    Output {
        format_error: Some(message.into()),
        ..Output::default()
    }
}

/// Format shared SQL syntax without discarding literal, identifier or comment text.
pub(super) fn format_sql(source: &str) -> Result<String> {
    ensure!(
        source.len() <= MAX_DOCUMENT_BYTES,
        "SQL exceeds the document size limit"
    );
    ensure!(
        !source.contains('$')
            && !source.contains("/*")
            && !source.contains('\\')
            && !source.lines().any(|line| {
                let line = line.trim();
                line.eq_ignore_ascii_case("go")
                    || line
                        .get(..9)
                        .is_some_and(|head| head.eq_ignore_ascii_case("delimiter"))
                    || line.starts_with(['.', '#'])
            }),
        "This formatter supports ordinary SQL statements without script directives or procedural blocks"
    );
    // The formatter scans the remaining input when recognizing keywords. Keep each
    // pass local to a complete statement, never splitting quoted or commented text.
    let mut boundaries = Vec::new();
    let original = sql_tokens(source, |end| boundaries.push(end));
    let options = sqlformat::FormatOptions::default();
    let mut formatted = String::with_capacity(source.len());
    let mut start = 0;
    for end in boundaries.into_iter().chain(std::iter::once(source.len())) {
        let statement = &source[start..end];
        start = end;
        if statement.trim().is_empty() {
            continue;
        }
        if !formatted.is_empty() {
            formatted.push('\n');
        }
        formatted.push_str(&sqlformat::format(
            statement,
            &sqlformat::QueryParams::None,
            &options,
        ));
        ensure!(
            formatted.len() <= MAX_DOCUMENT_BYTES,
            "Formatted SQL exceeds the document size limit"
        );
    }
    // Verify the formatter only changed safe whitespace. Whitespace inside quoted values and
    // line comments is part of the token, as is adjacency between operator characters.
    ensure!(
        original == sql_tokens(&formatted, |_| {}),
        "This SQL construct cannot be formatted without changing its tokens"
    );
    Ok(formatted)
}

/// Preserve quoted regions, comment lines and contiguous operators when comparing formatter output.
fn sql_tokens(source: &str, mut separator: impl FnMut(usize)) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut rest = source;
    while !rest.is_empty() {
        rest = rest.trim_start_matches(|ch: char| ch.is_ascii_whitespace());
        if rest.is_empty() {
            break;
        }
        let mut chars = rest.char_indices().peekable();
        let (_, first) = chars.next().expect("nonempty SQL suffix");
        let end = if rest.starts_with("--") || rest.starts_with('#') {
            rest.find(['\r', '\n']).unwrap_or(rest.len())
        } else if let Some(comment) = rest.strip_prefix("/*") {
            comment.find("*/").map_or(rest.len(), |index| index + 4)
        } else if matches!(first, '\'' | '"' | '`' | '[') {
            let delimiter = if first == '[' { ']' } else { first };
            let mut end = rest.len();
            while let Some((index, ch)) = chars.next() {
                if ch == '\\' {
                    chars.next();
                } else if ch == delimiter {
                    if chars.peek().is_some_and(|(_, next)| *next == delimiter) {
                        chars.next();
                    } else {
                        end = index + ch.len_utf8();
                        break;
                    }
                }
            }
            end
        } else if matches!(first, '(' | ')' | ',' | ';') {
            first.len_utf8()
        } else {
            let word = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$');
            chars
                .find(|(_, ch)| {
                    ch.is_ascii_whitespace()
                        || matches!(ch, '(' | ')' | ',' | ';' | '\'' | '"' | '`' | '[')
                        || word(*ch) != word(first)
                })
                .map_or(rest.len(), |(index, _)| index)
        };
        if first == ';' {
            separator(source.len() - rest.len() + end);
        }
        tokens.push(&rest[..end]);
        rest = &rest[end..];
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf8_limit_is_inclusive_and_applies_to_the_result_too() -> Result<()> {
        let query = "select '测试';";
        for size in [MAX_DOCUMENT_BYTES - 1, MAX_DOCUMENT_BYTES] {
            let source = format!("{query}{}", " ".repeat(size - query.len()));
            assert!(format_sql(&source)?.contains("测试"));
        }
        let oversized = format!(
            "{query}{}",
            " ".repeat(MAX_DOCUMENT_BYTES - query.len() + 1)
        );
        assert!(
            format_sql(&oversized)
                .unwrap_err()
                .to_string()
                .contains("limit")
        );
        let expanded = "select 1,2;".repeat(MAX_DOCUMENT_BYTES / 11);
        assert!(
            format_sql(&expanded)
                .unwrap_err()
                .to_string()
                .contains("limit")
        );
        Ok(())
    }
    #[test]
    fn statement_boundaries_ignore_quotes_and_comments() -> Result<()> {
        let source = "select 'a;''b' as \"c;d\"; select 42 -- keep ; here\nfrom t;";
        let actual = format_sql(source)?;
        let expected = sqlformat::format(
            source,
            &sqlformat::QueryParams::None,
            &sqlformat::FormatOptions::default(),
        );
        assert_eq!(actual, expected);
        assert_eq!(actual, format_sql(&actual)?);
        Ok(())
    }

    /// Offline formatting preserves literal text and rejects unsupported script directives.
    #[test]
    fn sql_formats_shared_syntax_and_preserves_unsupported_scripts() -> Result<()> {
        let source = "select '中  文',value from items where value>=1;";
        let formatted = format_sql(source)?;
        assert_ne!(formatted, source);
        assert_eq!(sql_tokens(source, |_| {}), sql_tokens(&formatted, |_| {}));
        assert!(formatted.contains("'中  文'"));

        for script in [
            "SELECT 1;\nGO\nSELECT 2;",
            "DO $$ BEGIN RAISE NOTICE 'hi'; END $$;",
        ] {
            let error = format_sql(script).unwrap_err();
            assert!(error.to_string().contains("script directives"));
        }
        Ok(())
    }
}
