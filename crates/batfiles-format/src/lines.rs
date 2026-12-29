//! The lines of a manifest's text, and the comments and blank ones among them.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::document::{Comments, Line};

/// The bounds of the line that holds byte `at`, without its newline.
pub(crate) fn line_around(text: &str, at: usize) -> (usize, usize) {
    let start = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let end = text[at..]
        .find('\n')
        .map_or(text.len(), |length| at + length);
    (start, end)
}

/// The comments of the items at `spans`, by where each starts, and the lines after the last one,
/// within the brackets or braces at `outer`. What separates two items is only space, comments,
/// and a comma: a comment on the line where an item ends is beside it, and the lines after that
/// are above the next.
pub(crate) fn comments_between(
    text: &str,
    outer: Option<&Range<usize>>,
    spans: &[Range<usize>],
) -> (BTreeMap<usize, Comments>, Vec<Line>) {
    let mut comments: BTreeMap<usize, Comments> = BTreeMap::new();
    let Some(outer) = outer else {
        return (comments, Vec::new());
    };
    let mut from = outer.start + 1;
    let mut previous: Option<usize> = None;
    for span in spans {
        let (beside, above) = separated(&text[from..span.start]);
        let above = give_beside(&mut comments, previous, beside, above);
        comments.entry(span.start).or_default().above = above;
        from = span.end;
        previous = Some(span.start);
    }
    let (beside, closing) = separated(&text[from..outer.end - 1]);
    let closing = give_beside(&mut comments, previous, beside, closing);
    (comments, closing)
}

/// Put `beside` on the item that starts at `previous`, or first among `lines` if there is none.
fn give_beside(
    comments: &mut BTreeMap<usize, Comments>,
    previous: Option<usize>,
    beside: Option<String>,
    mut lines: Vec<Line>,
) -> Vec<Line> {
    match previous {
        Some(previous) => comments.entry(previous).or_default().beside = beside,
        None => lines.splice(0..0, beside.map(Line::Comment)).for_each(drop),
    }
    lines
}

/// The comment on the first line of `gap`, and the whole lines after it.
fn separated(gap: &str) -> (Option<String>, Vec<Line>) {
    match gap.split_once('\n') {
        Some((first, rest)) => (comment(first), whole_lines(rest)),
        None => (comment(gap), Vec::new()),
    }
}

/// The lines of `space` that end in a newline, and a comment on the last if there is one, which
/// is otherwise only the indentation of what follows.
pub(crate) fn whole_lines(space: &str) -> Vec<Line> {
    let mut lines: Vec<Line> = space
        .split('\n')
        .map(|line| comment(line).map_or(Line::Blank, Line::Comment))
        .collect();
    if let Some(Line::Blank) = lines.last() {
        lines.pop();
    }
    lines
}

/// The comment on a line that holds nothing else but space and a comma.
pub(crate) fn comment(line: &str) -> Option<String> {
    let start = line.find('#')?;
    Some(line[start..].trim_end().to_owned())
}
