//! Resolve table and column suggestions from SQL in the current document.

use super::lex::{Kind, Token};
use super::scope::Sql;
use std::{collections::BTreeSet, ops::Range, rc::Rc};

/// Maximum number of nested projections visited while expanding wildcards.
const MAX_PROJECTION_DEPTH: usize = 12;

/// Keywords that end a source list or projection.
const AFTER_SOURCES: &[&str] = &[
    "WHERE",
    "GROUP",
    "HAVING",
    "ORDER",
    "LIMIT",
    "OFFSET",
    "FETCH",
    "RETURNING",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "WINDOW",
    "QUALIFY",
    "SET",
    "VALUES",
    "OUTPUT",
    "FOR",
    "OPTION",
];

/// A named relation and the columns known from its declaration or projection.
struct Relation<'a> {
    /// Qualified name components, or the alias visible in the active query.
    path: Vec<Token<'a>>,
    /// Share one column list across references to the same relation.
    columns: Rc<[Token<'a>]>,
}

/// Which vocabulary can be offered alongside local object names.
pub(super) enum Keywords {
    General,
    Relation,
    None,
}

/// Object names and vocabulary appropriate for the completion slot.
pub(super) struct Suggestions<'a> {
    pub(super) names: Vec<Token<'a>>,
    pub(super) keywords: Keywords,
}

/// Resolve object candidates for the active query at the cursor token.
pub(super) fn at_cursor<'a>(sql: &Sql<'a>, cursor: usize, dialect: &str) -> Suggestions<'a> {
    let statement = sql.statement(cursor);
    let query = sql.query(statement.clone(), cursor);
    let mut names_start = cursor;
    while names_start >= query.start + 2
        && sql.tokens[names_start - 1].symbol('.')
        && sql.tokens[names_start - 2].is_name()
    {
        names_start -= 2;
    }
    let qualifier: Vec<_> = sql.tokens[names_start..cursor]
        .iter()
        .step_by(2)
        .copied()
        .collect();
    let mut relations = declared_tables(sql);
    add_ctes(sql, statement.clone(), cursor, &mut relations, dialect);
    if query.start != statement.start {
        add_ctes(sql, query.clone(), cursor, &mut relations, dialect);
    }

    if expects_relation(sql, query.clone(), names_start) {
        let names = relations
            .iter()
            .rev()
            .filter_map(|relation| {
                let (last, schema) = relation.path.split_last()?;
                path_ends_with(schema, &qualifier, dialect).then_some(*last)
            })
            .collect();
        return Suggestions {
            names,
            keywords: if qualifier.is_empty() {
                Keywords::Relation
            } else {
                Keywords::None
            },
        };
    }

    let sources = source_relations(sql, query, &relations, dialect, 0);
    let names = columns_from(&sources, &qualifier, dialect).collect();
    Suggestions {
        names,
        keywords: if qualifier.is_empty() {
            Keywords::General
        } else {
            Keywords::None
        },
    }
}

/// Check whether the completion slot follows a source keyword or a comma in a FROM list.
fn expects_relation(sql: &Sql<'_>, query: Range<usize>, position: usize) -> bool {
    if position <= query.start {
        return false;
    }
    let Some((index, previous)) = sql.top_level(query.start..position).last() else {
        return false;
    };
    if index + 1 != position {
        return false;
    }
    if introduces_source(sql, index, previous) {
        return true;
    }
    if previous.any_keyword(&["ONLY", "LATERAL"]) && position >= query.start + 2 {
        return sql.tokens[position - 2].any_keyword(&["FROM", "JOIN"]);
    }
    if previous.symbol(',') {
        return sql
            .top_level(query.start..position)
            .filter(|&(index, token)| {
                token.keyword("FROM") && introduces_source(sql, index, token)
                    || token.any_keyword(AFTER_SOURCES)
            })
            .last()
            .is_some_and(|(_, token)| token.keyword("FROM"));
    }
    false
}

/// Recognize source introducers while excluding the IS DISTINCT FROM predicate.
fn introduces_source(sql: &Sql<'_>, index: usize, token: Token<'_>) -> bool {
    token.any_keyword(&["FROM", "JOIN", "UPDATE", "INTO"])
        && !(token.keyword("FROM") && index > 0 && sql.tokens[index - 1].keyword("DISTINCT"))
}

/// Read CREATE TABLE declarations and their column lists across the current document.
fn declared_tables<'a>(sql: &Sql<'a>) -> Vec<Relation<'a>> {
    let mut relations = Vec::new();
    for (index, token) in sql.tokens.iter().enumerate() {
        if !token.keyword("CREATE") {
            continue;
        }
        let mut position = index + 1;
        while sql.tokens.get(position).is_some_and(|token| {
            token.any_keyword(&[
                "TEMP",
                "TEMPORARY",
                "UNLOGGED",
                "GLOBAL",
                "LOCAL",
                "OR",
                "REPLACE",
            ])
        }) {
            position += 1;
        }
        if !sql
            .tokens
            .get(position)
            .is_some_and(|token| token.keyword("TABLE"))
        {
            continue;
        }
        position += 1;
        if sql
            .tokens
            .get(position..position + 3)
            .is_some_and(|tokens| {
                tokens[0].keyword("IF") && tokens[1].keyword("NOT") && tokens[2].keyword("EXISTS")
            })
        {
            position += 3;
        }
        let limit = sql.tokens.len();
        let (path, next) = sql.path(position, limit);
        if path.is_empty() {
            continue;
        }
        let columns = if next < limit && sql.tokens[next].symbol('(') {
            declared_columns(sql, sql.group(next, limit))
        } else {
            Vec::new()
        };
        relations.push(Relation {
            path,
            columns: columns.into(),
        });
    }
    relations
}

/// Read column names at the start of comma-delimited definitions, omitting table constraints.
fn declared_columns<'a>(sql: &Sql<'a>, range: Range<usize>) -> Vec<Token<'a>> {
    sql.comma_groups(range)
        .into_iter()
        .filter_map(|definition| {
            if definition.is_empty() {
                return None;
            }
            let name = sql.tokens[definition.start];
            (name.is_name()
                && !name.any_keyword(&[
                    "CONSTRAINT",
                    "PRIMARY",
                    "UNIQUE",
                    "CHECK",
                    "FOREIGN",
                    "EXCLUDE",
                    "KEY",
                    "INDEX",
                    "LIKE",
                ]))
            .then_some(name)
        })
        .collect()
}

/// Add the CTEs declared before the cursor in this query or statement.
fn add_ctes<'a>(
    sql: &Sql<'a>,
    range: Range<usize>,
    cursor: usize,
    relations: &mut Vec<Relation<'a>>,
    dialect: &str,
) {
    let tokens = &sql.tokens;
    if range.is_empty() || !tokens[range.start].keyword("WITH") {
        return;
    }
    let mut index = range.start + 1;
    if index < range.end && tokens[index].keyword("RECURSIVE") {
        index += 1;
    }
    while index < range.end && tokens[index].is_name() {
        let name = tokens[index];
        index += 1;
        let mut columns = Vec::new();
        if index < range.end && tokens[index].symbol('(') {
            columns = declared_columns(sql, sql.group(index, range.end));
            index = sql.after_group(index, range.end);
        }
        if index >= range.end || !tokens[index].keyword("AS") {
            break;
        }
        index += 1;
        for modifier in ["NOT", "MATERIALIZED"] {
            if index < range.end && tokens[index].keyword(modifier) {
                index += 1;
            }
        }
        if index >= range.end || !tokens[index].symbol('(') {
            break;
        }
        let body = sql.group(index, range.end);
        index = sql.after_group(index, range.end);
        if index > cursor || body.end == range.end {
            break;
        }
        if columns.is_empty() {
            columns = projected_columns(sql, body, relations, dialect, 0);
        }
        relations.push(Relation {
            path: vec![name],
            columns: columns.into(),
        });
        if index >= range.end || !tokens[index].symbol(',') {
            break;
        }
        index += 1;
    }
}

/// Collect the named sources and aliases in the selected query scope.
fn source_relations<'a>(
    sql: &Sql<'a>,
    range: Range<usize>,
    relations: &[Relation<'a>],
    dialect: &str,
    depth: usize,
) -> Vec<Relation<'a>> {
    let mut from_list = false;
    let mut sources = Vec::new();
    for (index, token) in sql.top_level(range.clone()) {
        let source_at = introduces_source(sql, index, token);
        if token.keyword("FROM") && source_at {
            from_list = true;
        } else if token.any_keyword(AFTER_SOURCES) {
            from_list = false;
        }
        if (source_at || from_list && token.symbol(','))
            && let Some(source) = read_source(sql, index + 1..range.end, relations, dialect, depth)
        {
            sources.push(source);
        }
    }
    sources
}

/// Read one source with its optional alias and column aliases.
fn read_source<'a>(
    sql: &Sql<'a>,
    mut range: Range<usize>,
    relations: &[Relation<'a>],
    dialect: &str,
    depth: usize,
) -> Option<Relation<'a>> {
    let tokens = &sql.tokens;
    while !range.is_empty() && tokens[range.start].any_keyword(&["ONLY", "LATERAL"]) {
        range.start += 1;
    }
    if range.is_empty() {
        return None;
    }
    let (mut path, mut columns, next) = if tokens[range.start].symbol('(') {
        let body = sql.group(range.start, range.end);
        (
            Vec::new(),
            projected_columns(sql, body, relations, dialect, depth + 1).into(),
            sql.after_group(range.start, range.end),
        )
    } else {
        let (path, next) = sql.path(range.start, range.end);
        if path.is_empty() {
            return None;
        }
        if next < range.end && tokens[next].symbol('(') {
            return None;
        }
        let columns = resolve(relations, &path, dialect)
            .map_or_else(Rc::default, |relation| Rc::clone(&relation.columns));
        (path, columns, next)
    };
    let alias = next + usize::from(next < range.end && tokens[next].keyword("AS"));
    if alias < range.end
        && tokens[alias].is_name()
        && !tokens[alias].any_keyword(AFTER_SOURCES)
        && !tokens[alias].any_keyword(&[
            "JOIN", "LEFT", "RIGHT", "INNER", "OUTER", "FULL", "CROSS", "NATURAL", "ON", "USING",
            "WITH",
        ])
    {
        path = vec![tokens[alias]];
        if alias + 1 < range.end && tokens[alias + 1].symbol('(') {
            columns = declared_columns(sql, sql.group(alias + 1, range.end)).into();
        }
    }
    Some(Relation { path, columns })
}

/// Infer named SELECT outputs, expanding wildcards when the input relation is known.
fn projected_columns<'a>(
    sql: &Sql<'a>,
    range: Range<usize>,
    relations: &[Relation<'a>],
    dialect: &str,
    depth: usize,
) -> Vec<Token<'a>> {
    if depth >= MAX_PROJECTION_DEPTH {
        return Vec::new();
    }
    let Some((select, _)) = sql
        .top_level(range.clone())
        .find(|(_, token)| token.keyword("SELECT"))
    else {
        return Vec::new();
    };
    let mut start = select + 1;
    if start < range.end && sql.tokens[start].any_keyword(&["DISTINCT", "ALL"]) {
        start += 1;
        if start + 1 < range.end
            && sql.tokens[start].keyword("ON")
            && sql.tokens[start + 1].symbol('(')
        {
            start = sql.after_group(start + 1, range.end);
        }
    }
    if start + 1 < range.end && sql.tokens[start].keyword("TOP") {
        start = if sql.tokens[start + 1].symbol('(') {
            sql.after_group(start + 1, range.end)
        } else {
            start + 2
        };
    }
    let end = sql
        .top_level(start..range.end)
        .find(|&(index, token)| {
            token.keyword("FROM") && introduces_source(sql, index, token)
                || token.any_keyword(AFTER_SOURCES)
        })
        .map_or(range.end, |(index, _)| index);
    let mut columns = Vec::new();
    let mut sources = None;
    let mut seen = BTreeSet::new();
    for field in sql.comma_groups(start..end) {
        if field.is_empty() {
            continue;
        }
        let last = sql.tokens[field.end - 1];
        if last.symbol('*') {
            let (qualifier, next) = sql.path(field.start, field.end - 1);
            if field.len() == 1 || next + 2 == field.end && sql.tokens[next].symbol('.') {
                let sources = sources.get_or_insert_with(|| {
                    source_relations(sql, range.clone(), relations, dialect, depth)
                });
                columns.extend(
                    columns_from(sources, &qualifier, dialect)
                        .filter(|column| seen.insert(column.text)),
                );
            }
        } else if let Some(name) = projection_name(sql, field)
            && seen.insert(name.text)
        {
            columns.push(name);
        }
    }
    columns
}

/// Use a bare column name or an explicit or unambiguous implicit projection alias.
fn projection_name<'a>(sql: &Sql<'a>, field: Range<usize>) -> Option<Token<'a>> {
    let name = sql.tokens[field.end - 1];
    if !name.is_name() {
        return None;
    }
    let (_, next) = sql.path(field.start, field.end);
    if next == field.end {
        return Some(name);
    }
    if field.len() < 2 {
        return None;
    }
    let previous = sql.tokens[field.end - 2];
    let explicit = field.len() >= 3 && previous.keyword("AS");
    let implicit = previous.end() < name.start
        && (next == field.end - 1
            || previous.symbol(')')
            || field.len() == 2 && matches!(previous.kind, Kind::Literal(true)));
    (explicit || implicit).then_some(name)
}

/// Stream the columns of matching sources, visiting each shared list once.
fn columns_from<'a, 'b>(
    sources: &'b [Relation<'a>],
    qualifier: &'b [Token<'a>],
    dialect: &'b str,
) -> impl Iterator<Item = Token<'a>> + 'b
where
    'a: 'b,
{
    let mut seen = BTreeSet::new();
    sources
        .iter()
        .filter(move |source| {
            path_ends_with(&source.path, qualifier, dialect) && seen.insert(source.columns.as_ptr())
        })
        .flat_map(|source| source.columns.iter().copied())
}

/// Prefer an exact relation name, then a single schema-qualified suffix match.
fn resolve<'a, 'b>(
    relations: &'b [Relation<'a>],
    path: &[Token<'a>],
    dialect: &str,
) -> Option<&'b Relation<'a>> {
    let mut matches = relations
        .iter()
        .rev()
        .filter(|relation| path_ends_with(&relation.path, path, dialect));
    let first = matches.next()?;
    if first.path.len() == path.len() {
        return Some(first);
    }
    let mut ambiguous = false;
    for relation in matches {
        if relation.path.len() == path.len() {
            return Some(relation);
        }
        ambiguous |= relation.path.len() != first.path.len()
            || !path_ends_with(&relation.path, &first.path, dialect);
    }
    (!ambiguous).then_some(first)
}

/// Match name components from the right so a short reference can resolve a qualified declaration.
fn path_ends_with(path: &[Token<'_>], suffix: &[Token<'_>], dialect: &str) -> bool {
    path.len() >= suffix.len()
        && path.iter().rev().zip(suffix.iter().rev()).all(|(a, b)| {
            let left = a.name();
            let right = b.name();
            if dialect == "postgresql" && (a.kind != Kind::Word || b.kind != Kind::Word) {
                let fold = |name: std::borrow::Cow<'_, str>, kind| {
                    if kind == Kind::Word {
                        name.to_ascii_lowercase()
                    } else {
                        name.into_owned()
                    }
                };
                fold(left, a.kind) == fold(right, b.kind)
            } else {
                left.eq_ignore_ascii_case(&right)
            }
        })
}
