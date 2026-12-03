//! Complete SQL at a document cursor using the selected dialect.

mod lex;
mod objects;
mod scope;
#[cfg(test)]
mod tests;

use crate::keywords;
use lex::{Kind, Token};
use nanobug_plugin_sdk::{Edit, language::Completion};
use objects::Keywords;
use scope::Sql;
use std::{borrow::Cow, collections::BTreeSet};

/// Bound the choice list while putting real SQL object names first.
const MAX_COMPLETIONS: usize = 64;

/// Complete at the UTF-8 byte cursor in the current dialect using the unsaved SQL text.
pub(super) fn complete(text: &str, offset: usize, dialect: &str) -> Vec<Completion> {
    if !text.is_char_boundary(offset) {
        return Vec::new();
    }
    let tokens = lex::scan(text, dialect);
    let index = tokens.partition_point(|token| token.start < offset);
    let preceding = index.checked_sub(1).map(|index| tokens[index]);
    if preceding.is_some_and(|token| match token.kind {
        Kind::Comment(closed) | Kind::Literal(closed) => token.contains_cursor(offset, closed),
        _ => false,
    }) {
        return Vec::new();
    }
    let word = preceding
        .filter(|token| match token.kind {
            Kind::Word => offset <= token.end(),
            Kind::Quoted { closed, .. } => token.contains_cursor(offset, closed),
            _ => false,
        })
        .or_else(|| {
            tokens
                .get(index)
                .copied()
                .filter(|token| token.kind == Kind::Word && token.start == offset)
        });
    let (start, end) = word.map_or((offset, offset), |token| (token.start, token.end()));
    let quote = word.and_then(|token| match token.kind {
        Kind::Quoted { close, .. } => Some((token.text.as_bytes()[0], close)),
        _ => None,
    });
    let prefix = match quote {
        Some((_, close)) => lex::unescape_name(&text[start + 1..offset], close),
        None => Cow::Borrowed(&text[start..offset]),
    };
    let sql = Sql::new(tokens);
    let cursor = sql.tokens.partition_point(|token| token.end() <= start);
    let suggestions = objects::at_cursor(&sql, cursor, dialect);
    let names = suggestions.names.into_iter().filter_map(|name| {
        let value = name.name();
        let value = if quote.is_some() && dialect == "postgresql" && name.kind == Kind::Word {
            Cow::Owned(value.to_ascii_lowercase())
        } else {
            value
        };
        let case_sensitive = quote.is_some() && dialect == "postgresql";
        if !matches_prefix(&value, &prefix, case_sensitive) {
            return None;
        }
        Some((name.text, spell_name(name, &value, quote)))
    });
    let terms = keywords::dialect(dialect)
        .iter()
        .chain(keywords::COMMON)
        .copied()
        .filter(|term| {
            quote.is_none()
                && matches_prefix(term, &prefix, false)
                && match suggestions.keywords {
                    Keywords::General => true,
                    Keywords::Relation => matches!(*term, "LATERAL" | "ONLY" | "UNNEST"),
                    Keywords::None => false,
                }
        })
        .map(|term| (term, term.to_owned()));
    let mut seen = BTreeSet::new();
    names
        .chain(terms)
        .filter(|(_, insertion)| {
            let key = if dialect == "postgresql" && insertion.starts_with('"') {
                insertion.clone()
            } else {
                insertion.to_ascii_lowercase()
            };
            *insertion != text[start..end] && seen.insert(key)
        })
        .take(MAX_COMPLETIONS)
        .map(|(label, text)| Completion {
            label: label.into(),
            edit: Edit { start, end, text },
        })
        .collect()
}

/// Match a SQL name or term without slicing through a UTF-8 character.
fn matches_prefix(word: &str, prefix: &str, case_sensitive: bool) -> bool {
    if case_sensitive {
        word.starts_with(prefix)
    } else {
        word.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    }
}

/// Preserve a declared name's spelling or use the identifier delimiters already being typed.
fn spell_name(token: Token<'_>, value: &str, quote: Option<(u8, u8)>) -> String {
    let Some((open, close)) = quote else {
        return token.text.to_owned();
    };
    let (open, close) = (char::from(open), char::from(close));
    let value = value.replace(close, &format!("{close}{close}"));
    format!("{open}{value}{close}")
}
