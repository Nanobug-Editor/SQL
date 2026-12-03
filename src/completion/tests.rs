//! End-to-end cases for accepting a local completion edit.

use super::complete;

/// Complete the marked SQL text and return the edits after inserting each suggestion.
fn applied(marked: &str, dialect: &str) -> Vec<(String, String)> {
    let (before, after) = marked.split_once('¦').expect("SQL cursor marker");
    let sql = format!("{before}{after}");
    complete(&sql, before.len(), dialect)
        .into_iter()
        .map(|candidate| {
            let mut result = sql.clone();
            result.replace_range(
                candidate.edit.start..candidate.edit.end,
                &candidate.edit.text,
            );
            (candidate.label, result)
        })
        .collect()
}

#[test]
fn distinguishes_source_from_predicate_and_function_operands() {
    let sql =
        "CREATE TABLE orders (total int); SELECT 1 FROM orders o WHERE 8 IS DISTINCT FROM o.tot¦;";
    assert_eq!(applied(sql, "postgresql")[0].0, "total");
    assert!(
        applied("SELECT EXTRACT(YEAR FROM date_tr¦);", "postgresql")
            .iter()
            .any(|(label, _)| label == "DATE_TRUNC")
    );
}

#[test]
fn resolves_columns_in_the_inner_query_without_mixing_outer_aliases() {
    let sql = "CREATE TABLE outer_t (outside int); CREATE TABLE inner_t (inside int); \
               SELECT (SELECT a.in¦ FROM inner_t a) FROM outer_t a;";
    assert_eq!(
        applied(sql, "postgresql"),
        vec![("inside".into(), sql.replace("in¦", "inside"))]
    );
}

#[test]
fn expands_wildcards_through_named_ctes() {
    let sql = "CREATE TABLE orders (total int, ref int); \
               WITH daily AS (SELECT o.* FROM orders o), final AS (SELECT * FROM daily) \
               SELECT f.tot¦ FROM final AS f;";
    assert_eq!(applied(sql, "postgresql")[0].0, "total");
}

#[test]
fn keeps_quoted_case_and_escapes_in_the_inserted_name() {
    let sql = r#"CREATE TABLE "Sales" ("Order""ID" int); SELECT s."Order¦" FROM "Sales" s;"#;
    assert_eq!(
        applied(sql, "postgresql"),
        vec![(
            r#""Order""ID""#.into(),
            sql.replace(r#""Order¦""#, r#""Order""ID""#),
        )]
    );
    assert!(applied(&sql.replace(r#""Sales" s"#, "sales s"), "postgresql").is_empty());
}

#[test]
fn avoids_guessing_a_schema_for_an_ambiguous_table() {
    let sql = "CREATE TABLE public.orders (total int); CREATE TABLE history.orders (touched int); \
               SELECT o.tot¦ FROM orders o;";
    assert!(applied(sql, "postgresql").is_empty());
    assert_eq!(
        applied(
            &sql.replace("FROM orders o", "FROM public.orders o"),
            "postgresql"
        )[0]
        .0,
        "total"
    );
}

#[test]
fn accepts_unicode_names_at_a_byte_cursor() {
    let sql = "CREATE TABLE 客户 (客户编号 int, 地区 int); SELECT c.客户¦ FROM 客户 c;";
    assert_eq!(
        applied(sql, "sqlite"),
        vec![("客户编号".into(), sql.replace("客户¦", "客户编号"))]
    );
}

#[test]
fn reads_implicit_projection_aliases_without_assuming_expression_operands_are_names() {
    let sql = "SELECT d.¦ FROM (SELECT COUNT(*) total, t.code ref, value + missing FROM t) d;";
    let labels: Vec<_> = applied(sql, "postgresql")
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    assert_eq!(labels, ["total", "ref"]);
}

#[test]
fn limits_schema_qualified_sources_to_table_names() {
    let sql = "CREATE TABLE public.latest (id int); SELECT 1 FROM public.lat¦;";
    assert_eq!(
        applied(sql, "postgresql"),
        vec![("latest".into(), sql.replace("lat¦", "latest"))]
    );
}
