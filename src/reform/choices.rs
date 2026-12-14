//! Recognize delegated selection without turning ordinary cards and data tables into controls.
use super::*;

impl Ctx<'_> {
    // Exact state tokens only: "not-selected" and "unchecked" must not match.
    pub(super) fn state_class(&self, i: usize, state: &str) -> bool {
        self.attr(i, "class").is_some_and(|s| {
            s.split_ascii_whitespace().any(|c| {
                c == state
                    || c.strip_prefix("is-") == Some(state)
                    || c.rsplit_once("--")
                        .is_some_and(|(_, suffix)| suffix == state)
            })
        })
    }

    pub(super) fn choice_state(&self, i: usize, key: &str) -> &'static str {
        let option = key == "aria-selected";
        for attr in [
            key,
            if option {
                "aria-checked"
            } else {
                "data-checked"
            },
        ] {
            match self.attr(i, attr) {
                Some("true") => return "true",
                Some("false") => return "false",
                Some("mixed") => return "mixed",
                _ => {}
            }
        }
        if !option {
            if let Some(c) = self.hidden_choice(i) {
                return if self.input_checked(c) {
                    "true"
                } else {
                    "false"
                };
            }
        }
        match self.attr(i, "data-state") {
            Some("checked" | "on") => "true",
            Some("unchecked" | "off") => "false",
            Some("indeterminate") => "mixed",
            Some("selected") if option => "true",
            _ if option
                && (self.attr(i, "aria-current") == Some("page")
                    || (self
                        .choice_parent
                        .is_some_and(|p| self.n.parent_index[i] == p as i64)
                        && self.state_class(i, "active"))) =>
            {
                "true"
            }
            _ if !option && self.state_class(i, "indeterminate") => "mixed",
            _ if self.state_class(i, if option { "selected" } else { "checked" }) => "true",
            _ => "false",
        }
    }

    // Inspect direct siblings only. Repetition alone is insufficient evidence for a list.
    pub(super) fn choice_list(&self, i: usize, name: &str, role: &str) -> bool {
        let explicit = matches!(role, "listbox" | "menu" | "tablist");
        if !explicit
            && !(self.clickable[i]
                && matches!(name, "ul" | "ol" | "div" | "nav")
                && role.is_empty())
        {
            return false;
        }
        let mut child = self.first_child[i];
        let mut tag = None;
        let mut count = 0;
        let mut marked = explicit;
        for _ in 0..64 {
            if child < 0 {
                break;
            }
            let c = child as usize;
            child = self.next_sib[c];
            if self.n.node_type[c] != 1 || !self.shown(c) {
                continue;
            }
            let t = self.name(c);
            if !(t.eq_ignore_ascii_case("li")
                || (explicit && (t.eq_ignore_ascii_case("div") || t.eq_ignore_ascii_case("span"))))
            {
                return false;
            }
            if tag.replace(t).is_some_and(|prev: &str| prev != t) {
                return false;
            }
            count += 1;
            marked |= self.state_class(c, "selected")
                || self.state_class(c, "active")
                || self.attr(c, "aria-current").is_some();
        }
        count >= 2 && marked && child < 0
    }

    pub(super) fn delegated_calendar(&self, i: usize) -> bool {
        if !self.clickable[i] {
            return false;
        }
        let class = self.attr(i, "class").unwrap_or("");
        let words = tokens(class);
        let named = words
            .iter()
            .any(|s| matches!(s.as_str(), "calendar" | "datepicker"))
            || (words
                .iter()
                .any(|s| matches!(s.as_str(), "date" | "month" | "year"))
                && words
                    .iter()
                    .any(|s| matches!(s.as_str(), "table" | "picker" | "grid")));
        if !named {
            return false;
        }

        // Reject large reporting tables even when their names happen to mention dates.
        let mut section = self.first_child[i];
        let mut budget = 64;
        while section >= 0 {
            if budget == 0 {
                return false;
            }
            budget -= 1;
            let s = section as usize;
            if self.name(s).eq_ignore_ascii_case("tbody") {
                let mut row = self.first_child[s];
                while row >= 0 {
                    if budget == 0 {
                        return false;
                    }
                    budget -= 1;
                    row = self.next_sib[row as usize];
                }
            }
            section = self.next_sib[s];
        }
        true
    }

    pub(super) fn emit_cell(&mut self, i: usize) -> bool {
        if !self.shown(i)
            || self.attr(i, "disabled").is_some()
            || self.attr(i, "aria-disabled") == Some("true")
            || (self.attr(i, "aria-disabled").is_none() && self.state_class(i, "disabled"))
        {
            return false;
        }
        let Some(label) = self.label_of(i, 48, true).filter(|s| !s.is_empty()) else {
            return false;
        };
        if self.in_row > 0 && !self.cur.is_empty() && !self.cur.ends_with("| ") {
            self.put(" | ");
        }
        let id = self.add_element(i, "click", &label);
        let selected = if self.choice_state(i, "aria-selected") == "true" {
            " (selected)"
        } else {
            ""
        };
        self.put(&format!(" [{id} click: {label}{selected}] "));
        true
    }
}
