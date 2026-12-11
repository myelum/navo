use std::ops::Range;

use super::{ItemRow, MenuItem, Row};

pub(super) fn matches(items: &[MenuItem], page: &[usize], query: &str) -> Vec<Row> {
    let mut walk = Walk {
        needle: query.trim().chars().flat_map(char::to_lowercase).collect(),
        path: page.to_vec(),
        crumb: Vec::new(),
        hits: Vec::new(),
    };
    walk.visit(items, Inherited::default());
    let mut hits = walk.hits;
    hits.sort_by_key(|(is_navo, row)| (!row.enabled, !(*is_navo && !row.hidden), *is_navo));
    hits.into_iter().map(|(_, row)| Row::Item(row)).collect()
}

#[derive(Clone, Copy)]
struct Inherited {
    hidden: bool,
    enabled: bool,
}

impl Default for Inherited {
    fn default() -> Self {
        Self {
            hidden: false,
            enabled: true,
        }
    }
}

struct Walk {
    needle: Vec<char>,
    path: Vec<usize>,
    crumb: Vec<String>,
    hits: Vec<(bool, ItemRow)>,
}

impl Walk {
    fn visit(&mut self, items: &[MenuItem], parent: Inherited) {
        for (index, item) in items.iter().enumerate() {
            if item.is_separator() {
                continue;
            }
            self.path.push(index);
            let state = Inherited {
                hidden: parent.hidden || item.hidden,
                enabled: parent.enabled && item.enabled,
            };
            if let Some(range) = find(&item.text, &self.needle) {
                let row = ItemRow {
                    crumb: self.crumb.clone(),
                    matched: Some(range),
                    hidden: state.hidden,
                    enabled: state.enabled,
                    ..ItemRow::new(self.path.clone(), item)
                };
                self.hits.push((item.is_navo(), row));
            }
            if let Some(children) = item.children() {
                self.crumb.push(item.text.clone());
                self.visit(children, state);
                self.crumb.pop();
            }
            self.path.pop();
        }
    }
}

fn find(text: &str, needle: &[char]) -> Option<Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    text.char_indices()
        .find_map(|(start, _)| match_at(&text[start..], needle).map(|end| start..start + end))
}

fn match_at(rest: &str, needle: &[char]) -> Option<usize> {
    let mut remaining = needle;
    for (at, c) in rest.char_indices() {
        for lower in c.to_lowercase() {
            match remaining.split_first() {
                Some((want, tail)) if *want == lower => remaining = tail,
                Some(_) => return None,
                None => break,
            }
        }
        if remaining.is_empty() {
            return Some(at + c.len_utf8());
        }
    }
    None
}
