//! The DOM walk: turns elements into lines, handles regions, replies and pinned chrome.

use super::*;

/// Max height (CSS px) of a fixed/sticky box treated as pinned chrome: half the 800px viewport.
pub(super) const PINNED_MAX_H: f64 = 400.0;

impl<'a> Ctx<'a> {
    pub(super) fn walk_children(&mut self, i: usize) {
        let mut c = self.first_child[i];
        while c >= 0 {
            self.walk(c as usize);
            c = self.next_sib[c as usize];
        }
    }

    pub(super) fn walk(&mut self, i: usize) {
        self.node_now = i;
        if let Some(b) = self.bounds(i) {
            if b.len() >= 2 {
                self.last_y = b[1];
                if b.len() >= 4 {
                    self.last_y2 = b[1] + b[3];
                }
            }
        }
        match self.n.node_type[i] {
            9 | 11 => self.walk_children(i), // document / fragment
            3 => {
                if self.text_visible(i) {
                    let v = self.s(self.n.node_value[i]);
                    // Layout, not markup, decides whether two pieces touch: if this text sits
                    // below or clearly right of the previous one, keep them apart.
                    if !v.trim().is_empty() {
                        if let Some(b) = self.bounds(i).filter(|b| b.len() >= 4 && b[2] > 0.0) {
                            if let Some((right, top, bottom)) = self.prev_text {
                                let stacked = b[1] >= bottom - 1.0 && b[1] > top + 1.0;
                                let gap = b[0] - right > 1.5;
                                if (stacked || gap)
                                    && !self.cur.is_empty()
                                    && !self.cur.ends_with(' ')
                                    && !v.starts_with(char::is_whitespace)
                                {
                                    self.cur.push(' ');
                                }
                            }
                            self.prev_text = Some((b[0] + b[2], b[1], b[1] + b[3]));
                        }
                    }
                    match is_count(v).then(|| self.number_label(self.n.parent_index[i])).flatten() {
                        Some(lbl) => {
                            let lead = if v.starts_with(char::is_whitespace) { " " } else { "" };
                            let tail = if v.ends_with(char::is_whitespace) { " " } else { "" };
                            self.push_text(&format!("{lead}{} {lbl}{tail}", v.trim()));
                        }
                        None => self.push_text(v),
                    }
                }
            }
            1 => self.walk_element(i),
            _ => {}
        }
    }

    pub(super) fn walk_element(&mut self, i: usize) {
        let raw = self.name(i);
        if raw.starts_with("::") {
            // a clearfix (`content:"."; visibility:hidden; height:0`) generates text nobody sees
            let unseen = self.style(i, 0) == "hidden" || self.bounds(i).is_some_and(|b| b.len() >= 4 && b[3] <= 0.5);
            if (raw == "::before" || raw == "::after") && self.has_layout(i) && !unseen {
                if let Some(t) = self.pseudo_text(i) {
                    let t = t.trim().trim_matches('"');
                    if !t.is_empty() {
                        self.push_text(&format!(" {t} "));
                    }
                }
            }
            return;
        }
        // Only a *short* fixed/sticky box repeats on every screen (headers, toolbars, small
        // sidebars). Whole content columns are often sticky too, but they scroll like normal text.
        if let Some(d) = self.depth_attr(i) {
            if !self.has_text(i) {
                // an empty spacer that carries the depth (indent cells): applies to the line it starts
                if self.cur.trim().is_empty() {
                    self.pending_depth = Some(d);
                } else {
                    self.cur_depth = d;
                }
            } else {
                // a container that states its own level: everything inside is at that depth
                if !self.cur.trim().is_empty() {
                    self.flush();
                }
                let saved = std::mem::replace(&mut self.reply_depth, d);
                self.walk_element_reply(i);
                if !self.cur.trim().is_empty() {
                    self.flush();
                }
                self.reply_depth = saved;
                return;
            }
        }
        self.walk_element_reply(i);
    }

    pub(super) fn walk_element_reply(&mut self, i: usize) {
        if self.is_reply_container(i) {
            if !self.cur.trim().is_empty() {
                self.flush();
            }
            // a reply container directly wrapping another (nothing emitted in between) is one level
            let wrapper = self.reply_stack.last().is_some_and(|&n| n == self.lines.len());
            if !wrapper {
                self.reply_depth += 1;
            }
            self.reply_stack.push(self.lines.len());
            self.walk_element_pos(i);
            if !self.cur.trim().is_empty() {
                self.flush();
            }
            self.reply_stack.pop();
            if !wrapper {
                self.reply_depth -= 1;
            }
            return;
        }
        self.walk_element_pos(i);
    }

    pub(super) fn walk_element_pos(&mut self, i: usize) {
        let pos = self.style(i, 3);
        let short = self.bounds(i).is_some_and(|b| b.len() >= 4 && b[3] <= PINNED_MAX_H);
        if (pos == "fixed" || pos == "sticky") && short {
            self.fixed_depth += 1;
            self.walk_element_ad(i);
            self.fixed_depth -= 1;
            return;
        }
        self.walk_element_ad(i);
    }

    pub(super) fn walk_element_inner(&mut self, i: usize) {
        let name = self.name(i).to_ascii_lowercase();
        let name = name.as_str();
        if name == "iframe" && self.first_child[i] >= 0 && self.shown(i) && self.bounds(i).is_some_and(|b| b.len() >= 4 && b[2] >= 40.0 && b[3] >= 24.0) {
            // the frame's own document was grafted in: read it like the rest of the page, under a heading line
            let title = self.attr(i, "title").map(str::trim).filter(|t| !t.is_empty()).map(|t| format!(" {t:?}")).unwrap_or_default();
            self.flush();
            self.put(&format!("-- iframe{title} --"));
            self.flush();
            self.walk_children(i);
            self.flush();
            return;
        }
        if matches!(name, "iframe" | "canvas" | "object" | "embed") {
            self.embedded(i, name);
            return;
        }
        // a player is not text: say it is there and where its address can be had
        if matches!(name, "video" | "audio") && self.shown(i) {
            let b = self.bounds(i).filter(|b| b.len() >= 4);
            let size = b.filter(|_| name == "video").map(|b| format!(" {}x{}", b[2] as i64, b[3] as i64)).unwrap_or_default();
            self.flush();
            self.put(&format!("[{name}{size}: media lists its address]"));
            self.flush();
            return;
        }
        if is_skipped(name) || self.hidden_subtree(i) {
            return;
        }
        let laid_out = self.has_layout(i);

        // a box with its own scrollbar (terms text, list, grid): give it an id so `scroll id=N` can
        // move it; the page's own scrolling is not named
        if laid_out && self.in_editable == 0 && self.scroll_boxes < 6 && !matches!(name, "html" | "body" | "textarea" | "select" | "input") {
            if let Some((more, shown)) = self.scroll_box(i).filter(|&(_, shown)| shown <= 600.0) {
                let label = self.attr(i, "aria-label").or_else(|| self.attr(i, "title")).map(str::trim).filter(|l| !l.is_empty()).map(|l| format!(" {l:?}")).unwrap_or_default();
                let id = self.add_element(i, "scrollbox", label.trim());
                self.scroll_boxes += 1;
                self.flush();
                self.put(&format!("[{id} scrollbox{label}: scrolls inside, {} px of content in a {} px window; scroll id={id}]", (more + shown).round() as i64, shown.round() as i64));
                self.flush();
            }
        }

        // a dialog or modal: say so, because it sits in front of the page and takes the clicks
        {
            let role = self.attr(i, "role").unwrap_or("");
            let modal = self.attr(i, "aria-modal") == Some("true");
            if laid_out && (name == "dialog" || matches!(role, "dialog" | "alertdialog") || modal) {
                let label = self.attr(i, "aria-label").or_else(|| self.attr(i, "title")).map(str::trim).filter(|l| !l.is_empty()).map(|l| format!(" {l:?}")).unwrap_or_default();
                self.flush();
                self.put(&format!("-- {}{label}: in front of the page, covers what is behind it --", if modal || name == "dialog" { "modal dialog" } else { "dialog" }));
                self.flush();
            }
        }

        // ---- upload areas (a hidden file input dressed up as an area, or a drop target) ----
        if let Some(&input) = self.upload_zone.get(&i) {
            let extras = self.field_extras_flags(input);
            let multi = if self.attr(input, "multiple").is_some() { " multiple" } else { "" };
            let accept = self.attr(input, "accept").filter(|a| !a.is_empty()).map(|a| format!(" accept={a:?}")).unwrap_or_default();
            let files = self.live_value(input).filter(|v| !v.is_empty()).map(|v| format!(" value={v:?}")).unwrap_or_default();
            let id = self.add_element(input, "upload", "");
            self.put(&format!(" [{id} upload{multi}{accept}{extras}{files}] "));
            self.walk_children(i);
            return;
        }
        if self.drop_zone.contains(&i) {
            let id = self.add_element(i, "dropzone", "");
            self.put(&format!(" [{id} dropzone] "));
            self.walk_children(i);
            return;
        }

        // ---- interactive elements (must be rendered; not the content of an editor) ----
        if laid_out && self.in_editable == 0 {
            match name {
                "a" => {
                    if let Some(href) = self.attr(i, "href") {
                        let label = self.label_of(i, MAX_LABEL, false).unwrap_or_default();
                        if !href.starts_with("javascript:") && !label.is_empty()
                        {
                            // citation markers like "[ 12 ]" -> "#cite_note-..": pure noise
                            if label.starts_with('[') && label.ends_with(']') && href.starts_with('#') {
                                return;
                            }
                            let href = match href.strip_prefix(self.origin.as_str()) {
                                Some(rest) if !self.origin.is_empty() => if rest.is_empty() { "/" } else { rest },
                                _ => href,
                            };
                            // identity of the destination = the full target, before any shortening
                            let full_href = href.to_string();
                            // Long targets (tracking params, hashes) cost a lot and the id works for
                            // click anyway: keep the path, drop a long query, mark the cut with "…".
                            let href: String = if href.chars().count() <= MAX_HREF {
                                href.to_string()
                            } else if let Some(q) = href.find('?').filter(|&q| q >= 4) {
                                let mut h: String = href[..q].chars().take(MAX_HREF).collect();
                                h.push_str("?…");
                                h
                            } else {
                                let mut h: String = href.chars().take(MAX_HREF).collect();
                                h.push('…');
                                h
                            };
                            // same destination as a link just emitted (thumbnail + title, icon + text):
                            // keep the words, drop the duplicate id/href
                            if full_href.len() > 1 && !full_href.starts_with('#') && self.recent_hrefs.contains(&full_href) {
                                if !self.cur.trim_end().ends_with(label.as_str()) {
                                    self.put(&format!(" {label} "));
                                }
                                return;
                            }
                            self.recent_hrefs.push(full_href);
                            if self.recent_hrefs.len() > 3 {
                                self.recent_hrefs.remove(0);
                            }
                            let id = self.add_element(i, "link", &label);
                            // the URL helps for a line's leading link (titles, nav rows); later links in
                            // the same line (author lists, inline references) keep only their id
                            if self.plain == 0 && self.els_in_line <= 1 {
                                self.put(&format!(" [{id} {label}]({href}) "));
                            } else {
                                self.put(&format!(" [{id} {label}] "));
                            }
                            return;
                        }
                    }
                }
                "button" => {
                    // a <button role="switch"> (component libraries) is a toggle with an on/off state
                    let brole = self.attr(i, "role").unwrap_or("");
                    if matches!(brole, "switch" | "checkbox" | "radio" | "menuitemcheckbox" | "menuitemradio") {
                        // its own words name it (a segmented control's "£5m"); an empty one falls back to aria-label
                        let own = self.label_of(i, MAX_LABEL, false).unwrap_or_default();
                        self.emit_widget(i, brole, own.trim(), false);
                        return;
                    }
                    let mut label = self.label_of(i, MAX_LABEL, false).unwrap_or_default();
                    // a symbol or a bare number as the visible text ("‹", "×", "12") says little: the
                    // accessible name ("Previous month", "Remove Warehousing", "12 March 2015") does
                    if let Some(a) = self.attr(i, "aria-label").map(str::trim).filter(|a| !a.is_empty()) {
                        let l = label.trim();
                        if !l.is_empty() && l != a && (!l.chars().any(char::is_alphabetic) || l.chars().count() <= 2) {
                            label = a.to_string();
                        }
                    }
                    if is_count(&label) {
                        if let Some(l) = self.number_label(i as i64) {
                            label = format!("{label} {l}");
                        }
                    }
                    let icon = label.trim().is_empty();
                    if icon {
                        label = format!("icon only{}", self.icon_hint(i));
                    }
                    let id = self.add_element(i, "button", &label);
                    if icon && self.vision {
                        self.set_note(id, i);
                    }
                    // what a person sees on it: selected tab, pressed toggle, open menu, current step, disabled
                    let is = |k: &str| self.attr(i, k) == Some("true");
                    let mut state = String::new();
                    if is("aria-selected") { state += " (selected)" }
                    if is("aria-pressed") { state += " (pressed)" }
                    if is("aria-expanded") { state += " (open)" }
                    if matches!(self.attr(i, "aria-current"), Some("true" | "page" | "step" | "location")) { state += " (current)" }
                    let flags = if self.attr(i, "disabled").is_some() || is("aria-disabled") { " disabled" } else { "" };
                    self.put(&format!(" [{id} button{flags}: {label}{state}] "));
                    return;
                }
                "input" => {
                    self.emit_input(i);
                    return;
                }
                "textarea" => {
                    let nm = self.attr(i, "name").unwrap_or("");
                    let ph = self.attr(i, "placeholder").unwrap_or("");
                    let aria = self.attr(i, "aria-label").unwrap_or("");
                    let val = self.live_value(i).unwrap_or_default();
                    let extras = self.field_extras(i);
                    let id = self.add_element(i, "textarea", nm);
                    let mut s = format!(" [{id} textarea");
                    if !nm.is_empty() { s += &format!(" name={nm:?}") }
                    if !aria.is_empty() { s += &format!(" label={aria:?}") }
                    if !ph.is_empty() { s += &format!(" placeholder={ph:?}") }
                    s += &extras;
                    if !val.is_empty() { s += &format!(" value={val:?}") }
                    s += "] ";
                    self.put(&s);
                    return;
                }
                "label" => {
                    // A label is the name of its control, not a control of its own, unless the
                    // control itself is hidden (custom-styled checkboxes): then the label is what
                    // a human clicks, so it becomes the toggle.
                    if let Some(c) = self.label_of_control_rev(i) {
                        let ty = self.attr(c, "type").unwrap_or("").to_ascii_lowercase();
                        if (ty == "checkbox" || ty == "radio") && !self.shown(c) {
                            if let Some(label) = self.label_of(i, MAX_CLICK_LABEL, false).filter(|l| !l.is_empty()) {
                                let checked = self.input_checked(c);
                                let extras = self.field_extras_flags(c);
                                let id = self.add_element(i, "toggle", &label);
                                self.put(&format!(" [{id} toggle {ty}: {label}{}{extras}] ", if checked { " checked" } else { "" }));
                                return;
                            }
                        }
                    }
                    self.walk_children(i);
                    return;
                }
                "select" => {
                    self.emit_select(i);
                    return;
                }
                "img" => {
                    if let Some(alt) = self.attr(i, "alt") {
                        let alt = alt.trim();
                        if !alt.is_empty() {
                            self.put(&format!(" [img: {alt}] "));
                            return;
                        }
                    }
                    // a picture with no description: only looking at it tells what it shows
                    if self.vision && self.hints < HINTS_MAX {
                        if let Some(b) = self.bounds(i).filter(|b| b.len() >= 4 && b[2] >= IMG_HINT_MIN && b[3] >= IMG_HINT_MIN) {
                            self.hints += 1;
                            let what = format!("image {}x{}", b[2] as i64, b[3] as i64);
                            let id = self.add_element(i, "image", &what);
                            self.set_note(id, i);
                            self.put(&format!(" [{id} {what}: no description] "));
                        }
                    }
                    return;
                }
                _ => {}
            }
            // rich-text editor / contenteditable: an element to type into; its content stays text
            if self.is_editable(i) {
                let name_ = self.attr(i, "aria-label").map(str::to_owned).or_else(|| self.field_name(i));
                let extras = self.field_extras_flags(i);
                let id = self.add_element(i, "editable", name_.as_deref().unwrap_or(""));
                let label = name_.map(|n| format!(" label={n:?}")).unwrap_or_default();
                let ph = self.attr(i, "aria-placeholder").or_else(|| self.attr(i, "data-placeholder"));
                let ph = ph.map(|p| format!(" placeholder={p:?}")).unwrap_or_default();
                self.put(&format!(" [{id} editable{label}{ph}{extras}] "));
                self.in_editable += 1;
                self.walk_children(i);
                self.in_editable -= 1;
                return;
            }
            // generic clickable (div/span with handler or ARIA role)
            let role = self.attr(i, "role").unwrap_or("");
            // Preserve the real children when the handler lives on the list.
            if self.choice_list(i, name, role) {
                let saved = self.choice_parent.replace(i);
                self.walk_children(i);
                self.choice_parent = saved;
                return;
            }
            let delegated = self.choice_parent.is_some_and(|p| self.n.parent_index[i] == p as i64);
            let cell = (role == "gridcell" && (self.clickable[i] || self.attr(i, "aria-selected").is_some()
                || self.attr(i, "tabindex").is_some())) || (self.calendar && name == "td");
            if cell && self.emit_cell(i) {
                return;
            }
            // items of a component-library list mark selection without a role
            let role = if role.is_empty() && (delegated || self.attr(i, "aria-selected").is_some() || self.class_part(i, "option")) {
                "option"
            } else {
                role
            };
            let widget = matches!(
                role,
                "checkbox" | "switch" | "radio" | "menuitemcheckbox" | "menuitemradio" | "combobox" | "option"
                    | "slider" | "spinbutton" | "textbox" | "searchbox"
            );
            // screen-reader-only copies of a list (0-size boxes) are not what a human clicks
            if role == "option" && !self.shown(i) {
                return;
            }
            let aria_btn = widget || matches!(role, "button" | "link" | "tab" | "menuitem");
            if widget {
                if let Some(label) = self.label_of(i, MAX_CLICK_LABEL, true) {
                    self.emit_widget(i, role, &label, false);
                } else {
                    // it holds controls of its own (chosen tags with remove buttons): show the
                    // widget, then its content with those controls
                    self.emit_widget(i, role, "", true);
                    self.walk_children(i);
                }
                return;
            }
            if !aria_btn {
                if let Some(word) = self.dismiss_word(i) {
                    let label = match self.attr(i, "aria-label").or_else(|| self.attr(i, "title")).filter(|a| !a.trim().is_empty()) {
                        Some(a) => a.trim().to_string(),
                        None => {
                            // what it removes: the text of the tag it sits in
                            let p = self.n.parent_index[i];
                            let what = if p >= 0 { self.label_of(p as usize, 40, false).unwrap_or_default() } else { String::new() };
                            let what: String = what.chars().filter(|c| !matches!(c, '×' | '✕' | '✖' | '⨯')).collect();
                            let what = what.trim();
                            if word == "remove" && !what.is_empty() { format!("remove {what}") } else { word.to_string() }
                        }
                    };
                    let id = self.add_element(i, "click", &label);
                    self.put(&format!(" [{id} click: {label} ×] "));
                    return;
                }
            }
            if self.clickable[i] && !aria_btn && self.hidden_combobox_inside(i) {
                if self.has_dismiss_inside(i) {
                    // chosen tags with their × inside: the box, then the tags and their buttons
                    self.emit_widget(i, "combobox", "", true);
                    self.walk_children(i);
                } else {
                    let label = self.label_of(i, MAX_CLICK_LABEL, false).unwrap_or_default();
                    let label = label.trim().to_string();
                    self.emit_widget(i, "combobox", &label, false);
                }
                return;
            }
            // a custom-drawn checkbox/radio: the clickable box around a hidden native input
            if self.clickable[i] && !aria_btn && !matches!(name, "body" | "html") {
                if let Some(c) = self.hidden_choice(i) {
                    let label = self.label_of(i, MAX_CLICK_LABEL, false).unwrap_or_default();
                    let label = label.trim().to_string();
                    if !label.is_empty() {
                        let ty = self.attr(c, "type").unwrap_or("").to_ascii_lowercase();
                        let checked = if self.input_checked(c) { " checked" } else { "" };
                        let extras = self.field_extras_flags(c);
                        let id = self.add_element(i, "toggle", &label);
                        self.put(&format!(" [{id} toggle {ty}: {label}{checked}{extras}] "));
                        return;
                    }
                }
            }
            if (self.clickable[i] || aria_btn) && !cell && !matches!(name, "table" | "tbody" | "thead" | "tfoot")
                && !(self.calendar && name == "tr")
            {
                if let Some(label) = self.label_of(i, MAX_CLICK_LABEL, true) {
                    if !label.is_empty() && !matches!(name, "body" | "html") {
                        let label = if !label.chars().any(char::is_alphanumeric) {
                            match self.attr(i, "aria-label").or_else(|| self.attr(i, "title")).filter(|a| !a.trim().is_empty()) {
                                Some(a) => format!("{} {label}", a.trim()),
                                None => label,
                            }
                        } else {
                            label
                        };
                        let label = if role == "tab" && self.attr(i, "aria-selected") == Some("true") {
                            format!("{label} (selected)")
                        } else if self.attr(i, "aria-pressed") == Some("true") {
                            format!("{label} (pressed)")
                        } else {
                            label
                        };
                        let id = self.add_element(i, "click", &label);
                        // a clickable block (card, list row) is still a block: its own line
                        let block = self.in_row == 0 && (is_block(name) || name == "li");
                        if block {
                            self.flush();
                        }
                        self.put(&format!(" [{id} click: {label}] "));
                        if block {
                            self.flush();
                        }
                        return;
                    }
                    // None from label_of means nested controls or long text. Only an empty
                    // label can be an icon. Text mode requires a hint from the markup.
                    if self.hints < HINTS_MAX && !matches!(name, "body" | "html" | "a")
                        && !self.has_text(i) && self.bounds(i).is_some_and(|b| b.len() >= 4
                            && (10.0..=ICON_MAX).contains(&b[2]) && (10.0..=ICON_MAX).contains(&b[3]))
                    {
                        let hint = self.icon_hint(i);
                        if self.vision || !hint.is_empty() {
                            self.hints += 1;
                            let label = format!("icon only{hint}");
                            let id = self.add_element(i, "click", &label);
                            if self.vision { self.set_note(id, i); }
                            self.put(&format!(" [{id} click: {label}] "));
                            return;
                        }
                    }
                }
            }
        }

        // ---- collapsible landmarks ----
        let role = self.attr(i, "role").unwrap_or("");
        if matches!(name, "nav" | "aside" | "footer")
            || matches!(role, "navigation" | "complementary" | "contentinfo")
        {
            self.region(i, name, role);
            return;
        }

        // ---- structure ----
        // Inside a table row, a row is one line: blocks, list items and breaks inside cells only
        // separate words, so a row never explodes into one line per cell.
        if self.in_row > 0 && name != "tr" && name != "table" {
            if matches!(name, "td" | "th") {
                if !self.cur.is_empty() && !self.cur.ends_with("| ") {
                    self.put(" | ");
                }
            } else if name == "br" || is_block(name) || name == "li" {
                self.push_text(" ");
            }
            self.walk_children(i);
            return;
        }
        match name {
            "tr" => {
                self.flush();
                self.in_row += 1;
                self.walk_children(i);
                self.in_row -= 1;
                self.flush();
            }
            "table" => {
                // a nested table resets row mode for its own rows
                let saved = std::mem::replace(&mut self.in_row, 0);
                let outer_calendar = self.calendar;
                self.calendar = self.delegated_calendar(i);
                self.flush();
                let id = self.add_element(i, "table", "");
                self.put(&format!("[{id} table: read its rows and columns with extract]"));
                self.flush();
                self.walk_children(i);
                self.flush();
                self.calendar = outer_calendar;
                self.in_row = saved;
            }
            "br" => self.flush(),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                let lvl = (name.as_bytes()[1] - b'0') as usize;
                self.prefix = format!("{} ", "#".repeat(lvl));
                self.walk_children(i);
                self.flush();
                self.prefix.clear();
            }
            "li" => {
                self.flush();
                self.prefix = "- ".into();
                self.walk_children(i);
                self.flush();
                self.prefix.clear();
            }
            "td" | "th" => {
                if !self.cur.is_empty() && !self.cur.ends_with("| ") {
                    self.cur.push_str(" | ");
                }
                self.walk_children(i);
            }
            _ if is_block(name) => {
                self.flush();
                self.walk_children(i);
                self.flush();
            }
            _ => self.walk_children(i),
        }
    }

    pub(super) fn walk_element_ad(&mut self, i: usize) {
        if self.ad_roots.contains(&i) && !self.hidden_subtree(i) {
            let lines_before = self.lines.len();
            if !self.cur.trim().is_empty() {
                self.flush();
            }
            self.ad_pending = true;
            self.walk_element_inner(i);
            self.ad_pending = false;
            let _ = lines_before;
            return;
        }
        self.walk_element_inner(i);
    }

    /// Walk a landmark; if it is big, replace it with a one-line placeholder and keep the text aside.
    pub(super) fn region(&mut self, i: usize, name: &str, role: &str) {
        self.flush();
        let (start, el_start) = (self.lines.len(), self.elements.len());
        self.walk_children(i);
        self.flush();
        let seg: Vec<Line> = self.lines.drain(start..).collect();
        let chars: usize = seg.iter().map(|l| l.text.len()).sum();
        let (mut links, mut buttons, mut inputs) = (0, 0, 0);
        for e in &self.elements[el_start..] {
            match e.kind {
                "link" => links += 1,
                "button" | "click" => buttons += 1,
                _ => inputs += 1,
            }
        }
        // a dialog is what the user is working in right now: never folded away
        let dialog = name == "dialog" || matches!(role, "dialog" | "alertdialog") || self.attr(i, "aria-modal") == Some("true");
        if dialog || (chars < 300 && links + buttons + inputs < 6) {
            self.lines.extend(seg); // small, or a dialog: keep inline
            return;
        }
        let kind = if role.is_empty() { name } else { role };
        let label = self
            .attr(i, "aria-label")
            .map(|l| l.trim().chars().take(40).collect::<String>())
            .unwrap_or_default();
        let id = self.regions.len() as u32 + 1;
        let mut parts = Vec::new();
        if links > 0 { parts.push(format!("{links} links")) }
        if buttons > 0 { parts.push(format!("{buttons} buttons")) }
        if inputs > 0 { parts.push(format!("{inputs} inputs")) }
        let lab = if label.is_empty() { String::new() } else { format!(" {label:?}") };
        let y = seg.first().map_or(self.last_y, |l| l.y);
        self.lines.push(Line { text: format!("[+ {kind}{lab}: {} - expand region {id}]", parts.join(", ")), y, y2: y, fixed: false, node: i, serial: usize::MAX });
        for l in &seg {
            self.hidden_in.insert(l.serial, id);
        }
        self.regions.push(Region { id, kind: kind.to_string(), label, lines: seg.into_iter().map(|l| l.text).collect() });
    }

    /// iframe / canvas / plugin content is not in this document's text: say it is there instead of
    /// dropping it silently (tiny ones are tracking pixels and are ignored).
    pub(super) fn embedded(&mut self, i: usize, name: &str) {
        if self.hidden_subtree(i) {
            return;
        }
        let Some(b) = self.bounds(i) else { return };
        if b.len() < 4 || b[2] < 50.0 || b[3] < 50.0 {
            return;
        }
        let (w, h) = (b[2] as i64, b[3] as i64);
        let what = match name {
            "iframe" => {
                let title = self.attr(i, "title").map(str::trim).filter(|t| !t.is_empty());
                let host = self.attr(i, "src").and_then(|s| s.split("//").nth(1)).and_then(|s| s.split('/').next()).unwrap_or("");
                match (title, host) {
                    (Some(t), _) => format!("iframe {t:?}"),
                    (None, h) if !h.is_empty() => format!("iframe from {h}"),
                    _ => "iframe".to_string(),
                }
            }
            "canvas" => format!("canvas {w}x{h}"),
            other => format!("{other} {w}x{h}"),
        };
        self.flush();
        if self.vision && self.hints < HINTS_MAX {
            self.hints += 1;
            let kind = match name {
                "canvas" => "canvas",
                "iframe" => "iframe",
                _ => "embed",
            };
            let id = self.add_element(i, kind, &what);
            self.set_note(id, i);
            self.put(&format!("[{id} {what}: not available as text; look at it with screenshot id={id}]"));
        } else {
            self.put(&format!("[{what}: embedded content not included as text]"));
        }
        self.flush();
    }

    /// Nesting depth stated by the page itself: aria-level (1 = top) on non-heading elements, or an
    /// integer indent / depth / level attribute (0 = top). Capped to keep output sane.
    pub(super) fn depth_attr(&self, i: usize) -> Option<usize> {
        let name = self.name(i).to_ascii_lowercase();
        if matches!(name.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
            || self.attr(i, "role").is_some_and(|r| r == "heading" || r == "treeitem" && false)
        {
            return None;
        }
        if self.attr(i, "role") == Some("heading") {
            return None;
        }
        if let Some(v) = self.attr(i, "aria-level").and_then(|v| v.trim().parse::<usize>().ok()) {
            return Some(v.saturating_sub(1).min(8));
        }
        for k in ["indent", "data-indent", "data-depth", "depth", "data-level", "level"] {
            if let Some(v) = self.attr(i, k).and_then(|v| v.trim().parse::<usize>().ok()) {
                return Some(v.min(8));
            }
        }
        None
    }

    /// A container of replies to the item above it (threaded comments): tag, class or id says
    /// "replies" / "sub-reply" / "reply-list" / "children" / "nested", or aria-level > 1 is handled by
    /// the page's own structure. Purely lexical on identifiers; no site knowledge.
    pub(super) fn is_reply_container(&self, i: usize) -> bool {
        let mut words: Vec<String> = tokens(self.name(i));
        for k in ["class", "id"] {
            if let Some(v) = self.attr(i, k) {
                words.extend(tokens(v));
            }
        }
        let has = |w: &str| words.iter().any(|t| t == w);
        has("replies") || has("subreply") || has("subreplies") || has("subcomments") || has("children")
            || has("nested") || (has("sub") && (has("reply") || has("comment") || has("comments")))
            || (has("reply") && (has("list") || has("box") || has("container")))
    }

}
