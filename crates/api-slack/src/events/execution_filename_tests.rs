use super::sanitize_filename;

#[test]
fn preserves_underscores_in_semantic_query_names() {
    assert_eq!(
        sanitize_filename("query_retail_analytics"),
        "query_retail_analytics"
    );
}

#[test]
fn slugifies_titles_with_punctuation_and_spaces() {
    assert_eq!(
        sanitize_filename("Top Stores — Weekly Sales"),
        "Top_Stores_Weekly_Sales"
    );
}

#[test]
fn alphanumerics_pass_through_unchanged() {
    assert_eq!(sanitize_filename("abc123"), "abc123");
}

#[test]
fn falls_back_to_query_for_empty_or_punctuation_only() {
    assert_eq!(sanitize_filename(""), "query");
    assert_eq!(sanitize_filename("   "), "query");
    assert_eq!(sanitize_filename("!!!"), "query");
}
