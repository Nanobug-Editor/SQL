//! Delimiter and query scopes over the document's significant SQL tokens.

use super::lex::{Kind, Token};
use std::ops::Range;

/// Significant tokens with matching parentheses indexed by opening token.
pub(super) struct Sql<'a> {
    pub(super) tokens: Vec<Token<'a>>,
    closing: Vec<usize>,
}

impl<'a> Sql<'a> {
    /// Pair parentheses inside each statement while ignoring quoted text and comments.
    pub(super) fn new(mut tokens: Vec<Token<'a>>) -> Self {
        tokens.retain(|token| !matches!(token.kind, Kind::Comment(_)));
        let mut closing = vec![tokens.len(); tokens.len()];
        let mut stack = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            match token.kind {
                Kind::Symbol('(') => stack.push(index),
                Kind::Symbol(')') => {
                    if let Some(open) = stack.pop() {
                        closing[open] = index;
                    }
                }
                Kind::Symbol(';') => {
                    for open in stack.drain(..) {
                        closing[open] = index;
                    }
                }
                _ => (),
            }
        }
        Self { tokens, closing }
    }

    /// Find the statement containing the completion slot at token index cursor.
    pub(super) fn statement(&self, cursor: usize) -> Range<usize> {
        let start = self.tokens[..cursor]
            .iter()
            .rposition(|token| token.symbol(';'))
            .map_or(0, |index| index + 1);
        let end = self.tokens[cursor..]
            .iter()
            .position(|token| token.symbol(';'))
            .map_or(self.tokens.len(), |index| cursor + index);
        start..end
    }

    /// Find the nearest query at cursor, even if the final parenthesis is still missing.
    pub(super) fn query(&self, statement: Range<usize>, cursor: usize) -> Range<usize> {
        let mut query = statement.clone();
        for index in statement.start..cursor {
            if self.tokens[index].symbol('(') {
                let body = self.group(index, statement.end);
                if cursor <= body.end
                    && self
                        .tokens
                        .get(body.start)
                        .is_some_and(|token| token.any_keyword(&["SELECT", "WITH"]))
                {
                    query = body;
                }
            }
        }
        let mut branch = query.clone();
        for (index, token) in self.top_level(query) {
            if token.any_keyword(&["UNION", "INTERSECT", "EXCEPT"]) {
                if index < cursor {
                    branch.start = index + 1;
                } else {
                    branch.end = index;
                    break;
                }
            }
        }
        branch
    }

    /// Get the contents of an opening parenthesis within a statement ending at limit.
    pub(super) fn group(&self, open: usize, limit: usize) -> Range<usize> {
        open + 1..self.closing[open].min(limit)
    }

    /// Resume after a parenthesis group, or at limit when the group is unfinished.
    pub(super) fn after_group(&self, open: usize, limit: usize) -> usize {
        (self.closing[open] + 1).min(limit)
    }

    /// Iterate significant tokens in range while skipping parenthesized contents.
    pub(super) fn top_level(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = (usize, Token<'a>)> + '_ {
        let mut index = range.start;
        std::iter::from_fn(move || {
            if index >= range.end {
                return None;
            }
            let start = index;
            let token = self.tokens[start];
            index = if token.symbol('(') {
                self.after_group(start, range.end)
            } else {
                start + 1
            };
            Some((start, token))
        })
    }

    /// Split a range at commas outside parenthesis groups.
    pub(super) fn comma_groups(&self, range: Range<usize>) -> Vec<Range<usize>> {
        let mut groups = Vec::new();
        let mut start = range.start;
        for (index, token) in self.top_level(range.clone()) {
            if token.symbol(',') {
                groups.push(start..index);
                start = index + 1;
            }
        }
        groups.push(start..range.end);
        groups
    }

    /// Read a dotted name starting at index, returning its components and next token.
    pub(super) fn path(&self, index: usize, limit: usize) -> (Vec<Token<'a>>, usize) {
        let mut position = index;
        let mut parts = Vec::new();
        while position < limit && self.tokens[position].is_name() {
            parts.push(self.tokens[position]);
            position += 1;
            if position + 1 >= limit
                || !self.tokens[position].symbol('.')
                || !self.tokens[position + 1].is_name()
            {
                break;
            }
            position += 1;
        }
        (parts, position)
    }
}
