//! Line-break rules and the constrained line-breaking search.

use super::{font::Metrics, layout_result::Layout};

pub(super) struct WordBreaks<'a> {
    pub(super) words: &'a [bool],
    pub(super) hints: &'a [bool],
}

pub(super) fn closing(c: char) -> bool {
    "，。！？：；、）】》〉」』〕］｝％…”’,.!?:;%)]}".contains(c)
}

pub(super) fn opening(c: char) -> bool {
    "（【《〈「『〔［｛([{“‘".contains(c)
}

pub(super) fn break_allowed(chars: &[char], end: usize) -> bool {
    end == chars.len()
        || chars[end] == '\n'
        || chars[end] == ' '
        || !(opening(chars[end - 1])
            || closing(chars[end])
            || (chars[end - 1] == '—' && chars[end] == '—')
            || (chars[end - 1].is_numeric() && chars[end].is_numeric())
            || (end >= 2
                && chars[end - 2].is_numeric()
                && ":：.,，".contains(chars[end - 1])
                && chars[end].is_numeric())
            || (latin_word_character(chars[end - 1]) && latin_word_character(chars[end])))
}

fn latin_word_character(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '\'' || c == '’'
}

pub(super) type LineRanges = Vec<(usize, usize)>;
type BreakResult = (usize, f64, LineRanges);

pub(super) struct CachedBreaks {
    pub(super) bands: Vec<(u32, u32)>,
    pub(super) result: Option<BreakResult>,
}

pub(super) fn orphan_line(chars: &[char], start: usize, end: usize) -> bool {
    if chars[start..end]
        .iter()
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .count()
        != 1
    {
        return false;
    }
    let paragraph_start = chars[..start]
        .iter()
        .rposition(|&c| c == '\n')
        .map_or(0, |index| index + 1);
    let paragraph_end = chars[end..]
        .iter()
        .position(|&c| c == '\n')
        .map_or(chars.len(), |index| end + index);
    // An interjection followed by a pause is a meaningful phrase boundary.
    if end < paragraph_end
        && chars[start..end]
            .iter()
            .skip_while(|c| !c.is_alphanumeric())
            .skip(1)
            .any(|&c| {
                matches!(
                    c,
                    '，' | '。'
                        | '！'
                        | '？'
                        | '；'
                        | '：'
                        | '、'
                        | '…'
                        | '—'
                        | ','
                        | '.'
                        | '!'
                        | '?'
                        | ';'
                        | ':'
                )
            })
    {
        return false;
    }
    chars[paragraph_start..paragraph_end]
        .iter()
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .count()
        > 1
}

pub(super) fn layout_orphans(chars: &[char], layout: &Layout) -> usize {
    let mut cursor = 0;
    let mut count = 0;
    for line in &layout.lines {
        while chars.get(cursor).is_some_and(|c| c.is_whitespace()) {
            cursor += 1;
        }
        let end = cursor + line.text.chars().count();
        count += usize::from(orphan_line(chars, cursor, end));
        cursor = end;
    }
    count
}

pub(super) fn layout_word_splits(chars: &[char], layout: &Layout, splits: &[bool]) -> usize {
    let mut cursor = 0;
    let mut count = 0;
    for line in &layout.lines {
        while chars.get(cursor).is_some_and(|c| c.is_whitespace()) {
            cursor += 1;
        }
        cursor += line.text.chars().count();
        count += usize::from(splits[cursor]);
    }
    count
}

pub(super) fn layout_particle_splits(chars: &[char], layout: &Layout, splits: &[bool]) -> usize {
    let mut cursor = 0;
    let mut count = 0;
    for line in layout
        .lines
        .iter()
        .take(layout.lines.len().saturating_sub(1))
    {
        while chars.get(cursor).is_some_and(|c| c.is_whitespace()) {
            cursor += 1;
        }
        cursor += line.text.chars().count();
        if splits[cursor]
            && chars
                .get(cursor)
                .is_some_and(|c| matches!(c, '了' | '的' | '着' | '过' | '吗' | '吧' | '呢' | '啊'))
        {
            count += 1;
        }
    }
    count
}

pub(super) fn word_splits(chars: &[char]) -> Vec<bool> {
    static SEGMENTER: std::sync::OnceLock<jieba_rs::Jieba> = std::sync::OnceLock::new();
    let mut splits = vec![false; chars.len() + 1];
    if !chars.iter().any(|&character| is_han(character)) {
        return splits;
    }
    let segmenter = SEGMENTER.get_or_init(|| {
        // Jieba 0.11's default dictionary; licenses are kept in src/data.
        let dictionary = flate2::read::GzDecoder::new(&include_bytes!("../data/jieba.dict.gz")[..]);
        jieba_rs::Jieba::with_dict(&mut std::io::BufReader::new(dictionary))
            .expect("embedded Jieba dictionary is valid")
    });
    let text: String = chars.iter().collect();
    // Unknown HMM groupings can join unrelated syllables, so only use words
    // that have dictionary-backed tags as line-breaking preferences.
    for word in segmenter
        .tag(&text, true)
        .into_iter()
        .filter(|word| word.tag != "x")
    {
        if word.start > 0
            && matches!(word.tag, "ul" | "uz" | "ug" | "uj" | "uv" | "y")
            && is_han(chars[word.start - 1])
            && is_han(chars[word.start])
        {
            splits[word.start] = true;
        }
        for index in word.start + 1..word.end {
            if is_han(chars[index - 1]) && is_han(chars[index]) {
                splits[index] = true;
            }
        }
    }
    splits
}

pub(super) fn word_hint_splits(chars: &[char], hints: &[Vec<char>]) -> Vec<bool> {
    let mut splits = vec![false; chars.len() + 1];
    for word in hints {
        if word.len() < 2 || word.len() > chars.len() {
            continue;
        }
        for (start, window) in chars.windows(word.len()).enumerate() {
            if window == word {
                splits[start + 1..start + word.len()].fill(true);
            }
        }
    }
    splits
}

fn is_han(character: char) -> bool {
    matches!(character, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3134f}')
}

#[derive(Default)]
pub(super) struct BreakScratch {
    costs: Vec<Option<(usize, f64)>>,
    previous: Vec<Option<(usize, usize, usize)>>,
}

#[cfg(test)]
pub(super) fn break_lines_with_words(
    chars: &[char],
    metrics: &[Metrics],
    bands: &[(u32, u32)],
    breaks: &WordBreaks<'_>,
) -> Option<BreakResult> {
    let mut scratch = BreakScratch::default();
    break_lines_with_words_scratch(chars, metrics, bands, breaks, &mut scratch)
}

pub(super) fn break_lines_with_words_scratch(
    chars: &[char],
    metrics: &[Metrics],
    bands: &[(u32, u32)],
    breaks: &WordBreaks<'_>,
    scratch: &mut BreakScratch,
) -> Option<BreakResult> {
    // Compare line ink widths to a shared target, not each row's available
    // width. Otherwise short dialogue is rewarded for moving into a narrow cap
    // or tail merely because it fills that band more completely.
    let target_width = (metrics
        .iter()
        .map(|m| f64::from(m.advance_width))
        .sum::<f64>()
        / bands.len() as f64)
        .max(1.0);
    // The band already includes mandatory clearance. Prefer another fraction
    // of an em where space permits, so reducing the line count does not reward
    // stretching every line right up to the safe edge.
    let comfortable_extra =
        (metrics.iter().map(|m| m.height).max().unwrap_or(1) as f64 * 0.6).max(1.0);
    let cols = chars.len() + 1;
    let total = (bands.len() + 1) * cols;
    scratch.costs.clear();
    scratch.costs.resize(total, None);
    scratch.previous.clear();
    scratch.previous.resize(total, None);
    let costs = &mut scratch.costs;
    let previous = &mut scratch.previous;
    costs[0] = Some((0, 0.0));
    for (line, &(left, right)) in bands.iter().enumerate() {
        let available = f64::from(right - left);
        let row_off = line * cols;
        let next_row_off = (line + 1) * cols;
        for consumed in 0..chars.len() {
            let Some((previous_hint_splits, previous_cost)) = costs[row_off + consumed] else {
                continue;
            };
            let mut start = consumed;
            while start < chars.len() && chars[start].is_whitespace() {
                start += 1;
            }
            let paragraph_start = start == 0 || chars[start - 1] == '\n';
            if start == chars.len() || (closing(chars[start]) && !paragraph_start) {
                continue;
            }
            let mut advance = 0.0_f32;
            let mut min = i32::MAX;
            let mut max = i32::MIN;
            for end in start + 1..=chars.len() {
                if chars[end - 1] == '\n' {
                    break;
                }
                let m = metrics[end - 1];
                if m.width > 0 && m.height > 0 {
                    let x = advance.round() as i32 + m.xmin;
                    min = min.min(x);
                    max = max.max(x + m.width as i32);
                }
                advance += m.advance_width;
                if chars[end - 1] == ' ' || opening(chars[end - 1]) || !break_allowed(chars, end) {
                    continue;
                }
                if min == i32::MAX {
                    continue;
                }
                let width = f64::from(max - min);
                if width > available {
                    break;
                }
                let mut next = end;
                if chars.get(next) == Some(&'\n') {
                    next += 1;
                }
                while chars.get(next) == Some(&' ') {
                    next += 1;
                }
                let orphan_cost = if orphan_line(chars, start, end) {
                    8.0
                } else {
                    0.0
                };
                let clause_cost =
                    if end < chars.len() && !chars[end].is_whitespace() && !closing(chars[end - 1])
                    {
                        0.15
                    } else {
                        0.0
                    };
                // A split inside a segmented word is a preference, not a
                // hard constraint: the shape and punctuation still decide fit.
                let cost = previous_cost
                    + ((target_width - width) / target_width).powi(2)
                    + 0.5
                        * ((comfortable_extra - (available - width) / 2.0).max(0.0)
                            / comfortable_extra)
                            .powi(2)
                    + orphan_cost
                    + if breaks.words[end] { 0.35 } else { 0.0 }
                    + clause_cost;
                let hint_count = previous_hint_splits + usize::from(breaks.hints[end]);
                if costs[next_row_off + next].is_none_or(|(old_hints, old_cost)| {
                    hint_count < old_hints || (hint_count == old_hints && cost < old_cost)
                }) {
                    costs[next_row_off + next] = Some((hint_count, cost));
                    previous[next_row_off + next] = Some((consumed, start, end));
                }
            }
        }
    }
    let (hint_count, score) = costs[bands.len() * cols + chars.len()]?;
    let mut next = chars.len();
    let mut ranges = Vec::with_capacity(bands.len());
    for line in (1..=bands.len()).rev() {
        let (consumed, start, end) = previous[line * cols + next]?;
        ranges.push((start, end));
        next = consumed;
    }
    ranges.reverse();
    Some((hint_count, score / bands.len() as f64, ranges))
}
