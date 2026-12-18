//! The `screenshot` tool: a picture never goes out alone. Each comes with where it is (page,
//! section, the lines around it) and what the page's own markup says about it, so a canvas or an
//! unlabeled icon is something the reader can place, not just a bare image.

use super::*;

/// Lines and notes are cut to this many characters.
const LINE_MAX: usize = 160;
const NOTE_MAX: usize = 120;
/// Marked elements listed in the legend of a viewport picture.
const LEGEND_MAX: usize = 40;

fn clip(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        s
    } else {
        let mut t: String = s.chars().take(max).collect();
        t.push('…');
        t
    }
}

/// The picture and the text that goes with it, or why there is none.
pub(super) async fn take(s: &Session, args: &Value) -> std::result::Result<(Vec<u8>, String), String> {
    let grid = args["grid"].as_bool() == Some(true);
    let viewport_only = args["viewport_only"] == true;
    if viewport_only && (grid || args["id"].as_u64().is_none()) {
        return Err("--viewport-only requires an element ID and cannot be used with a grid".into());
    }
    match args["id"].as_u64() {
        Some(id) => {
            let id = id as u32;
            if s.element(id).is_none() {
                return Err(format!("unknown element id {id}; call read to refresh ids"));
            }
            let shot = if viewport_only {
                s.screenshot_visible_element(id).await
            } else {
                s.screenshot_of(id, grid).await
            };
            let (img, _) = shot.ok_or_else(|| {
                format!("element {id} has no visible box to take a picture of (hidden, or the page changed: call read)")
            })?;
            let mut text = element_text(s, id);
            if grid {
                text += "\nThe grid numbers are px from this element's top-left corner: the x and y that click_at takes with id.";
            }
            Ok((img, text))
        }
        None if args["marks"].as_bool() == Some(false) && !grid => {
            let (img, _) = s.screenshot().await.ok_or("could not take the screenshot")?;
            Ok((img, viewport_text(s, &[]).await))
        }
        None => {
            let marks = args["marks"].as_bool() != Some(false);
            let shot = s.marked_screenshot(grid, None, marks).await.ok_or("could not take the screenshot")?;
            let mut text = viewport_text(s, &shot.marked).await;
            if grid {
                text += "\nThe grid numbers are px from the top-left corner of the viewport: the x and y that click_at takes.";
            }
            Ok((shot.img, text))
        }
    }
}

/// The picture that follows a `click_at`: the viewport with a red cross where the click landed, so
/// the reader can see whether it hit what it meant to.
pub(super) async fn landing(s: &Session) -> Option<(Vec<u8>, String)> {
    let (x, y) = s.last_click?;
    let shot = s.marked_screenshot(false, Some((x, y)), true).await?;
    let text = format!(
        "Clicked at ({}, {}); the red cross on the picture is where. If it is not on the control you meant, read the position again and call click_at again.",
        x.round() as i64,
        y.round() as i64
    );
    Some((shot.img, text))
}

/// Which line of the page an element is on: the lines to search, and its index.
fn locate<'a>(p: &'a crate::reform::Reformed, id: u32) -> Option<(&'a [String], usize)> {
    let needle = format!("[{id} ");
    [p.lines.as_slice(), p.view_lines.as_slice()]
        .into_iter()
        .find_map(|ls| ls.iter().position(|l| l.contains(&needle)).map(|i| (ls, i)))
}

fn element_text(s: &Session, id: u32) -> String {
    let Some(e) = s.element(id) else { return String::new() };
    let mut out = format!("Picture of element {id}: {} {:?}", e.kind, e.label);
    let Some(p) = s.last.as_ref() else { return out };
    out += &format!("\nPage: {} ({})", clip(&p.title, 80), p.url);
    if let Some((ls, i)) = locate(p, id) {
        if let Some(h) = ls[..i].iter().rev().find(|l| l.trim_start().starts_with('#')) {
            out += &format!("\nSection: {}", h.trim_start_matches(['#', ' ']));
        }
        // the rest of its line (a table row, a caption), without the mark itself
        let own = ls[i].trim();
        let rest = match own.find(&format!("[{id} ")).and_then(|a| own[a..].find(']').map(|b| (a, a + b + 1))) {
            Some((a, b)) => format!("{} {}", &own[..a], &own[b..]),
            None => own.to_string(),
        };
        let rest = rest.trim().trim_matches('|').trim();
        if rest.chars().count() >= 3 {
            out += &format!("\nIn this line: {}", clip(rest, LINE_MAX));
        }
        let near = |j: Option<usize>| {
            j.and_then(|j| ls.get(j)).map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with("[+ ") && !l.starts_with('#'))
        };
        if let Some(l) = near(i.checked_sub(1)) {
            out += &format!("\nBefore it: {}", clip(l, LINE_MAX));
        }
        if let Some(l) = near(Some(i + 1)) {
            out += &format!("\nAfter it: {}", clip(l, LINE_MAX));
        }
    }
    if !e.note.is_empty() {
        out += &format!("\nThe page's markup says: {}", clip(&e.note, 2 * NOTE_MAX));
    }
    let [_, _, w, h] = e.rect;
    if w > 0.0 {
        out += &format!("\nSize: {}x{} px", w as i64, h as i64);
    }
    out
}

async fn viewport_text(s: &Session, marked: &[u32]) -> String {
    let (top, height, total) = s.viewport().await;
    let bottom = top + height;
    let mut out = match s.last.as_ref() {
        Some(p) => format!("Screenshot of \"{}\" ({}), showing y {}-{} of {} px.", clip(&p.title, 80), p.url, top as i64, bottom as i64, total as i64),
        None => "Screenshot of the current viewport.".to_string(),
    };
    if marked.is_empty() {
        return out;
    }
    out += "\nNumbers drawn on the picture are element ids you can use with click / type / select / screenshot (blue link, red button or click, orange picture or canvas, green other):";
    for &id in marked.iter().take(LEGEND_MAX) {
        let Some(e) = s.element(id) else { continue };
        let what = if e.label.starts_with(e.kind) { clip(&e.label, 60) } else { format!("{}: {}", e.kind, clip(&e.label, 60)) };
        out += &format!("\n[{id} {what}]");
        if !e.note.is_empty() {
            out += &format!(" {}", clip(&e.note, NOTE_MAX));
        }
    }
    if marked.len() > LEGEND_MAX {
        out += &format!("\n(+{} more numbered on the picture)", marked.len() - LEGEND_MAX);
    }
    out
}
