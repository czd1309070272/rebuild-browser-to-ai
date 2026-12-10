//! Turning a reformed page into text for the AI: pagination, viewport, outline, find.

pub(super) const DEFAULT_BUDGET: usize = 8_000; // chars per page

pub(super) const MAX_LINE: usize = 1_500;

/// below this many chars a page is returned whole after an action: a diff would save nothing
const MIN_DIFF_PAGE: usize = 1_500;

/// lines listed under "appeared after this action"
pub(super) const NEW_LINES_MAX: usize = 15;

/// Lines longer than MAX_LINE are split (at a space when possible) instead of cut, so no text is
/// ever unreachable; continuation pieces start with "… ".
pub(super) fn chunk_lines(lines: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    for l in lines {
        let chars: Vec<char> = l.chars().collect();
        if chars.len() <= MAX_LINE {
            out.push(l.clone());
            continue;
        }
        let mut start = 0;
        while start < chars.len() {
            let mut end = (start + MAX_LINE).min(chars.len());
            if end < chars.len() {
                if let Some(sp) = (start + MAX_LINE / 2..end).rev().find(|&k| chars[k] == ' ') {
                    end = sp;
                }
            }
            let piece: String = chars[start..end].iter().collect();
            out.push(if start == 0 { piece } else { format!("… {}", piece.trim_start()) });
            start = end;
        }
    }
    out
}

/// Split lines into pages of at most `budget` chars (never splitting a line) and render one.
pub(super) fn paginate(lines: &[String], budget: usize) -> Vec<(usize, usize)> {
    let mut pages: Vec<(usize, usize)> = Vec::new();
    let (mut start, mut used) = (0usize, 0usize);
    for (i, l) in lines.iter().enumerate() {
        let len = l.chars().count() + 1;
        if used + len > budget && i > start {
            pages.push((start, i));
            start = i;
            used = 0;
        }
        used += len;
    }
    pages.push((start, lines.len()));
    pages
}

pub(super) fn render(head: &str, lines: &[String], pageno: usize, budget: usize) -> String {
    let chunked = chunk_lines(lines);
    let lines = &chunked[..];
    let pages = paginate(lines, budget);
    let total = pages.len();
    if pageno > total {
        return format!("{head}\n\n(page {pageno} out of range; this page has {total} page(s))");
    }
    let (a, b) = pages[pageno - 1];
    let total_chars: usize = lines.iter().map(|l| l.chars().count() + 1).sum();
    // one page needs no page counter
    let mut out = if total == 1 {
        format!("{head}\n\n")
    } else {
        format!("{head}\n[page {pageno}/{total}, {total_chars} chars total]\n\n")
    };
    for l in &lines[a..b] {
        out.push_str(l);
        out.push('\n');
    }
    if pageno < total {
        out.push_str(&format!("[… more: read page={}]", pageno + 1));
    }
    out
}

/// After an action that left the page where it was: only the lines that are new or different (with
/// their ids) instead of the whole page again. A line counts as unchanged only when its text, ids
/// included, is identical to the one before, so every id that is not shown still means what it meant.
/// None when the page is small, or changed so much that the whole page is the better answer.
pub(super) fn render_changes(
    head: &str,
    lines: &[String],
    before: &[String],
    budget: usize,
) -> Option<String> {
    let total: usize = lines.iter().map(|l| l.chars().count() + 1).sum();
    if total < MIN_DIFF_PAGE {
        return None;
    }
    let mut left: std::collections::HashMap<&str, usize> = Default::default();
    for l in before {
        *left.entry(l.as_str()).or_insert(0) += 1;
    }
    let mut changed: Vec<&String> = Vec::new();
    let mut kept: Vec<&str> = Vec::new(); // unchanged lines, in their order now
    for l in lines {
        match left.get_mut(l.as_str()) {
            Some(n) if *n > 0 => {
                *n -= 1;
                kept.push(l);
            }
            _ => changed.push(l),
        }
    }
    let gone: usize = left.values().sum();
    // the same lines in another order (a sort, a reshuffle) is a change a diff of lines cannot show
    let mut owed: std::collections::HashMap<&str, usize> = Default::default();
    for l in &kept {
        *owed.entry(l).or_insert(0) += 1;
    }
    let before_kept = before.iter().filter(|l| match owed.get_mut(l.as_str()) {
        Some(n) if *n > 0 => {
            *n -= 1;
            true
        }
        _ => false,
    });
    if !before_kept.map(String::as_str).eq(kept.iter().copied()) {
        return None;
    }
    let changed_chars: usize = changed.iter().map(|l| l.chars().count() + 1).sum();
    if changed_chars * 10 > total * 6 {
        return None;
    }
    let mut out = format!("{head}\n");
    if changed.is_empty() && gone == 0 {
        out.push_str(&format!(
            "[nothing on the page changed ({} lines); ids are as before]\n",
            lines.len()
        ));
        return Some(out);
    }
    if changed.is_empty() {
        // lines only disappeared: say which (a closed dialog, a removed row)
        let mut owed2: std::collections::HashMap<&str, usize> = left.clone();
        out.push_str(&format!(
            "[changed: {gone} lines gone, nothing new; other lines and their ids as before]\n"
        ));
        let mut shown = 0usize;
        // a dialog that closed: its marker line says it all, not every line it held
        if let Some(d) = before.iter().find(|l| l.starts_with("-- ") && l.contains("dialog") && owed2.get(l.as_str()).is_some_and(|n| *n > 0)) {
            let name = d.trim_start_matches("-- ").split(':').next().unwrap_or("dialog");
            out.clear();
            out.push_str(&format!("{head}\n[{name} closed ({gone} lines gone); ids of the rest are as before, read shows the whole page]\n"));
            return Some(out);
        }
        for l in before {
            if shown >= 4 {
                out.push_str("[… more lines gone]\n");
                break;
            }
            if let Some(n) = owed2.get_mut(l.as_str()).filter(|n| **n > 0) {
                *n -= 1;
                out.push_str(&format!("gone: {}\n", l.chars().take(110).collect::<String>()));
                shown += 1;
            }
        }
        return Some(out);
    }
    out.push_str(&format!(
        "[changed: {} new or different lines of {}, {gone} gone; other lines and their ids as before]\n\n",
        changed.len(),
        lines.len()
    ));
    let owned: Vec<String> = changed.iter().map(|l| (*l).clone()).collect();
    let mut used = 0usize;
    let all = chunk_lines(&owned);
    for (k, l) in all.iter().enumerate() {
        let len = l.chars().count() + 1;
        if used + len > budget && k > 0 {
            out.push_str(&format!("[… {} more changed lines not shown; read shows the whole page]\n", all.len() - k));
            break;
        }
        used += len;
        out.push_str(l);
        out.push('\n');
    }
    Some(out)
}

/// Lines whose document position falls inside the viewport, in output order.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_viewport(
    head: &str,
    page: &crate::reform::Reformed,
    seen: &std::collections::HashSet<String>,
    prev_keys: Option<&std::collections::HashSet<String>>,
    top: f64,
    vh: f64,
    doc_h: f64,
    budget: usize,
    shown_now: &mut std::collections::HashSet<String>,
) -> String {
    let (lo, hi) = (top, top + vh);
    let mut out = format!(
        "{head}\n[viewport y={}..{} of {} px{}{}]\n\n",
        top as i64,
        (top + vh).min(doc_h.max(vh)) as i64,
        doc_h as i64,
        if top <= 0.0 { ", at top" } else { "" },
        if top + vh >= doc_h - 2.0 { ", at bottom" } else { ", scroll down for more" },
    );
    let (mut used, mut shown, mut cut, mut pinned, mut repeated) = (0usize, 0usize, false, 0usize, 0usize);
    let mut folded: Vec<(u32, usize)> = Vec::new(); // region, lines of it on this screen
    // Content that loaded above the screen after the AI scrolled past it (lazy comments, late
    // inserts) would otherwise never be seen: lines above the viewport that did not exist in the
    // previous snapshot are shown first.
    let mut above = 0usize;
    if let Some(prev) = prev_keys {
        for k in 0..page.view_lines.len() {
            let l = &page.view_lines[k];
            if page.view_y2[k] >= lo || page.view_fixed[k] || page.hidden_in.contains_key(&page.view_serial[k]) {
                continue;
            }
            let key = strip_ids(l);
            if prev.contains(&content_key(l)) {
                continue;
            }
            let len = l.chars().count() + 1;
            if used + len > budget / 2 {
                break;
            }
            if above == 0 {
                out.push_str("[appeared above the screen since the last read:]\n");
            }
            above += 1;
            used += len;
            out.push_str(l);
            out.push('\n');
            shown_now.insert(format!("{key}@{}", page.view_y[k].round() as i64));
        }
        if above > 0 {
            out.push_str("[on screen now:]\n");
        }
    }
    for k in 0..page.view_lines.len() {
        let (l, y, y2) = (&page.view_lines[k], page.view_y[k], page.view_y2[k]);
        // a line belongs to this screen if any part of it is on screen
        if y2 < lo || y > hi {
            continue;
        }
        // fixed/sticky headers and sidebars repeat on every screen: leave them out of scroll output
        if page.view_fixed[k] {
            pinned += 1;
            continue;
        }
        // folded parts (long lists, big nav) stay folded here too: one placeholder per region
        if let Some(&r) = page.hidden_in.get(&page.view_serial[k]) {
            match folded.iter_mut().find(|(id, _)| *id == r) {
                Some((_, n)) => *n += 1,
                None => {
                    folded.push((r, 1));
                    let kind = page.regions.iter().find(|x| x.id == r).map_or("list", |x| x.kind.as_str());
                    let ph = format!("[+ {kind} region {r} continues here - expand region {r}]");
                    out.push_str(&ph);
                    out.push('\n');
                    used += ph.len() + 1;
                }
            }
            continue;
        }
        // the same line at the same place was shown by the previous scroll (screen overlap): skip.
        // Same text elsewhere on the page is a different line and is kept.
        let key = format!("{}@{}", strip_ids(l), y.round() as i64);
        shown_now.insert(key.clone());
        if seen.contains(&key) {
            repeated += 1;
            continue;
        }
        let len = l.chars().count() + 1;
        if used + len > budget && shown > 0 {
            cut = true;
            break;
        }
        used += len;
        shown += 1;
        out.push_str(l);
        out.push('\n');
    }
    if repeated > 0 {
        out.push_str(&format!("[{repeated} lines already shown by the previous scroll omitted]\n"));
    }
    if pinned > 0 {
        out.push_str(&format!("[{pinned} lines of fixed/sticky header or sidebar omitted; read shows them]\n"));
    }
    if shown == 0 {
        out.push_str("(nothing readable in this viewport; scroll further, or use read to see the whole page)\n");
    } else if cut {
        out.push_str("[… viewport content truncated by budget; raise budget or scroll in smaller steps]\n");
    }
    out
}

/// Heading level of an output line ("## Foo" -> 2), if it is a heading.
pub(super) fn heading_level(l: &str) -> Option<usize> {
    let n = l.bytes().take_while(|&b| b == b'#').count();
    (n > 0 && n <= 6 && l.as_bytes().get(n) == Some(&b' ')).then_some(n)
}

/// Section k (1-based, as numbered by outline) = from its heading to the next heading of the same or
/// a higher level.
pub(super) fn section_range(lines: &[String], k: usize) -> Option<(usize, usize)> {
    let heads: Vec<(usize, usize)> =
        lines.iter().enumerate().filter_map(|(i, l)| heading_level(l).map(|lv| (i, lv))).collect();
    let &(start, lv) = heads.get(k.checked_sub(1)?)?;
    let end = heads.iter().find(|&&(i, l2)| i > start && l2 <= lv).map_or(lines.len(), |&(i, _)| i);
    Some((start, end))
}

pub(super) fn render_outline(head: &str, lines: &[String], budget: usize) -> String {
    let heads: Vec<(usize, usize)> =
        lines.iter().enumerate().filter_map(|(i, l)| heading_level(l).map(|lv| (i, lv))).collect();
    let mut out = format!("{head}\n[outline: {} headings; read section=N to read one]\n\n", heads.len());
    if heads.is_empty() {
        out.push_str("(this page has no headings; use find to look for text, or read page=N)\n");
        return out;
    }
    let lens: Vec<usize> = lines.iter().map(|l| l.chars().count() + 1).collect();
    for (k, &(i, lv)) in heads.iter().enumerate() {
        let end = heads.iter().skip(k + 1).find(|&&(_, l2)| l2 <= lv).map_or(lines.len(), |&(j, _)| j);
        let size: usize = lens[i..end].iter().sum();
        let title = lines[i][lv + 1..].trim();
        let line = format!("{}§{} {} ({} chars)\n", "  ".repeat(lv.saturating_sub(1)), k + 1, title, size);
        if out.len() + line.len() > budget {
            out.push_str("[… outline truncated by budget]\n");
            break;
        }
        out.push_str(&line);
    }
    out
}

/// Lines containing the query (case-insensitive; falls back to "all words present"), each with the
/// section it sits in. Searches everything, including collapsed regions.
pub(super) fn render_find(head: &str, lines: &[String], query: &str, budget: usize) -> String {
    let q = query.trim().to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    if words.is_empty() {
        return format!("{head}\n(empty query)");
    }
    let lower: Vec<String> = lines.iter().map(|l| l.to_lowercase()).collect();
    let mut hits: Vec<usize> = (0..lines.len()).filter(|&i| lower[i].contains(&q)).collect();
    let mut mode = "exact";
    if hits.is_empty() && words.len() > 1 {
        hits = (0..lines.len()).filter(|&i| words.iter().all(|w| lower[i].contains(w))).collect();
        mode = "all words";
    }
    let mut out = format!("{head}\n[find {query:?}: {} matching lines ({mode})]\n\n", hits.len());
    if hits.is_empty() {
        out.push_str("(no match; try fewer or different words, or outline to see the sections)\n");
        return out;
    }
    let mut section = String::new();
    let mut last_section_shown = String::new();
    let mut next = 0;
    for (i, l) in lines.iter().enumerate() {
        if heading_level(l).is_some() {
            section = l.clone();
        }
        if next >= hits.len() {
            break;
        }
        if hits[next] != i {
            continue;
        }
        next += 1;
        let mut block = String::new();
        if section != last_section_shown && !section.is_empty() && &section != l {
            block.push_str(&format!("in {}\n", section.chars().take(100).collect::<String>()));
            last_section_shown = section.clone();
        }
        block.push_str("> ");
        block.push_str(&window(l, &lower[i], words[0], 300));
        block.push('\n');
        if out.len() + block.len() > budget {
            out.push_str(&format!("[… {} more matches not shown; narrow the query]\n", hits.len() - next + 1));
            break;
        }
        out.push_str(&block);
    }
    out
}

/// At most `max` chars of `line`, centred on the first occurrence of `word`.
pub(super) fn window(line: &str, lower: &str, word: &str, max: usize) -> String {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= max {
        return line.to_string();
    }
    let at = lower.find(word).map(|b| lower[..b].chars().count()).unwrap_or(0);
    let start = at.saturating_sub(max / 3).min(chars.len() - max);
    let mut s: String = chars[start..start + max].iter().collect();
    if start > 0 {
        s.insert(0, '…');
    }
    if start + max < chars.len() {
        s.push('…');
    }
    s
}

/// What a line says, ignoring how it is wrapped: ids, "click:"/"button:" markers and brackets go, so
/// text that merely became clickable after hydration still counts as the same content.
pub(super) fn content_key(l: &str) -> String {
    strip_ids(l)
        .replace("click: ", "")
        .replace("button: ", "")
        .chars()
        .filter(|c| !matches!(c, '[' | ']'))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A line with element ids removed ("[12 foo]" -> "[foo]"), so lines compare equal across snapshots
/// even when lazy content shifted the numbering.
pub(super) fn strip_ids(l: &str) -> String {
    let b = l.as_bytes();
    let mut out = String::with_capacity(l.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'[' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && j < b.len() && b[j] == b' ' {
                out.push('[');
                i = j + 1;
                continue;
            }
        }
        let ch = l[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
