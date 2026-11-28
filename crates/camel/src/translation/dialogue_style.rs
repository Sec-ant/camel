//! Simplified Chinese style selection and final dialogue punctuation.

pub(super) fn simplified_chinese(target_language: &str) -> bool {
    let language = target_language
        .trim()
        .replace('_', "-")
        .to_ascii_lowercase();
    matches!(language.as_str(), "zh" | "zh-cn" | "zh-sg" | "zh-hans")
        || language.starts_with("zh-hans-")
}

// Only an unambiguous final full stop in newly generated dialogue is removed.
// Quoted punctuation, punctuation-only replies and expressive repeats are kept.
pub(super) fn omit_terminal_full_stop(text: &mut String) {
    let end = text.trim_end().len();
    let Some(body) = text[..end].strip_suffix('。') else {
        return;
    };
    if body.chars().any(char::is_alphanumeric)
        && body
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || "”’」』）》】\"'".contains(c))
    {
        let start = body.len();
        text.replace_range(start..end, "");
    }
}

pub(super) fn format_simplified_dialogue(source: &str, text: &mut String) {
    omit_terminal_full_stop(text);
    let end = text.trim_end().len();
    if source.trim_end().ends_with(['?', '？']) && text[..end].ends_with('吗') {
        text.insert(end, '？');
    }
}
