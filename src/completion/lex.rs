//! SQL token boundaries that remain usable while a statement is being edited.

use std::borrow::Cow;

/// Token kinds needed for distinguishing names, SQL syntax and opaque text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Word,
    /// Quoted identifier with its closing delimiter and termination state.
    Quoted {
        close: u8,
        closed: bool,
    },
    /// Literal, with a flag indicating whether its end delimiter was found.
    Literal(bool),
    /// Comment, with a flag indicating whether its terminator was consumed.
    Comment(bool),
    Symbol(char),
}

/// A borrowed token and its UTF-8 byte position in the document.
#[derive(Clone, Copy, Debug)]
pub(super) struct Token<'a> {
    pub(super) kind: Kind,
    pub(super) start: usize,
    pub(super) text: &'a str,
}

impl<'a> Token<'a> {
    /// Return the first byte after this token.
    pub(super) fn end(self) -> usize {
        self.start + self.text.len()
    }

    /// Match an unquoted SQL keyword regardless of ASCII case.
    pub(super) fn keyword(self, keyword: &str) -> bool {
        self.kind == Kind::Word && self.text.eq_ignore_ascii_case(keyword)
    }

    /// Match any unquoted keyword in the given list.
    pub(super) fn any_keyword(self, keywords: &[&str]) -> bool {
        keywords.iter().any(|keyword| self.keyword(keyword))
    }

    /// Match punctuation that belongs to the SQL statement.
    pub(super) fn symbol(self, symbol: char) -> bool {
        self.kind == Kind::Symbol(symbol)
    }

    /// Identify tokens that can be stored as complete SQL names.
    pub(super) fn is_name(self) -> bool {
        matches!(self.kind, Kind::Word | Kind::Quoted { closed: true, .. })
    }

    /// Read the logical name, by removing the delimiters of a quoted identifier.
    pub(super) fn name(self) -> Cow<'a, str> {
        match self.kind {
            Kind::Quoted { close, closed } => {
                unescape_name(&self.text[1..self.text.len() - usize::from(closed)], close)
            }
            _ => Cow::Borrowed(self.text),
        }
    }

    /// Check whether the cursor is inside this token or at the end of an unfinished token.
    pub(super) fn contains_cursor(self, offset: usize, closed: bool) -> bool {
        self.start < offset && (offset < self.end() || !closed && offset == self.end())
    }
}

/// Decode doubled identifier delimiters in the text between quotes.
pub(super) fn unescape_name(text: &str, close: u8) -> Cow<'_, str> {
    let close = char::from(close);
    if text.contains(close) {
        Cow::Owned(text.replace(&format!("{close}{close}"), &close.to_string()))
    } else {
        Cow::Borrowed(text)
    }
}

/// Scan the current document using the selected dialect's comment and quote conventions.
pub(super) fn scan<'a>(source: &'a str, dialect: &str) -> Vec<Token<'a>> {
    let mysql = matches!(dialect, "mysql" | "mariadb");
    let postgres = dialect == "postgresql";
    let nested_comments = matches!(dialect, "generic" | "postgresql" | "tsql" | "h2" | "duckdb");
    let dollar_quotes = matches!(dialect, "postgresql" | "duckdb" | "h2" | "snowflake");
    let square_quotes = matches!(dialect, "tsql" | "sqlite" | "access-sql");
    let double_strings = mysql || matches!(dialect, "googlesql" | "access-sql");
    let mut tokens: Vec<Token<'a>> = Vec::new();
    let mut start = 0;
    while start < source.len() {
        let rest = &source[start..];
        let first = rest.chars().next().expect("nonempty SQL tail");
        if first.is_whitespace() {
            start += first.len_utf8();
            continue;
        }
        let (length, kind) = match first {
            '-' if rest.starts_with("--")
                && (!mysql || rest.as_bytes().get(2).is_none_or(|byte| *byte <= b' ')) =>
            {
                (line_end(rest), Kind::Comment(false))
            }
            '#' if mysql || dialect == "googlesql" => (line_end(rest), Kind::Comment(false)),
            '/' if rest.starts_with("/*") => {
                let (length, closed) = block_comment(rest, nested_comments);
                (length, Kind::Comment(closed))
            }
            '\'' => {
                let escaped = mysql
                    || dialect == "googlesql"
                    || postgres
                        && tokens
                            .last()
                            .is_some_and(|token| token.end() == start && token.keyword("e"));
                let (length, closed) = quoted(rest, b'\'', escaped);
                (length, Kind::Literal(closed))
            }
            '"' if double_strings => {
                let (length, closed) = quoted(rest, b'"', mysql || dialect == "googlesql");
                (length, Kind::Literal(closed))
            }
            '"' | '\x60' | '[' if first != '[' || square_quotes => {
                let close = if first == '[' { b']' } else { first as u8 };
                let (length, closed) = quoted(rest, close, false);
                (length, Kind::Quoted { close, closed })
            }
            '$' if dollar_quotes => {
                match dollar_delimiter(rest, matches!(dialect, "postgresql" | "duckdb")) {
                    Some(marker) => match rest[marker.len()..].find(marker) {
                        Some(end) => (marker.len() * 2 + end, Kind::Literal(true)),
                        None => (rest.len(), Kind::Literal(false)),
                    },
                    None => (word_end(rest, dialect), Kind::Word),
                }
            }
            ch if unicode_ident::is_xid_start(ch)
                || ch == '_'
                || ch == '$'
                || ch == '#' && dialect == "tsql" =>
            {
                (word_end(rest, dialect), Kind::Word)
            }
            ch if ch.is_ascii_digit() => (word_end(rest, dialect), Kind::Literal(true)),
            ch => (ch.len_utf8(), Kind::Symbol(ch)),
        };
        tokens.push(Token {
            kind,
            start,
            text: &rest[..length],
        });
        start += length;
    }
    tokens
}

/// Return the first non-identifier byte for a word or numeric token.
fn word_end(text: &str, dialect: &str) -> usize {
    text.char_indices()
        .find(|&(_, ch)| {
            !unicode_ident::is_xid_continue(ch) && ch != '$' && !(ch == '#' && dialect == "tsql")
        })
        .map_or(text.len(), |(index, _)| index)
}

/// Stop a line comment before its line ending.
fn line_end(text: &str) -> usize {
    text.find(['\r', '\n']).unwrap_or(text.len())
}

/// Find the end of a block comment, tracking nested comments when supported.
fn block_comment(text: &str, nested: bool) -> (usize, bool) {
    let bytes = text.as_bytes();
    let mut position = 2;
    let mut depth = 1;
    while position + 1 < bytes.len() {
        match &bytes[position..position + 2] {
            b"/*" if nested => {
                depth += 1;
                position += 2;
            }
            b"*/" => {
                depth -= 1;
                position += 2;
                if depth == 0 {
                    return (position, true);
                }
            }
            _ => position += 1,
        }
    }
    (text.len(), false)
}

/// Find the end of a quoted token, allowing doubled delimiters and optional backslash escapes.
fn quoted(text: &str, close: u8, backslash: bool) -> (usize, bool) {
    let bytes = text.as_bytes();
    let mut position = 1;
    while position < bytes.len() {
        if bytes[position] == close {
            if bytes.get(position + 1) != Some(&close) {
                return (position + 1, true);
            }
            position += 2;
        } else {
            position += if backslash && bytes[position] == b'\\' {
                2
            } else {
                1
            };
        }
    }
    (text.len(), false)
}

/// Read a dollar-quote opening delimiter, with a PostgreSQL-style tag where supported.
fn dollar_delimiter(text: &str, tagged: bool) -> Option<&str> {
    let tail = &text[1..];
    let (tag, _) = tail.split_once('$')?;
    let valid_tag = tagged
        && tag
            .chars()
            .next()
            .is_some_and(|ch| ch == '_' || unicode_ident::is_xid_start(ch))
        && tag.chars().all(unicode_ident::is_xid_continue);
    (tag.is_empty() || valid_tag).then(|| &text[..tag.len() + 2])
}
