use super::truncate;

#[test]
fn passes_through_short_ascii() {
    assert_eq!(truncate("hi", 50), "hi");
}

#[test]
fn truncates_long_ascii() {
    assert_eq!(truncate("abcdefghij", 5), "abcde...");
}

#[test]
fn truncates_multibyte_utf8_without_panic() {
    let input = "🙂🙂🙂🙂🙂";
    let out = truncate(input, 2);
    assert_eq!(out, "🙂🙂...");
}

#[test]
fn truncates_cjk_at_character_boundary() {
    assert_eq!(truncate("你好世界", 2), "你好...");
}

#[test]
fn max_len_equal_to_char_count_returns_original() {
    assert_eq!(truncate("你好", 2), "你好");
}
