//! Post-pass: repeated same-shaped cards become one table row each.
//! A pure function of the lines and the DOM tree; it knows nothing about how lines were made.

use super::*;

// ---------- repeated cards -> table rows ----------
// A list of same-shaped cards (flights, products, search results) is emitted as one block of lines
// per card. Here each card becomes ONE line, cells joined by " | ", so a price and the button that
// books it sit on the same line. Nothing is dropped except cells that are identical in every row
// (and carry no element), which are stated once above the rows. Structure only; no site rules.

pub(super) const CELL_SEP: &str = " | ";
pub(super) const ROW_MIN: usize = 3; // same-shaped siblings before they count as rows
pub(super) const ROW_MAX_LINES: usize = 12; // a card taller than this is content, not a row
pub(super) const ROW_MAX_CHARS: usize = 240;
pub(super) const CONST_CELL_MAX: usize = 40;

/// A line as a table cell: no list bullet, no heading hashes.
pub(super) fn cell_text(l: &str) -> &str {
    let t = l.trim();
    let t = t.strip_prefix("- ").unwrap_or(t);
    let h = t.trim_start_matches('#');
    if h.len() < t.len() && h.starts_with(' ') { h.trim_start() } else { t }
}

/// Does the line hold an action control (not just a link)? Markers look like `[12 button: Book]`.
pub(super) fn has_action(line: &str) -> bool {
    const KINDS: [&str; 8] = ["button", "click", "toggle", "input", "select", "combobox", "editable", "upload"];
    let mut rest = line;
    while let Some(p) = rest.find('[') {
        let after = &rest[p + 1..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && after.as_bytes().get(digits) == Some(&b' ') {
            let w = &after[digits + 1..];
            if KINDS.iter().any(|k| w.starts_with(k)) {
                return true;
            }
        }
        rest = after;
    }
    false
}

/// Rows made from the lines, and which serials were merged into which row.
pub(super) struct Rows {
    pub lines: Vec<Line>,
    /// serials merged into a row, keyed by the serial of the row's first line
    pub extra: HashMap<usize, Vec<usize>>,
}

/// Is `node` (or one of its ancestors) an ad root? An ad card can share its signature with the real
/// cards next to it (same tag, same class: that is the whole problem with ads), so this cannot be
/// answered from the signature alone - it has to climb from the line's own node.
fn under_ad_root(t: &Tree, node: usize, ad_roots: &std::collections::HashSet<usize>) -> bool {
    let mut a = node as i64;
    for _ in 0..16 {
        if a < 0 {
            return false;
        }
        if ad_roots.contains(&(a as usize)) {
            return true;
        }
        a = t.n.parent_index[a as usize];
    }
    false
}

/// `lines`, with every line that sits under an ad root pulled out, so neither of the two ad problems
/// reaches the grouping logic below: an ad row would read as one more real item with nothing to
/// tell the two apart, and - easy to miss - an ad sitting *between* two real cards would otherwise
/// break the run of consecutive same-shaped lines grouping depends on, so a list with an ad in the
/// middle would lose its grouping entirely rather than just that one card. Each pulled line is put
/// back afterwards, next to whichever output line the card before it (if any) became.
pub(super) fn tabulate(lines: Vec<Line>, t: &Tree, ad_roots: &std::collections::HashSet<usize>) -> Rows {
    if ad_roots.is_empty() {
        return tabulate_inner_mapped(lines, t, ad_roots).0;
    }
    let mut kept: Vec<Line> = Vec::with_capacity(lines.len());
    let mut pulled: Vec<(usize, Line)> = Vec::new(); // (kept.len() at the time, the line)
    for l in lines {
        if under_ad_root(t, l.node, ad_roots) {
            pulled.push((kept.len(), l));
        } else {
            kept.push(l);
        }
    }
    if pulled.is_empty() {
        return tabulate_inner_mapped(kept, t, ad_roots).0;
    }
    let (rows, pos_of) = tabulate_inner_mapped(kept, t, ad_roots);
    let mut out = rows.lines;
    let mut extra = rows.extra;
    // put each pulled line back right before the output line its next real neighbour became (or at
    // the end, if it was the last thing on the page); several pulled lines at the same spot keep
    // their original order relative to each other
    for (kept_at, line) in pulled.into_iter().rev() {
        let at = pos_of.get(kept_at).copied().unwrap_or(out.len());
        out.insert(at.min(out.len()), line);
    }
    // a merged row's serial now sits at a different position than when `extra` was built, but
    // `extra` is keyed by serial, not position, so it still points at the right row
    let _ = &mut extra;
    Rows { lines: out, extra }
}

/// `tabulate_inner_mapped`, plus for every input line the index, in the *output*, of the line it
/// became or was folded into - needed only to put pulled (ad) lines back in the right place.
///
/// `ad_roots` is consulted once more here, for a narrower reason than keeping an ad card out of a
/// row (its lines are already gone by this point): a signature's sibling count still includes an ad
/// card that shares it, so without this, exactly two real cards plus one same-shaped ad would still
/// clear ROW_MIN and group the two real ones - one card short of what ROW_MIN is meant to require.
fn tabulate_inner_mapped(lines: Vec<Line>, t: &Tree, ad_roots: &std::collections::HashSet<usize>) -> (Rows, Vec<usize>) {
    let mut extra: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut pos_of = vec![0usize; lines.len()];
    if lines.len() < ROW_MIN * 2 {
        let len = lines.len();
        for (i, p) in pos_of.iter_mut().enumerate().take(len) {
            *p = i;
        }
        return (Rows { lines, extra }, pos_of);
    }
    let (sigs, mut count) = t.sig_counts();
    for &i in ad_roots {
        if t.n.node_type.get(i) == Some(&1) {
            if let Some(c) = count.get_mut(&(t.n.parent_index[i], sigs[i])) {
                *c = c.saturating_sub(1);
            }
        }
    }
    let is_member = |i: usize| t.n.node_type[i] == 1 && count.get(&(t.n.parent_index[i], sigs[i])).copied().unwrap_or(0) >= ROW_MIN;
    // for each line: the group-member ancestors it sits under, innermost first
    let chains: Vec<Vec<usize>> = lines
        .iter()
        .map(|l| {
            let tx = l.text.trim_start();
            let mut v = Vec::new();
            // (a heading inside a card is the card's title; the size limits keep section
            // headings with their long bodies from being squeezed into one row)
            if tx.starts_with("[+ ") || tx.starts_with('↳') {
                return v;
            }
            let mut a = l.node as i64;
            for _ in 0..16 {
                if a < 0 {
                    break;
                }
                if is_member(a as usize) {
                    v.push(a as usize);
                }
                a = t.n.parent_index[a as usize];
            }
            v
        })
        .collect();
    // size of every candidate card
    let mut stats: HashMap<usize, (usize, usize)> = HashMap::new();
    for (c, l) in chains.iter().zip(&lines) {
        let n = l.text.chars().count();
        for &m in c {
            let e = stats.entry(m).or_default();
            e.0 += 1;
            e.1 += n;
        }
    }
    // each line belongs to the outermost card that is still small enough to be a row
    let tags: Vec<Option<(usize, (i64, u64))>> = chains
        .iter()
        .map(|c| {
            c.iter().rev().find_map(|&m| {
                let (n_lines, chars) = stats[&m];
                ((2..=ROW_MAX_LINES).contains(&n_lines) && chars <= ROW_MAX_CHARS).then(|| (m, (t.n.parent_index[m], sigs[m])))
            })
        })
        .collect();

    let mut out: Vec<Line> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let mut j = i;
        let mut starts: Vec<usize> = Vec::new(); // first line of each card in the run
        if let Some((_, key)) = tags[i] {
            while j < lines.len() && tags[j].is_some_and(|(_, k)| k == key) {
                if j == i || tags[j].unwrap().0 != tags[j - 1].unwrap().0 {
                    starts.push(j);
                }
                j += 1;
            }
        }
        if starts.len() < ROW_MIN {
            // not a run of rows: keep the first line, retry from the next
            pos_of[i] = out.len();
            out.push(lines[i].clone());
            i += 1;
            continue;
        }
        let mut bounds = starts.clone();
        bounds.push(j);
        let mut rows: Vec<Vec<&str>> = (0..starts.len())
            .map(|r| lines[bounds[r]..bounds[r + 1]].iter().map(|l| cell_text(&l.text)).collect())
            .collect();
        // cells that are the same in every row and hold no element are said once
        let mut same: Vec<String> = Vec::new();
        let cols = rows[0].len();
        if cols >= 3 && rows.iter().all(|r| r.len() == cols) {
            let keep: Vec<bool> = (0..cols)
                .map(|c| {
                    let v = rows[0][c];
                    !(v.chars().count() <= CONST_CELL_MAX && !v.contains('[') && rows.iter().all(|r| r[c] == v))
                })
                .collect();
            if keep.iter().any(|&k| k) && keep.iter().any(|&k| !k) {
                same = (0..cols).filter(|&c| !keep[c]).map(|c| rows[0][c].to_string()).collect();
                for r in rows.iter_mut() {
                    *r = r.iter().enumerate().filter(|(c, _)| keep[*c]).map(|(_, v)| *v).collect();
                }
            }
        }
        if !same.is_empty() {
            let at = &lines[i];
            out.push(Line {
                text: format!("[{} rows; same in every row: {}]", rows.len(), same.join(", ")),
                y: at.y,
                y2: at.y,
                fixed: at.fixed,
                node: at.node,
                serial: usize::MAX,
            });
        }
        for (r, cells) in rows.iter().enumerate() {
            let (a, b) = (bounds[r], bounds[r + 1]);
            let first = &lines[a];
            let out_at = out.len();
            for p in &mut pos_of[a..b] {
                *p = out_at;
            }
            out.push(Line {
                text: cells.join(CELL_SEP),
                y: first.y,
                y2: lines[a..b].iter().map(|l| l.y2).fold(first.y2, f64::max),
                fixed: first.fixed,
                node: first.node,
                serial: first.serial,
            });
            let merged: Vec<usize> = lines[a + 1..b].iter().map(|l| l.serial).filter(|&s| s != usize::MAX).collect();
            if !merged.is_empty() && first.serial != usize::MAX {
                extra.insert(first.serial, merged);
            }
        }
        i = j;
    }
    (Rows { lines: out, extra }, pos_of)
}
