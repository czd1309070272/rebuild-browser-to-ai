//! Form controls and custom widgets: inputs, selects, hidden checkboxes/comboboxes, upload zones.

use super::*;

impl<'a> Ctx<'a> {
    /// id attributes and <label> -> control links (by `for`, or the first control inside).
    pub(super) fn index_labels(&mut self) {
        let len = self.n.node_type.len();
        let mut labels = Vec::new();
        for i in 0..len {
            if self.n.node_type[i] != 1 {
                continue;
            }
            if let Some(id) = self.attr(i, "id") {
                self.ids.entry(id).or_insert(i);
            }
            if self.name(i).eq_ignore_ascii_case("label") {
                labels.push(i);
            }
        }
        for l in labels {
            let target = match self.attr(l, "for") {
                Some(f) => self.ids.get(f).copied(),
                None => self.find_control(l),
            };
            if let Some(t) = target {
                self.label_of_control.entry(t).or_insert(l);
            }
        }
        self.index_upload_zones();
    }

    /// Upload areas. A file input is usually hidden and dressed up as an area ("click or drag a
    /// file here"): that area (its label, or the nearest visible ancestor) becomes the upload
    /// control. An area whose text invites dropping files but holds no file input is a drop zone.
    pub(super) fn index_upload_zones(&mut self) {
        let len = self.n.node_type.len();
        for i in 0..len {
            if self.n.node_type[i] != 1 || !self.name(i).eq_ignore_ascii_case("input") {
                continue;
            }
            if !self.attr(i, "type").is_some_and(|t| t.eq_ignore_ascii_case("file")) || self.shown(i) {
                continue;
            }
            let zone = match self.label_of_control.get(&i) {
                Some(&l) if self.shown(l) => Some(l),
                _ => {
                    let mut p = self.n.parent_index[i];
                    let mut found = None;
                    for _ in 0..5 {
                        if p < 0 {
                            break;
                        }
                        let pu = p as usize;
                        if self.shown(pu) && !matches!(self.name(pu).to_ascii_lowercase().as_str(), "body" | "html" | "form") {
                            found = Some(pu);
                            break;
                        }
                        p = self.n.parent_index[pu];
                    }
                    found
                }
            };
            if let Some(z) = zone {
                self.upload_zone.entry(z).or_insert(i);
            }
        }
        // an invitation to drop files: "drop files here", "drag ... here", "拖到此处", "拖拽上传"
        const DRAG: &[&str] = &["drop", "drag", "拖到", "拖拽", "拖入", "拖放"];
        const FILE: &[&str] = &["file", "upload", "上传", "文件", "图片", "photo", "image"];
        for i in 0..len {
            if self.n.node_type[i] != 3 {
                continue;
            }
            let t = self.s(self.n.node_value[i]).to_lowercase();
            if t.len() > 300 || !DRAG.iter().any(|k| t.contains(k)) {
                continue;
            }
            let Some(&par) = self.n.parent_index.get(i) else { continue };
            if par < 0 {
                continue;
            }
            // the area: the nearest block ancestor of the sentence
            let mut z = par as usize;
            for _ in 0..3 {
                if is_block(&self.name(z).to_ascii_lowercase()) {
                    break;
                }
                match self.n.parent_index.get(z) {
                    Some(&p) if p >= 0 => z = p as usize,
                    _ => break,
                }
            }
            let mut text = String::new();
            self.collect_raw(z, &mut text);
            let text = text.to_lowercase();
            if !FILE.iter().any(|k| text.contains(k)) || text.chars().count() > 120 || !self.shown(z) {
                continue;
            }
            // an invitation, not prose: it says where ("here", "this area", "此处") and is not a
            // link, list item, heading or menu entry *about* dragging
            const WHERE: &[&str] = &["here", "this area", "to this", "into this", "此处", "这里", "此区域", "区域"];
            if !WHERE.iter().any(|k| text.contains(k)) {
                continue;
            }
            let mut a = z as i64;
            let mut prose = false;
            for _ in 0..4 {
                if a < 0 {
                    break;
                }
                let nm = self.name(a as usize).to_ascii_lowercase();
                if matches!(nm.as_str(), "a" | "li" | "nav" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "button") {
                    prose = true;
                    break;
                }
                a = self.n.parent_index[a as usize];
            }
            if prose {
                continue;
            }
            // inside (or around) an upload area with a file input: that one handles it
            if self.upload_zone.keys().any(|&u| u == z || self.is_ancestor(u, z) || self.is_ancestor(z, u)) {
                continue;
            }
            self.drop_zone.insert(z);
        }
    }

    pub(super) fn find_control(&self, i: usize) -> Option<usize> {
        let mut c = self.first_child[i];
        while c >= 0 {
            let cu = c as usize;
            if self.n.node_type[cu] == 1 {
                let nm = self.name(cu);
                if ["input", "select", "textarea"].iter().any(|t| nm.eq_ignore_ascii_case(t)) {
                    return Some(cu);
                }
                if let Some(f) = self.find_control(cu) {
                    return Some(f);
                }
            }
            c = self.next_sib[cu];
        }
        None
    }

    /// The visible name of a form control from the page (aria-labelledby, then <label>).
    pub(super) fn field_name(&self, i: usize) -> Option<String> {
        if let Some(ids) = self.attr(i, "aria-labelledby") {
            let t: Vec<String> = ids
                .split_whitespace()
                .filter_map(|id| self.ids.get(id))
                .filter_map(|&n| self.label_of(n, MAX_LABEL, false))
                .filter(|s| !s.is_empty())
                .collect();
            if !t.is_empty() {
                return Some(t.join(" "));
            }
        }
        let l = *self.label_of_control.get(&i)?;
        self.label_of(l, MAX_LABEL, false).filter(|s| !s.is_empty())
    }

    /// ` label="…"` (when the name is not already right there in the line) plus state flags.
    pub(super) fn field_extras(&self, i: usize) -> String {
        let mut s = String::new();
        if let Some(name) = self.field_name(i) {
            let wraps = self.label_of_control.get(&i).is_some_and(|&l| self.is_ancestor(l, i));
            if !wraps && !self.cur.contains(name.as_str()) && self.attr(i, "aria-label") != Some(name.as_str()) {
                s += &format!(" label={name:?}");
            }
        }
        s += &self.field_extras_flags(i);
        s
    }

    pub(super) fn has_control_role(&self, i: usize) -> bool {
        matches!(
            self.attr(i, "role").unwrap_or(""),
            "button" | "link" | "checkbox" | "switch" | "radio" | "combobox" | "slider" | "textbox" | "searchbox" | "spinbutton"
        )
    }

    /// A selectable item of a list widget: a container holding these is a list, not one button.
    pub(super) fn is_item(&self, i: usize) -> bool {
        let role = self.attr(i, "role").unwrap_or("");
        matches!(role, "option" | "menuitem" | "menuitemcheckbox" | "menuitemradio" | "treeitem" | "tab")
            || (role.is_empty() && (self.attr(i, "aria-selected").is_some() || self.class_part(i, "option")))
    }

    /// A transparent/hidden `role=combobox` inside a clickable box: the box is the select a
    /// human sees and clicks (the input only carries the ARIA).
    pub(super) fn hidden_combobox_inside(&self, i: usize) -> bool {
        self.hidden_combobox(i).is_some()
    }

    pub(super) fn hidden_combobox(&self, i: usize) -> Option<usize> {
        // (node, inside a transparent/hidden box)
        let mut stack = vec![(self.first_child[i], false)];
        let mut seen = 0;
        while let Some((c, hid)) = stack.pop() {
            if c < 0 || seen > 80 {
                continue;
            }
            seen += 1;
            let c = c as usize;
            let here = hid || self.hidden_subtree(c);
            if self.attr(c, "role") == Some("combobox") {
                return (here || !self.shown(c)).then_some(c);
            }
            stack.push((self.next_sib[c], hid));
            stack.push((self.first_child[c], here));
        }
        None
    }

    /// A small icon that removes/closes/clears what it sits in (a chosen tag's ×, a clear
    /// button), drawn without a button role: the word it stands for.
    pub(super) fn dismiss_word(&self, i: usize) -> Option<&'static str> {
        let c = self.attr(i, "class")?;
        let word = c.split_ascii_whitespace().find_map(|t| {
            let parts: Vec<String> = t.split(['-', '_']).map(|x| x.to_ascii_lowercase()).collect();
            let last = parts.last()?.as_str();
            let w = parts.iter().rev().find_map(|x| match x.as_str() {
                "remove" | "delete" | "close" => Some("remove"),
                "clear" => Some("clear"),
                _ => None,
            })?;
            // the word itself, or "<word>-icon/-btn"; not states like "is-closed", "closable"
            let at_end = matches!(last, "remove" | "delete" | "close" | "clear" | "icon" | "btn" | "button");
            at_end.then_some(w)
        })?;
        let b = self.bounds(i)?;
        if b.len() < 4 || b[2] > 48.0 || b[3] > 48.0 || !self.shown(i) {
            return None;
        }
        Some(word)
    }

    pub(super) fn has_dismiss_inside(&self, i: usize) -> bool {
        let mut stack = vec![self.first_child[i]];
        let mut seen = 0;
        while let Some(c) = stack.pop() {
            if c < 0 || seen > 200 {
                continue;
            }
            seen += 1;
            let c = c as usize;
            if self.dismiss_word(c).is_some() {
                return true;
            }
            stack.push(self.next_sib[c]);
            stack.push(self.first_child[c]);
        }
        false
    }

    /// The one hidden checkbox/radio inside a clickable box that has no other visible control:
    /// the site draws its own check mark, and the box is what a human clicks to choose it.
    pub(super) fn hidden_choice(&self, i: usize) -> Option<usize> {
        let mut stack = vec![self.first_child[i]];
        let (mut seen, mut found) = (0, None);
        while let Some(c) = stack.pop() {
            if c < 0 {
                continue;
            }
            if seen > 80 {
                // too big to be a checkbox's own box: a page-sized container is not one choice
                return None;
            }
            seen += 1;
            let c = c as usize;
            stack.push(self.next_sib[c]);
            if self.n.node_type[c] != 1 {
                continue;
            }
            let name = self.name(c);
            let ty = self.attr(c, "type").unwrap_or("").to_ascii_lowercase();
            if name.eq_ignore_ascii_case("input") && (ty == "checkbox" || ty == "radio") && !self.shown(c) {
                if found.is_some() {
                    return None; // a group of choices, not one
                }
                found = Some(c);
                continue;
            }
            if (is_interactive_tag(name) || self.has_control_role(c) || self.is_editable(c)) && self.shown(c) {
                return None;
            }
            stack.push(self.first_child[c]);
        }
        found
    }

    pub(super) fn is_editable(&self, i: usize) -> bool {
        let own = matches!(self.attr(i, "contenteditable").map(|v| v.to_ascii_lowercase()).as_deref(), Some("" | "true" | "plaintext-only"));
        if !own {
            return false;
        }
        // only the outermost editable root is an element; its contents are ordinary text
        let mut p = self.n.parent_index.get(i).copied().unwrap_or(-1);
        while p >= 0 {
            if matches!(self.attr(p as usize, "contenteditable").map(|v| v.to_ascii_lowercase()).as_deref(), Some("" | "true" | "plaintext-only")) {
                return false;
            }
            p = self.n.parent_index.get(p as usize).copied().unwrap_or(-1);
        }
        true
    }

    pub(super) fn label_of_control_rev(&self, label: usize) -> Option<usize> {
        match self.attr(label, "for") {
            Some(f) => self.ids.get(f).copied(),
            None => self.find_control(label),
        }
    }

    pub(super) fn input_checked(&self, i: usize) -> bool {
        self.n.input_checked.as_ref().is_some_and(|c| c.index.contains(&(i as i64)))
    }

    /// Current value of an input / textarea (what the user or the AI typed, not the default).
    pub(super) fn live_value(&self, i: usize) -> Option<String> {
        for iv in [&self.n.input_value, &self.n.text_value].into_iter().flatten() {
            if let Some(p) = iv.index.iter().position(|&x| x == i as i64) {
                return Some(self.s(iv.value[p]).to_string());
            }
        }
        None
    }

    /// State flags only (required / disabled / readonly / invalid).
    pub(super) fn field_extras_flags(&self, i: usize) -> String {
        let on = |k: &str| self.attr(i, k).is_some();
        let aria = |k: &str| self.attr(i, k) == Some("true");
        let mut s = String::new();
        if on("required") || aria("aria-required") { s += " required" }
        if on("disabled") || aria("aria-disabled") { s += " disabled" }
        if on("readonly") || aria("aria-readonly") { s += " readonly" }
        if aria("aria-invalid") { s += " invalid" }
        s
    }

    /// ARIA widgets built from divs/spans: show what they are and their state.
    /// `marker`: the widget's content follows as its own text (so no name stands in for it).
    pub(super) fn emit_widget(&mut self, i: usize, role: &str, label: &str, marker: bool) {
        let label = if label.is_empty() && !marker {
            self.attr(i, "aria-label").map(str::to_owned).or_else(|| self.field_name(i)).unwrap_or_default()
        } else {
            label.to_string()
        };
        let mut st = String::new();
        let a = |k: &str| self.attr(i, k).unwrap_or("");
        let (kind, shown): (&'static str, &str) = match role {
            "checkbox" | "switch" | "radio" | "menuitemcheckbox" | "menuitemradio" => {
                match self.choice_state(i, "aria-checked") {
                    "true" => st += " checked",
                    "mixed" => st += " mixed",
                    _ => {}
                }
                ("toggle", role)
            }
            "combobox" => {
                if a("aria-expanded") == "true" { st += " (open)" }
                ("combobox", "combobox")
            }
            "option" => {
                if self.choice_state(i, "aria-selected") == "true" {
                    st += " (selected)"
                }
                ("option", "option")
            }
            "slider" | "spinbutton" => {
                let v = if a("aria-valuetext").is_empty() { a("aria-valuenow") } else { a("aria-valuetext") };
                if !v.is_empty() { st += &format!(" value={v:?}") }
                let (lo, hi) = (a("aria-valuemin"), a("aria-valuemax"));
                if !lo.is_empty() && !hi.is_empty() { st += &format!(" range={lo}..{hi}") }
                ("slider", role)
            }
            _ => ("editable", "textbox"),
        };
        // the visible name if it is not the widget's own text and not already in the line
        let mut extras = String::new();
        if let Some(n) = self.field_name(i).or_else(|| self.attr(i, "aria-label").map(str::to_owned)) {
            if n != label && !self.cur.contains(n.as_str()) {
                extras += &format!(" label={n:?}");
            }
        }
        extras += &self.field_extras_flags(i);
        if self.attr(i, "aria-disabled").is_none() && self.attr(i, "disabled").is_none() && self.state_class(i, "disabled") {
            extras += " disabled";
        }
        if role == "combobox" {
            if let Some(c) = self.hidden_combobox(i) {
                for f in self.field_extras_flags(c).split_whitespace() {
                    if f != "readonly" && !extras.split_whitespace().any(|e| e == f) {
                        extras += &format!(" {f}");
                    }
                }
            }
        }
        let id = self.add_element(i, kind, &label);
        let body = if label.is_empty() { String::new() } else { format!(": {label}") };
        self.put(&format!(" [{id} {shown}{extras}{body}{st}] "));
    }

    pub(super) fn emit_input(&mut self, i: usize) {
        let ty = self.attr(i, "type").unwrap_or("text").to_ascii_lowercase();
        if ty == "hidden" {
            return;
        }
        if ty == "password" {
            self.has_password = true;
        }
        let nm = self.attr(i, "name").unwrap_or("");
        let ph = self.attr(i, "placeholder").unwrap_or("");
        let aria = self.attr(i, "aria-label").unwrap_or("");
        let val = self.live_value(i).unwrap_or_else(|| self.attr(i, "value").unwrap_or("").to_string());
        let checked = self.input_checked(i);
        let extras = self.field_extras(i);
        // an input that is really a dropdown (component-library selects, autocompletes)
        let combo = self.attr(i, "role") == Some("combobox");
        let kind = match ty.as_str() {
            "submit" | "button" | "reset" | "image" => "button",
            "checkbox" | "radio" => "toggle",
            _ if combo => "combobox",
            _ => "input",
        };
        let id = self.add_element(i, kind, if !nm.is_empty() { nm } else { ph });
        let mut s = if combo { format!(" [{id} combobox") } else { format!(" [{id} {kind} {ty}") };
        if !nm.is_empty() { s += &format!(" name={nm:?}") }
        if !aria.is_empty() { s += &format!(" label={aria:?}") }
        if !ph.is_empty() { s += &format!(" placeholder={ph:?}") }
        if ty == "range" {
            let (lo, hi) = (self.attr(i, "min").unwrap_or("0"), self.attr(i, "max").unwrap_or("100"));
            s += &format!(" range={lo}..{hi}");
        }
        // a pick-only dropdown is "readonly" for typing, not for choosing: the flag would mislead
        s += &if combo { extras.replace(" readonly", "") } else { extras };
        if combo && self.attr(i, "aria-expanded") == Some("true") {
            s += " (open)";
        }
        if kind == "toggle" {
            if checked { s += " checked" }
        } else if !val.is_empty() {
            s += &format!(" value={val:?}");
        }
        s += "] ";
        self.put(&s);
    }

    pub(super) fn emit_select(&mut self, i: usize) {
        let nm = self.attr(i, "name").unwrap_or("");
        let mut opts = Vec::new();
        let mut stack = vec![self.first_child[i]];
        while let Some(mut c) = stack.pop() {
            while c >= 0 {
                let cu = c as usize;
                if self.n.node_type[cu] == 1 {
                    let nn = self.name(cu);
                    if nn.eq_ignore_ascii_case("option") {
                        let mut t = String::new();
                        self.collect_raw(cu, &mut t);
                        let sel = match &self.n.option_selected {
                            Some(os) => os.index.contains(&(cu as i64)),
                            None => self.attr(cu, "selected").is_some(),
                        };
                        opts.push(format!("{}{}", if sel { "*" } else { "" }, t.trim()));
                    } else if nn.eq_ignore_ascii_case("optgroup") {
                        stack.push(self.first_child[cu]);
                    }
                }
                c = self.next_sib[cu];
            }
        }
        let extras = self.field_extras(i);
        let multi = if self.attr(i, "multiple").is_some() { " multiple" } else { "" };
        let id = self.add_element(i, "select", nm);
        self.put(&format!(" [{id} select name={nm:?}{multi}{extras}: {}] ", opts.join(" | ")));
    }

}
