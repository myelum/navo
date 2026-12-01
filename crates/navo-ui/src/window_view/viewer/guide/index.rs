//! Chapter index and live cross-chapter search engine for the in-app User Guide.

use std::ops::Range;

use navo_l10n::tr;
use navo_structured::markdown::{BlockKind, Document};

use super::cheat_sheet::CHEAT_GROUPS;

const MAX_SNIPPET_CHARS: usize = 160;
const MAX_HITS_PER_CHAPTER: usize = 12;

/// One top-level H2 chapter extracted from the embedded User Guide Markdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Chapter {
    pub slug: String,
    pub title: String,
    pub block_ix: usize,
    pub end_block_ix: usize,
}

/// One matching block inside a guide chapter with byte highlight spans inside `snippet`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SearchHit {
    pub chapter_ix: usize,
    pub chapter_title: String,
    pub block_ix: usize,
    pub snippet: String,
    pub match_ranges: Vec<Range<usize>>,
}

/// One matching shortcut entry from the structured Keyboard Cheat Sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CheatHit {
    pub group_title: String,
    pub action: String,
    pub keys: &'static [&'static str],
    pub match_ranges: Vec<Range<usize>>,
}

/// Aggregated cross-chapter + cheat-sheet matches for a live search query.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct SearchResult {
    pub total: usize,
    pub chapter_counts: Vec<usize>,
    pub hits: Vec<SearchHit>,
    pub cheat_hits: Vec<CheatHit>,
}

/// Generates a stable URL/ID slug from a chapter heading.
pub(super) fn slug(title: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    if out.ends_with('-') {
        out.pop();
    }
    out
}

/// Extracts H2 chapters from `doc`, skipping the redundant Markdown "Contents" list heading.
pub(super) fn build_chapters(doc: &Document) -> Vec<Chapter> {
    let blocks = doc.blocks();
    let mut starts: Vec<(usize, String)> = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if matches!(block.kind, BlockKind::Heading(2)) {
            let title = doc.text(block).trim().to_owned();
            if !title.is_empty() && !title.eq_ignore_ascii_case("contents") {
                starts.push((index, title));
            }
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(at, (block_ix, title))| {
            let end_block_ix = starts
                .get(at + 1)
                .map_or(blocks.len(), |(next_ix, _)| *next_ix);
            Chapter {
                slug: slug(title),
                title: title.clone(),
                block_ix: *block_ix,
                end_block_ix,
            }
        })
        .collect()
}

/// Finds all case-insensitive byte ranges of `needle_lower` inside `text`.
pub(super) fn find_ranges(text: &str, needle_lower: &str) -> Vec<Range<usize>> {
    if needle_lower.is_empty() {
        return Vec::new();
    }
    let hay = text.to_lowercase();
    if hay.len() != text.len() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut start = 0;
    while let Some(pos) = hay[start..].find(needle_lower) {
        let from = start + pos;
        let to = from + needle_lower.len();
        ranges.push(from..to);
        start = to;
    }
    ranges
}

fn clipped_snippet(text: &str, needle_lower: &str) -> (String, Vec<Range<usize>>) {
    let trimmed = text.trim();
    let snippet = match trimmed.char_indices().nth(MAX_SNIPPET_CHARS) {
        Some((at, _)) => format!("{}…", &trimmed[..at]),
        None => trimmed.to_owned(),
    };
    let ranges = find_ranges(&snippet, needle_lower);
    (snippet, ranges)
}

/// Searches every chapter block and every structured Cheat Sheet entry for `query`.
pub(super) fn search_guide(doc: &Document, chapters: &[Chapter], query: &str) -> SearchResult {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return SearchResult {
            chapter_counts: vec![0; chapters.len()],
            ..SearchResult::default()
        };
    }
    let mut result = SearchResult {
        chapter_counts: vec![0; chapters.len()],
        ..SearchResult::default()
    };
    let blocks = doc.blocks();
    for (chapter_ix, chapter) in chapters.iter().enumerate() {
        let mut shown_here = 0;
        let end = chapter.end_block_ix.min(blocks.len());
        for (block_ix, block) in blocks.iter().enumerate().take(end).skip(chapter.block_ix) {
            let text = doc.text(block);
            if !text.to_lowercase().contains(&needle) {
                continue;
            }
            result.chapter_counts[chapter_ix] += 1;
            result.total += 1;
            if shown_here < MAX_HITS_PER_CHAPTER {
                let (snippet, match_ranges) = clipped_snippet(text, &needle);
                result.hits.push(SearchHit {
                    chapter_ix,
                    chapter_title: chapter.title.clone(),
                    block_ix,
                    snippet,
                    match_ranges,
                });
                shown_here += 1;
            }
        }
    }
    collect_cheat_hits(&needle, &mut result);
    result
}

fn collect_cheat_hits(needle: &str, result: &mut SearchResult) {
    for group in CHEAT_GROUPS {
        let group_title = tr(group.title_key);
        let group_matches = group_title.to_lowercase().contains(needle);
        for item in group.items {
            let action = tr(item.action_key);
            let key_matches = item.keys.iter().any(|k| k.to_lowercase().contains(needle));
            if group_matches || action.to_lowercase().contains(needle) || key_matches {
                let match_ranges = find_ranges(&action, needle);
                result.cheat_hits.push(CheatHit {
                    group_title: group_title.clone(),
                    action,
                    keys: item.keys,
                    match_ranges,
                });
                result.total += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use navo_structured::markdown::parse;

    use super::{build_chapters, search_guide, slug};

    #[test]
    fn chapters_skip_contents_and_compute_ranges() {
        let md = "# Guide\n\n## Contents\n\n- [A](#a)\n\n## Start here\n\nHello\n\n## Working with files\n\nMulti-rename rocks\n";
        let doc = parse(md).expect("valid markdown");
        let chapters = build_chapters(&doc);
        let slugs: Vec<&str> = chapters.iter().map(|c| c.slug.as_str()).collect();
        assert_eq!(slugs, ["start-here", "working-with-files"]);
        assert!(chapters[0].end_block_ix == chapters[1].block_ix);
        assert_eq!(slug("Safety net and undo"), "safety-net-and-undo");
    }

    #[test]
    fn search_guide_counts_matches_across_chapters_and_cheat_sheet() {
        let md = "# Guide\n\n## Start here\n\nPress Ctrl+K.\n\n## Working with files\n\nUse Multi-rename for batches.\n";
        let doc = parse(md).expect("valid markdown");
        let chapters = build_chapters(&doc);
        let res = search_guide(&doc, &chapters, "multi-rename");
        assert!(res.total >= 2);
        assert_eq!(res.chapter_counts, [0, 1]);
        assert_eq!(res.hits.len(), 1);
        assert!(!res.hits[0].match_ranges.is_empty());
        assert!(!res.cheat_hits.is_empty());
    }
}
