//! Post-pass: long runs of short repeated items fold into one expandable line.
//! A pure function of the lines and the DOM tree; it knows nothing about how lines were made.

use super::*;

/// Repeated short items (episode lists, tag clouds, tiny-cell tables) cost a lot and rarely matter.
/// Fold them by DOM *structure*: only a run of lines that come from sibling elements of one parent
/// that share a tag+class signature counts as a list, so neighbouring content (a different
/// container) is never swallowed. Long items (search results, posts, comments) are left alone.
pub(super) const FOLD_MIN_ITEMS: usize = 24; // siblings with the same signature before a parent counts as a list
pub(super) const FOLD_MAX_ITEM_CHARS: usize = 60; // average chars per item: "short"
pub(super) const FOLD_KEEP_ITEMS: usize = 3; // sample items left visible

type ItemKey = (usize, (i64, u64));

pub(super) struct Folded {
    pub lines: Vec<Line>,
    /// the folded runs, numbered from `first_region_id`
    pub regions: Vec<Region>,
    /// serial of every hidden line -> the region that holds it
    pub hidden_in: HashMap<usize, u32>,
}

/// For every element: (item node, list key) if it is one of >= FOLD_MIN_ITEMS same-signature siblings.
fn list_items(t: &Tree) -> Vec<Option<ItemKey>> {
    let (sigs, count) = t.sig_counts();
    (0..t.n.node_type.len())
        .map(|i| {
            let key = (t.n.parent_index[i], sigs[i]);
            (t.n.node_type[i] == 1 && count.get(&key).copied().unwrap_or(0) >= FOLD_MIN_ITEMS).then_some((i, key))
        })
        .collect()
}

/// The list item a line belongs to: the nearest ancestor (of the node the line started at) that is
/// a member of a big same-signature sibling group.
fn item_of(t: &Tree, node: usize, items: &[Option<ItemKey>]) -> Option<ItemKey> {
    let mut a = node as i64;
    for _ in 0..16 {
        if a < 0 {
            return None;
        }
        if let Some(it) = items[a as usize] {
            return Some(it);
        }
        a = t.n.parent_index[a as usize];
    }
    None
}

/// `rows_extra`: serials merged into a table row by `tabulate`, keyed by the row's first serial,
/// so hiding a row hides everything that was merged into it.
pub(super) fn fold_lists(
    lines: Vec<Line>,
    t: &Tree,
    rows_extra: &HashMap<usize, Vec<usize>>,
    first_region_id: u32,
) -> Folded {
    let mut done = Folded { lines: Vec::with_capacity(lines.len()), regions: Vec::new(), hidden_in: HashMap::new() };
    if lines.is_empty() {
        return done;
    }
    let items = list_items(t);
    let tags: Vec<Option<ItemKey>> = lines
        .iter()
        .map(|l| if l.text.starts_with("[+ ") || l.text.starts_with('#') { None } else { item_of(t, l.node, &items) })
        .collect();
    let mut lines: Vec<Option<Line>> = lines.into_iter().map(Some).collect();
    let mut i = 0;
    while i < lines.len() {
        let Some((_, key)) = tags[i] else {
            done.lines.push(lines[i].take().unwrap());
            i += 1;
            continue;
        };
        let mut j = i;
        let mut distinct: Vec<usize> = Vec::new();
        let mut chars = 0usize;
        while j < lines.len() && tags[j].is_some_and(|(_, k)| k == key) {
            let item = tags[j].unwrap().0;
            if distinct.last() != Some(&item) {
                distinct.push(item);
            }
            chars += lines[j].as_ref().unwrap().text.chars().count();
            j += 1;
        }
        let short = chars <= FOLD_MAX_ITEM_CHARS * distinct.len();
        // rows that carry actions (a Book button next to its price) are never hidden
        let actions = (i..j).any(|x| lines[x].as_ref().is_some_and(|l| l.text.contains(CELL_SEP) && has_action(&l.text)));
        if distinct.len() >= FOLD_MIN_ITEMS && short && !actions {
            // keep the lines of the first few items as a sample
            let keep_until = distinct[FOLD_KEEP_ITEMS];
            let mut k = i;
            while k < j && tags[k].unwrap().0 != keep_until {
                done.lines.push(lines[k].take().unwrap());
                k += 1;
            }
            let hidden: Vec<Line> = (k..j).map(|x| lines[x].take().unwrap()).collect();
            let id = first_region_id + done.regions.len() as u32;
            for l in &hidden {
                done.hidden_in.insert(l.serial, id);
                for &e in rows_extra.get(&l.serial).into_iter().flatten() {
                    done.hidden_in.insert(e, id);
                }
            }
            done.lines.push(Line {
                text: format!(
                    "[+ list: {} more items ({} lines) - expand region {id}]",
                    distinct.len() - FOLD_KEEP_ITEMS,
                    hidden.len()
                ),
                y: hidden[0].y,
                y2: hidden[0].y,
                fixed: false,
                node: hidden[0].node,
                serial: usize::MAX,
            });
            done.regions.push(Region { id, kind: "list".into(), label: String::new(), lines: hidden.into_iter().map(|l| l.text).collect() });
        } else {
            for x in i..j {
                done.lines.push(lines[x].take().unwrap());
            }
        }
        i = j;
    }
    done
}
