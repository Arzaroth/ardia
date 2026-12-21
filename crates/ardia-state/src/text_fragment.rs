use std::collections::HashMap;

use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextFragment {
    pub prefix: Option<String>,
    pub start: String,
    pub end: Option<String>,
    pub suffix: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionContext {
    pub selected: String,
    pub before: String,
    pub after: String,
    pub page_text: String,
}

const MAX_EXACT_WORDS: usize = 10;
const RANGE_WORDS: usize = 3;
const MAX_CONTEXT_WORDS: usize = 5;
const MAX_RANGE_TERM_WORDS: usize = 20;
const LOCATE_SLACK: usize = 16;
const LOCATE_STEPS: usize = 20_000_000;

fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn words_of(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_owned).collect()
}

fn has_multiple_matches(haystack: &str, needle: &str) -> bool {
    let Some(first_char) = needle.chars().next() else {
        return false;
    };
    let Some(first_match) = haystack.find(needle) else {
        return false;
    };
    haystack[first_match + first_char.len_utf8()..].contains(needle)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_end(s: &str) -> &str {
    let start = s
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(s.len(), |(i, _)| i);
    &s[start..]
}

fn word_start(s: &str) -> &str {
    let end = s
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(s.len(), |(i, _)| i);
    &s[..end]
}

fn to_word_boundaries(context: &SelectionContext) -> SelectionContext {
    let selected = &context.selected;
    let head = if selected.chars().next().is_some_and(is_word) {
        word_end(&context.before)
    } else {
        ""
    };
    let tail = if selected.chars().next_back().is_some_and(is_word) {
        word_start(&context.after)
    } else {
        ""
    };
    SelectionContext {
        selected: format!("{head}{selected}{tail}"),
        before: context.before[..context.before.len() - head.len()].to_owned(),
        after: context.after[tail.len()..].to_owned(),
        page_text: context.page_text.clone(),
    }
}

const BLOCK_BREAKS: [char; 2] = ['\n', '\t'];

fn split_blocks(text: &str) -> Vec<String> {
    text.split(BLOCK_BREAKS)
        .map(normalize)
        .filter(|b| !b.is_empty())
        .collect()
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

fn embed(
    page: &str,
    from: usize,
    chars: &[char],
    slack: usize,
    steps: &mut usize,
) -> Option<(usize, usize)> {
    let mut matched = 0;
    let mut skipped = 0;
    for (offset, c) in page[from..].char_indices() {
        if *steps == 0 {
            return None;
        }
        *steps -= 1;
        if c.is_whitespace() {
            continue;
        }
        if c == chars[matched] {
            matched += 1;
            if matched == chars.len() {
                return Some((from + offset + c.len_utf8(), skipped));
            }
        } else {
            skipped += 1;
            if skipped > slack {
                return None;
            }
        }
    }
    None
}

fn fits(page: &str, at: usize, end: usize, before: &str, after: &str) -> bool {
    page[..at].trim_end().ends_with(before) && page[end..].trim_start().starts_with(after)
}

fn locate(
    page: &str,
    blocks: &[String],
    before_words: &[String],
    after_words: &[String],
) -> Option<(usize, usize)> {
    let text = blocks.join(" ").to_lowercase();
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let anchor = words_of(&blocks[0]).first()?.to_lowercase();
    let first = anchor.chars().next()?;
    let slack = LOCATE_SLACK + chars.len() / 8;
    let starts_in_word = is_word(first);
    let ends_in_word = is_word(*chars.last()?);
    let heard_before = before_words[before_words.len().saturating_sub(RANGE_WORDS)..]
        .join(" ")
        .to_lowercase();
    let heard_after = after_words[..RANGE_WORDS.min(after_words.len())]
        .join(" ")
        .to_lowercase();
    let mut steps = LOCATE_STEPS;
    let mut best: Option<((bool, bool, usize), usize, usize)> = None;
    let mut from = 0;
    while let Some(offset) = page[from..].find(&anchor) {
        let at = from + offset;
        from = at + first.len_utf8();
        if starts_in_word && page[..at].chars().next_back().is_some_and(is_word) {
            continue;
        }
        let (end, fuzzy, skipped) = if page[at..].starts_with(&text) {
            (at + text.len(), false, 0)
        } else {
            let embedded = embed(page, at, &chars, slack, &mut steps);
            if steps == 0 {
                return None;
            }
            let Some((end, skipped)) = embedded else {
                continue;
            };
            (end, true, skipped)
        };
        if ends_in_word && page[end..].chars().next().is_some_and(is_word) {
            continue;
        }
        let rank = (
            !fits(page, at, end, &heard_before, &heard_after),
            fuzzy,
            skipped,
        );
        if best.is_none_or(|(held, ..)| rank < held) {
            best = Some((rank, at, end));
        }
        if rank == (false, false, 0) {
            break;
        }
    }
    best.map(|(_, at, end)| (at, end))
}

const GAPS: [&str; 3] = ["", " ", "\n"];

fn is_unspaced_script(c: char) -> bool {
    matches!(
        c as u32,
        0x0E00..=0x0FFF
            | 0x1000..=0x109F
            | 0x1780..=0x17FF
            | 0x3040..=0x30FF
            | 0x31F0..=0x31FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFF66..=0xFF9F
            | 0x20000..=0x3FFFF
    )
}

fn is_spaced_letter(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || (c.is_alphabetic() && !is_unspaced_script(c))
}

fn runs_together(left: Option<char>, right: Option<char>) -> bool {
    left.is_some_and(is_spaced_letter) && right.is_some_and(is_spaced_letter)
}

fn is_counted(layout: &str, at: usize, term: &str) -> bool {
    let (Some(before), Some(after)) = (layout.get(..at), layout.get(at + term.len()..)) else {
        return false;
    };
    !runs_together(before.chars().next_back(), term.chars().next())
        && !runs_together(term.chars().next_back(), after.chars().next())
}

fn counted_matches<'a>(
    layout: &'a str,
    term: &'a str,
    from: usize,
) -> impl Iterator<Item = usize> + 'a {
    let step = term.chars().next().map_or(1, char::len_utf8);
    let mut next = from;
    std::iter::from_fn(move || {
        while let Some(found) = layout.get(next..)?.find(term) {
            let at = next + found;
            next = at + step;
            if is_counted(layout, at, term) {
                return Some(at);
            }
        }
        None
    })
}

fn first_counted(layout: &str, term: &str, from: usize) -> Option<usize> {
    counted_matches(layout, term, from).next()
}

fn last_counted_before(layout: &str, term: &str, limit: usize) -> Option<usize> {
    counted_matches(layout, term, 0)
        .take_while(|&at| at < limit)
        .last()
}

fn first_adjacent(layout: &str, from: usize, left: &str, right: &str) -> Option<usize> {
    GAPS.into_iter()
        .filter_map(|gap| first_counted(layout, &format!("{left}{gap}{right}"), from))
        .min()
}

fn start_match(
    layout: &str,
    at: usize,
    context_words: usize,
    start: &str,
) -> Option<(Option<String>, usize)> {
    let lower = start.to_lowercase();
    if !layout[at..].starts_with(&lower) {
        return None;
    }
    let end = at + lower.len();
    if context_words == 0 {
        return (first_counted(layout, &lower, 0) == Some(at)).then_some((None, end));
    }
    let head = layout[..at].trim_end();
    let block = head.rsplit('\n').next().unwrap_or(head);
    let words: Vec<&str> = block.split_whitespace().collect();
    let prefix = words
        .get(words.len().checked_sub(context_words)?..)?
        .join(" ");
    if head.len() == at && runs_together(prefix.chars().next_back(), lower.chars().next()) {
        return None;
    }
    let begin = head.len() - prefix.len();
    (first_adjacent(layout, 0, &prefix, &lower) == Some(begin)).then_some((Some(prefix), end))
}

struct EndChoice {
    suffix: Option<String>,
    begin: usize,
    earlier: Option<usize>,
}

fn end_choice(layout: &str, finish: usize, end: &str, suffix_words: usize) -> Option<EndChoice> {
    let lower = end.to_lowercase();
    let begin = finish.checked_sub(lower.len())?;
    if !layout[..finish].ends_with(&lower) {
        return None;
    }
    if suffix_words == 0 {
        return is_counted(layout, begin, &lower).then(|| EndChoice {
            suffix: None,
            begin,
            earlier: last_counted_before(layout, &lower, begin),
        });
    }
    let rest = &layout[finish..];
    let trimmed = rest.trim_start();
    let block = trimmed.split('\n').next().unwrap_or_default();
    let taken: Vec<&str> = block.split_whitespace().take(suffix_words).collect();
    if taken.len() < suffix_words {
        return None;
    }
    let suffix = taken.join(" ");
    let gap = &rest[..rest.len() - trimmed.len()];
    if gap.is_empty() && runs_together(lower.chars().next_back(), suffix.chars().next()) {
        return None;
    }
    if !is_counted(layout, begin, &format!("{lower}{gap}{suffix}")) {
        return None;
    }
    let earlier = GAPS
        .into_iter()
        .filter_map(|between| {
            last_counted_before(layout, &format!("{lower}{between}{suffix}"), begin)
        })
        .max();
    Some(EndChoice {
        suffix: Some(suffix),
        begin,
        earlier,
    })
}

fn range_fragment(
    layout: &str,
    first: &[String],
    last: &[String],
    one_block: bool,
    (at, finish): (usize, usize),
) -> Option<TextFragment> {
    let shortest = RANGE_WORDS.min(first.len());
    let longest = first.len().min(MAX_RANGE_TERM_WORDS);
    let mut choices: HashMap<(usize, usize), Option<EndChoice>> = HashMap::new();
    for context_words in 0..=MAX_CONTEXT_WORDS {
        for n in shortest..=longest {
            let start = first[..n].join(" ");
            let Some((prefix, from)) = start_match(layout, at, context_words, &start) else {
                continue;
            };
            let room = if one_block {
                first.len() - n
            } else {
                last.len()
            };
            let shortest_end = RANGE_WORDS.min(room).max(1);
            let grown_ends = (shortest_end..=room.min(MAX_RANGE_TERM_WORDS)).map(|m| (m, 0));
            let with_suffix =
                (1..=MAX_CONTEXT_WORDS).map(|suffix_words| (shortest_end, suffix_words));
            for (m, suffix_words) in grown_ends.chain(with_suffix) {
                if m > room {
                    continue;
                }
                let end = last[last.len() - m..].join(" ");
                let choice = choices
                    .entry((m, suffix_words))
                    .or_insert_with(|| end_choice(layout, finish, &end, suffix_words));
                let Some(choice) = choice else {
                    continue;
                };
                if choice.begin >= from && choice.earlier.is_none_or(|earlier| earlier < from) {
                    return Some(TextFragment {
                        prefix,
                        start,
                        end: Some(end),
                        suffix: choice.suffix.clone(),
                    });
                }
            }
        }
    }
    None
}

pub fn choose_text_fragment(context: &SelectionContext) -> Option<TextFragment> {
    let SelectionContext {
        selected,
        before,
        after,
        page_text,
    } = to_word_boundaries(context);
    let blocks = split_blocks(&selected);
    if blocks.is_empty() {
        return None;
    }
    let layout = split_blocks(&page_text).join("\n").to_lowercase();
    let page = layout.replace('\n', " ");
    let is_repeated = |text: &str| has_multiple_matches(&page, &text.to_lowercase());
    let all: Vec<String> = blocks.iter().flat_map(|b| words_of(b)).collect();
    let before_words = words_of(&before);
    let after_words = words_of(&after);

    if blocks.len() == 1 && all.len() <= MAX_EXACT_WORDS {
        let start = all.join(" ");
        if !page.contains(&start.to_lowercase()) {
            return None;
        }
        if !is_repeated(&start) {
            return Some(TextFragment {
                start,
                ..TextFragment::default()
            });
        }
        let mut n = 1;
        loop {
            let prefix = before_words[before_words.len().saturating_sub(n)..].join(" ");
            let suffix = after_words[..n.min(after_words.len())].join(" ");
            let exhausted =
                n >= MAX_CONTEXT_WORDS || n >= before_words.len().max(after_words.len());
            let joined = [prefix.as_str(), start.as_str(), suffix.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if exhausted || !is_repeated(&joined) {
                return Some(TextFragment {
                    prefix: non_empty(prefix),
                    start,
                    end: None,
                    suffix: non_empty(suffix),
                });
            }
            n += 1;
        }
    }
    let target = locate(&page, &blocks, &before_words, &after_words)?;
    range_fragment(
        &layout,
        &words_of(&blocks[0]),
        &words_of(&blocks[blocks.len() - 1]),
        blocks.len() == 1,
        target,
    )
}

fn encode_term(s: &str) -> String {
    let mut out = String::new();
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn text_directive(fragment: &TextFragment) -> String {
    let parts: Vec<String> = [
        fragment
            .prefix
            .as_deref()
            .filter(|p| !p.is_empty())
            .map(|p| format!("{}-", encode_term(p))),
        Some(encode_term(&fragment.start)).filter(|s| !s.is_empty()),
        fragment
            .end
            .as_deref()
            .filter(|e| !e.is_empty())
            .map(encode_term),
        fragment
            .suffix
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| format!("-{}", encode_term(s))),
    ]
    .into_iter()
    .flatten()
    .collect();
    format!("text={}", parts.join(","))
}

pub fn with_text_fragment(url: &str, fragment: &TextFragment) -> String {
    let (base, mut reference) = match url.find('#') {
        Some(hash) => (&url[..hash], &url[hash + 1..]),
        None => (url, ""),
    };
    if let Some(directive) = reference.find(":~:") {
        reference = &reference[..directive];
    }
    format!("{base}#{reference}:~:{}", text_directive(fragment))
}

pub const SELECTION_CONTEXT_SCRIPT: &str = r#"(() => {
  const sel = getSelection();
  if (!sel || sel.isCollapsed || !sel.rangeCount) return post("result", "null");
  const range = sel.getRangeAt(0);
  const block = (node) => {
    let el = node.nodeType === 1 ? node : node.parentElement;
    while (el && el !== document.body && !/^(block|list-item|table|table-cell|flex|grid)$/.test(getComputedStyle(el).display)) el = el.parentElement;
    return el || document.body;
  };
  const text = (from, to) => {
    const r = document.createRange();
    try { r.setStart(...from); r.setEnd(...to); } catch (e) { return ""; }
    return r.toString();
  };
  const startBlock = block(range.startContainer), endBlock = block(range.endContainer);
  post("result", JSON.stringify({
    selected: sel.toString(),
    before: text([startBlock, 0], [range.startContainer, range.startOffset]),
    after: text([range.endContainer, range.endOffset], [endBlock, endBlock.childNodes.length]),
    pageText: (document.body.innerText || "").slice(0, 3000000),
  }));
})()"#;

pub const HAS_SELECTION_SCRIPT: &str =
    "post(\"result\", JSON.stringify(!!String(getSelection() || \"\").trim()))";

pub fn link_to_selection(url: &str, context: &SelectionContext) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http:") || lower.starts_with("https:")) {
        return None;
    }
    let fragment = choose_text_fragment(context)?;
    Some(crate::omnibox::url::clean_url(&with_text_fragment(
        url, &fragment,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn multiple_matches_agree_with_counting_at_character_boundaries(
            haystack in prop_oneof!["[abé中😀]{0,40}", "(?s:.{0,40})"],
            needle in "[abé中😀]{0,5}",
            start in any::<prop::sample::Index>(),
            length in 1..6usize,
        ) {
            let derived: String = haystack
                .chars()
                .skip(start.index(haystack.chars().count() + 1))
                .take(length)
                .collect();
            for (haystack, needle) in [
                (haystack.as_str(), needle.as_str()),
                (haystack.as_str(), derived.as_str()),
                ("😀😀😀", "😀😀"),
                ("abé", "é"),
                ("ab", ""),
            ] {
                let count = haystack
                    .char_indices()
                    .filter(|&(index, _)| haystack[index..].starts_with(needle))
                    .count();
                prop_assert_eq!(
                    has_multiple_matches(haystack, needle),
                    !needle.is_empty() && count > 1,
                );
            }
        }
    }

    fn context(selected: &str, before: &str, after: &str, page: &str) -> SelectionContext {
        SelectionContext {
            selected: selected.into(),
            before: before.into(),
            after: after.into(),
            page_text: page.into(),
        }
    }

    #[test]
    fn a_unique_short_selection_is_its_own_start() {
        let picked = choose_text_fragment(&context(
            "quick brown",
            "The ",
            " fox",
            "The quick brown fox",
        ));
        assert_eq!(
            picked,
            Some(TextFragment {
                start: "quick brown".into(),
                ..TextFragment::default()
            })
        );
    }

    #[test]
    fn a_partial_word_grows_to_the_whole_word() {
        let picked = choose_text_fragment(&context(
            "uick bro",
            "The q",
            "wn fox",
            "The quick brown fox",
        ))
        .expect("fragment");
        assert_eq!(picked.start, "quick brown");
    }

    #[test]
    fn a_repeated_selection_takes_context_until_it_is_unique() {
        let page = "one cat sat here and two cat sat there";
        let picked = choose_text_fragment(&context("cat", "and two ", " sat there", page))
            .expect("fragment");
        assert_eq!(picked.prefix.as_deref(), Some("two"));
        assert_eq!(picked.start, "cat");
        assert_eq!(picked.suffix.as_deref(), Some("sat"));
    }

    #[test]
    fn a_long_selection_becomes_a_range() {
        let words: Vec<String> = (0..20).map(|n| format!("w{n}")).collect();
        let selected = words.join(" ");
        let picked =
            choose_text_fragment(&context(&selected, "", "", &selected)).expect("fragment");
        assert_eq!(picked.start, "w0 w1 w2");
        assert_eq!(picked.end.as_deref(), Some("w17 w18 w19"));
        assert_eq!(picked.prefix, None);
    }

    const SUMMARY: &str = "The terms Internet and World Wide Web are often used without much distinction. However, the two terms do not mean the same thing.";
    const DETAIL: &str = "The Internet is a global system of interconnected computer networks. In contrast, the World Wide Web";

    fn article() -> String {
        format!(
            "Contents\n(Top)\nHistory\nFunction\nWWW prefix\nLinking\n\n\
             World Wide Web\n\nThe World Wide Web is an information system.\n\n\
             History\n\nThe web was invented at CERN in 1989.\n\n\
             Function\n\n{SUMMARY} {DETAIL} is a global collection of documents and other resources, \
             linked by hyperlinks and URIs.\n\nWWW prefix\n\nThe prefix www is not required."
        )
    }

    fn span_of(page: &str, selected: &str) -> (usize, usize) {
        let page = normalize(page).to_lowercase();
        let selected = normalize(selected).to_lowercase();
        let at = page.find(&selected).expect("the selection is on the page");
        (at, at + selected.len())
    }

    fn is_word_char(c: Option<char>) -> bool {
        c.is_some_and(|c| c.is_alphanumeric() || c == '_')
    }

    fn highlighted(page: &str, fragment: &TextFragment) -> Option<(usize, usize)> {
        let blocks: Vec<String> = page
            .split(['\n', '\t'])
            .map(normalize)
            .filter(|block| !block.is_empty())
            .collect();
        let flat = blocks.join(" ").to_lowercase();
        let mut joins = Vec::new();
        let mut offset = 0;
        for block in &blocks {
            offset += block.to_lowercase().len();
            joins.push(offset);
            offset += 1;
        }
        let in_block = |at: usize, term: &str| {
            flat.get(at..).is_some_and(|rest| rest.starts_with(term))
                && !joins
                    .iter()
                    .any(|&join| join >= at && join < at + term.len())
        };
        let start_bounded = |at: usize, term: &str| {
            !(is_word_char(flat[..at].chars().next_back()) && is_word_char(term.chars().next()))
        };
        let end_bounded = |end: usize, term: &str| {
            !(is_word_char(term.chars().next_back()) && is_word_char(flat[end..].chars().next()))
        };
        let found = |term: &str, word_start_bounded: bool, word_end_bounded: bool| -> Vec<usize> {
            (0..flat.len())
                .filter(|&at| {
                    in_block(at, term)
                        && (!word_start_bounded || start_bounded(at, term))
                        && (!word_end_bounded || end_bounded(at + term.len(), term))
                })
                .collect()
        };
        let skip_whitespace = |from: usize| {
            let mut at = from;
            while flat.as_bytes().get(at) == Some(&b' ') {
                at += 1;
            }
            at
        };
        let start = fragment.start.to_lowercase();
        let prefix = fragment.prefix.as_deref().map(str::to_lowercase);
        let end = fragment.end.as_deref().map(str::to_lowercase);
        let suffix = fragment.suffix.as_deref().map(str::to_lowercase);
        let suffix_follows = |after: usize| {
            suffix.as_deref().is_none_or(|suffix| {
                let at = skip_whitespace(after);
                in_block(at, suffix) && end_bounded(at + suffix.len(), suffix)
            })
        };
        let start_must_end_at_boundary = end.is_some() || suffix.is_none();
        let starts: Vec<usize> = match &prefix {
            Some(prefix) => found(prefix, true, false)
                .into_iter()
                .map(|at| skip_whitespace(at + prefix.len()))
                .filter(|&at| {
                    in_block(at, &start)
                        && (!start_must_end_at_boundary || end_bounded(at + start.len(), &start))
                })
                .collect(),
            None => found(&start, true, start_must_end_at_boundary),
        };
        for at in starts {
            let from = at + start.len();
            let Some(end) = &end else {
                if suffix_follows(from) {
                    return Some((at, from));
                }
                continue;
            };
            return found(end, true, suffix.is_none())
                .into_iter()
                .find(|&begin| begin >= from && suffix_follows(begin + end.len()))
                .map(|begin| (at, begin + end.len()));
        }
        None
    }

    #[test]
    fn a_range_whose_end_words_repeat_inside_it_ends_where_the_selection_ends() {
        let page = article();
        let selected = format!("{SUMMARY} {DETAIL}");
        let after = " is a global collection of documents and other resources, linked by hyperlinks and URIs.";
        let fragment =
            choose_text_fragment(&context(&selected, "", after, &page)).expect("fragment");
        assert_eq!(
            highlighted(&page, &fragment),
            Some(span_of(&page, &selected)),
            "{fragment:?}"
        );
    }

    #[test]
    fn a_heading_and_its_paragraph_are_found_where_the_heading_repeats_in_the_contents() {
        let page = article();
        let selected = format!("Function\n{SUMMARY}");
        let after = format!(" {DETAIL} is a global collection of documents and other resources.");
        let fragment =
            choose_text_fragment(&context(&selected, "", &after, &page)).expect("fragment");
        assert_eq!(
            highlighted(&page, &fragment),
            Some(span_of(&page, &selected)),
            "{fragment:?}"
        );
    }

    #[test]
    fn text_the_page_shows_between_the_selected_blocks_does_not_hide_the_selection() {
        let page = article().replace("Function\n\nThe terms", "Function\n[edit]\n\nThe terms");
        let selected = format!("Function\n{SUMMARY}");
        let fragment = choose_text_fragment(&context(&selected, "", " The Internet", &page))
            .expect("fragment");
        let lowered = normalize(&page).to_lowercase();
        let (at, end) = highlighted(&page, &fragment).expect("a match");
        assert_eq!(Some(at), lowered.rfind("function"), "{fragment:?}");
        assert!(
            lowered[at..end].ends_with("the same thing."),
            "{fragment:?}"
        );
    }

    #[test]
    fn a_last_block_that_repeats_inside_the_selection_takes_the_words_after_it() {
        let lead: Vec<String> = (0..12).map(|n| format!("s{n}")).collect();
        let selected = format!("{} x {}\nx", lead[..10].join(" "), lead[10..].join(" "));
        let page = format!("{selected}\ntail words here");
        let fragment = choose_text_fragment(&context(&selected, "", "", &page)).expect("fragment");
        assert_eq!(fragment.suffix.as_deref(), Some("tail"), "{fragment:?}");
        assert_eq!(
            highlighted(&page, &fragment),
            Some(span_of(&page, &selected)),
            "{fragment:?}"
        );
    }

    #[test]
    fn a_prefix_never_takes_words_from_two_blocks() {
        let body = "one two three four five six seven eight nine ten eleven";
        let page = format!(
            "Chapter one\nThe end.\nFunction\n{body} tail one.\n\n\
             Chapter two\nThe end.\nFunction\n{body} tail two."
        );
        let selected = format!("Function\n{body}");
        let fragment = choose_text_fragment(&context(&selected, "", " tail two.", &page));
        assert_eq!(fragment, None, "{fragment:?}");
    }

    #[test]
    fn a_suffix_never_takes_words_from_two_blocks() {
        let lead: Vec<String> = (0..12).map(|n| format!("s{n}")).collect();
        let selected = format!(
            "{} x tail {}\nx",
            lead[..10].join(" "),
            lead[10..].join(" ")
        );
        let page = format!("{selected}\ntail\nagain\nzzz");
        let fragment = choose_text_fragment(&context(&selected, "", "", &page)).expect("fragment");
        assert_eq!(
            highlighted(&page, &fragment),
            Some(span_of(&page, &selected)),
            "{fragment:?}"
        );
    }

    #[test]
    fn a_selection_across_table_cells_is_a_range_of_its_cells() {
        let page = "Name\tRole\nAda Lovelace\tProgrammer\nAda Byron\tWriter";
        let selected = "Ada Lovelace\tProgrammer";
        let fragment = choose_text_fragment(&context(selected, "", "", page)).expect("fragment");
        assert_eq!(
            highlighted(page, &fragment),
            Some(span_of(page, selected)),
            "{fragment:?}"
        );
    }

    #[test]
    fn a_range_that_appears_twice_takes_context_to_name_the_second() {
        let words: Vec<String> = (0..14).map(|n| format!("w{n}")).collect();
        let selected = words.join(" ");
        let page = format!("alpha beta gamma {selected} delta omega {selected} sigma tau");
        let fragment =
            choose_text_fragment(&context(&selected, "delta omega ", " sigma tau", &page))
                .expect("fragment");
        let second = normalize(&page).rfind(&selected).unwrap();
        assert_eq!(
            highlighted(&page, &fragment),
            Some((second, second + selected.len())),
            "{fragment:?}"
        );
    }

    #[test]
    fn a_passage_whose_words_run_together_is_not_taken_for_the_selection() {
        let selected = "alpha beta gamma another delta epsilon zeta eta theta iota kappa lambda";
        let run_together = selected.replace("delta epsilon", "deltaepsilon");
        let page = format!("lead {run_together} between {selected} tail");
        let fragment = choose_text_fragment(&context(selected, "", "", &page)).expect("fragment");
        let second = normalize(&page).rfind(selected).unwrap();
        assert_eq!(
            highlighted(&page, &fragment),
            Some((second, second + selected.len())),
            "{fragment:?}"
        );
    }

    #[test]
    fn the_context_around_the_selection_beats_a_namesake_with_fewer_skipped_characters() {
        let body = "one two three four five six seven eight nine ten eleven";
        let selected = format!("Heading\n{body}");
        let page = format!("intro\nHeading\n{body} tailA\n\nactual\nHeading\n[edit]\n{body} tailB");
        let fragment = choose_text_fragment(&context(&selected, "actual ", " tailB", &page))
            .expect("fragment");
        let lowered = normalize(&page).to_lowercase();
        let (at, end) = highlighted(&page, &fragment).expect("a match");
        assert_eq!(Some(at), lowered.rfind("heading"), "{fragment:?}");
        assert_eq!(
            Some(end - "eleven".len()),
            lowered.rfind("eleven"),
            "{fragment:?}"
        );
    }

    #[test]
    fn an_earlier_match_inside_another_word_is_not_a_match_of_the_last_block() {
        let page = "Introduction\nThis paragraph explains how footnotes are added to documents with some examples.\nNotes";
        let fragment = choose_text_fragment(&context(page, "", "", page)).expect("fragment");
        assert_eq!(
            highlighted(page, &fragment),
            Some(span_of(page, page)),
            "{fragment:?}"
        );
    }

    #[test]
    fn an_earlier_match_inside_another_word_is_not_a_match_of_the_first_block() {
        let page = "A footnotes list.\nNotes\nand the paragraph under it runs on for more than ten words in all, so it is a range.";
        let selected = &page[page.find("Notes").unwrap()..];
        let fragment = choose_text_fragment(&context(selected, "", "", page)).expect("fragment");
        assert_eq!(fragment.prefix, None, "{fragment:?}");
        assert_eq!(
            highlighted(page, &fragment),
            Some(span_of(page, selected)),
            "{fragment:?}"
        );
    }

    #[test]
    fn a_suffix_may_follow_the_end_with_no_space_between_them() {
        let page = "heading\nx\nx.";
        let fragment =
            choose_text_fragment(&context("heading\nx\nx", "", ".", page)).expect("fragment");
        assert_eq!(
            fragment,
            TextFragment {
                prefix: None,
                start: "heading".into(),
                end: Some("x".into()),
                suffix: Some(".".into()),
            }
        );
        assert_eq!(
            highlighted(page, &fragment),
            Some(span_of(page, "heading\nx\nx"))
        );
    }

    #[test]
    fn a_prefix_may_touch_the_start_with_no_space_between_them() {
        let selected = "one two three four five six seven eight nine ten eleven twelve";
        let page = format!("x {selected} y ({selected}) z");
        let before = format!("x {selected} y (");
        let fragment =
            choose_text_fragment(&context(selected, &before, ") z", &page)).expect("fragment");
        assert_eq!(fragment.prefix.as_deref(), Some("("), "{fragment:?}");
        let second = page.rfind(selected).unwrap();
        assert_eq!(
            highlighted(&page, &fragment),
            Some((second, second + selected.len())),
            "{fragment:?}"
        );
    }

    #[test]
    fn a_prefix_and_a_longer_start_together_name_the_passage_when_neither_does_alone() {
        let words: Vec<String> = (0..24).map(|n| format!("w{n}")).collect();
        let selected = words.join(" ");
        let known = "k1 k2 k3 k4 k5";
        let page = [
            format!(
                "{known} {} qq r1 r2 r3 r4 r5 r6 r7 r8 r9 t1",
                words[..3].join(" ")
            ),
            format!("yy {} cc t2", words[..20].join(" ")),
            format!("{known} {selected} tail"),
        ]
        .join(" ");
        let before = format!("{known} ");
        let fragment =
            choose_text_fragment(&context(&selected, &before, " tail", &page)).expect("fragment");
        assert!(fragment.prefix.is_some(), "{fragment:?}");
        let last = page.rfind(&selected).unwrap();
        assert_eq!(
            highlighted(&page, &fragment),
            Some((last, last + selected.len())),
            "{fragment:?}"
        );
    }

    #[test]
    fn a_page_too_repetitive_to_search_within_the_limit_gets_no_link() {
        let run = "a ".repeat(750);
        let selected = format!("a x1 x2 {run}{run}b");
        let page = format!("{}a x1 x2 {run}x {run}b", "a ".repeat(80_000));
        assert_eq!(
            choose_text_fragment(&context(&selected, "", "", &page)),
            None
        );
    }

    #[test]
    fn skipped_characters_are_counted_as_characters_whatever_their_width() {
        let page = format!("a b c {} d e f g h i j k", "😀".repeat(9));
        let fragment = choose_text_fragment(&context("a b c\nd e f g h i j k", "", "", &page))
            .expect("fragment");
        assert_eq!(fragment.start, "a b c");
        assert_eq!(fragment.end.as_deref(), Some("i j k"));
    }

    proptest! {
        #[test]
        fn a_range_link_highlights_exactly_the_selection_or_nothing(
            words in proptest::collection::vec(("[a-c]{1,2}", any::<bool>()), 14..50),
            from in any::<prop::sample::Index>(),
            length in any::<prop::sample::Index>(),
        ) {
            let count = words.len();
            let first = from.index(count - 11);
            let last = first + 11 + length.index(count - first - 10);
            let join = |range: std::ops::Range<usize>| {
                let mut text = String::new();
                for i in range.clone() {
                    text.push_str(&words[i].0);
                    if i + 1 < range.end {
                        text.push(if words[i].1 { '\n' } else { ' ' });
                    }
                }
                text
            };
            let mut before = String::new();
            for i in (0..first).rev().take_while(|&i| !words[i].1) {
                before = format!("{} {before}", words[i].0);
            }
            let mut after = String::new();
            for (word, ends_block) in &words[last..] {
                after.push_str(&format!(" {word}"));
                if *ends_block {
                    break;
                }
            }
            let page = join(0..count);
            let selected = join(first..last);
            let ctx = context(&selected, &before, &after, &page);
            if let Some(fragment) = choose_text_fragment(&ctx) {
                let text = normalize(&page).to_lowercase();
                let found = highlighted(&page, &fragment);
                prop_assert!(
                    found.is_some_and(|(at, end)| text[at..end] == normalize(&selected).to_lowercase()),
                    "{fragment:?} for {selected:?} in {page:?}"
                );
            }
        }
    }

    #[test]
    fn a_selection_the_page_text_does_not_hold_gets_no_fragment() {
        let selected = (0..14)
            .map(|n| format!("w{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            choose_text_fragment(&context(&selected, "", "", "something else entirely")),
            None
        );
        assert_eq!(
            link_to_selection(
                "https://x.example/a",
                &context(&selected, "", "", "something else entirely")
            ),
            None
        );
    }

    #[test]
    fn a_short_selection_the_page_text_does_not_hold_gets_no_fragment() {
        for page in ["something else entirely", ""] {
            let held = context("quick brown", "The ", " fox", page);
            assert_eq!(choose_text_fragment(&held), None, "{page:?}");
            assert_eq!(link_to_selection("https://x.example/a", &held), None);
        }
        let partly = context("quick brown", "The ", " fox", "The quick red fox");
        assert_eq!(choose_text_fragment(&partly), None);
    }

    #[test]
    fn a_short_selection_the_page_text_holds_is_still_linked() {
        let held = context("Quick  Brown", "The ", " fox", "the QUICK brown\nfox");
        assert_eq!(
            choose_text_fragment(&held),
            Some(TextFragment {
                start: "Quick Brown".into(),
                ..TextFragment::default()
            })
        );
    }

    #[test]
    fn an_empty_selection_has_no_fragment() {
        assert_eq!(choose_text_fragment(&context(" \n ", "", "", "x")), None);
    }

    #[test]
    fn the_directive_replaces_an_old_one_and_keeps_the_anchor() {
        let fragment = TextFragment {
            prefix: Some("a-b".into()),
            start: "hello world".into(),
            end: Some("bye".into()),
            suffix: Some("c".into()),
        };
        assert_eq!(
            with_text_fragment("https://x.example/p#top:~:text=old", &fragment),
            "https://x.example/p#top:~:text=a%2Db-,hello%20world,bye,-c"
        );
        assert_eq!(
            with_text_fragment("https://x.example/p", &fragment),
            "https://x.example/p#:~:text=a%2Db-,hello%20world,bye,-c"
        );
    }
}
