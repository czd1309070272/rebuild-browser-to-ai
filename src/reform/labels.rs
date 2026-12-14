//! Names for things: text of a control, count labels ('1.2k views'), page language.

use super::*;

/// Common UI words -> label for a bare count next to them.
pub(super) const NUM_WORDS: &[(&str, &str)] = &[
    ("view", "views"), ("views", "views"), ("viewed", "views"), ("play", "views"), ("plays", "views"),
    ("played", "views"), ("playcount", "views"), ("like", "likes"), ("likes", "likes"), ("liked", "likes"),
    ("thumb", "likes"), ("thumbs", "likes"), ("thumbsup", "likes"), ("upvote", "likes"), ("upvotes", "likes"),
    ("vote", "votes"), ("votes", "votes"), ("comment", "comments"), ("comments", "comments"),
    ("reply", "replies"), ("replies", "replies"), ("danmaku", "danmaku"), ("barrage", "danmaku"),
    ("share", "shares"), ("shares", "shares"), ("repost", "shares"), ("reposts", "shares"),
    ("retweet", "shares"), ("retweets", "shares"), ("fav", "favorites"), ("favs", "favorites"),
    ("favorite", "favorites"), ("favorites", "favorites"), ("favourite", "favorites"),
    ("favourites", "favorites"), ("collect", "favorites"), ("bookmark", "favorites"),
    ("bookmarks", "favorites"), ("star", "stars"), ("stars", "stars"), ("stargazers", "stars"),
    ("fork", "forks"), ("forks", "forks"), ("download", "downloads"), ("downloads", "downloads"),
    ("follower", "followers"), ("followers", "followers"), ("fans", "followers"),
];
pub(super) const NUM_WORDS_ZH: &[(&str, &str)] = &[
    ("播放", "views"), ("观看", "views"), ("点赞", "likes"), ("评论", "comments"), ("回复", "replies"),
    ("弹幕", "danmaku"), ("分享", "shares"), ("转发", "shares"), ("收藏", "favorites"), ("粉丝", "followers"),
    ("下载", "downloads"),
];

/// Split identifiers like "video-card__stats--ad", "adBanner", "icon_like" into lowercase words.
pub(super) fn tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
            cur.push(ch.to_ascii_lowercase());
        } else {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// "173.6万", "2.5k", "1,234", "12" - a bare count (not a time, date or version).
pub(super) fn is_count(v: &str) -> bool {
    let t = v.trim().trim_end_matches('+');
    if t.is_empty() || t.chars().count() > 12 || !t.starts_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    let body = t.trim_end_matches(|c: char| matches!(c, '万' | '亿' | 'k' | 'K' | 'm' | 'M' | 'b' | 'B' | 'w' | 'W'));
    body.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') && body.matches('.').count() <= 1
}

/// `ident`: identifier-like value (class, id, href) -> camelCase is split ("viewCount");
/// otherwise human text (title, alt, aria-label) -> only whitespace/punctuation splits, so a name
/// like "WebView Android" does not read as "view".
pub(super) fn word_labels_kind(s: &str, ident: bool, out: &mut Vec<&'static str>) {
    let toks: Vec<String> = if ident {
        tokens(s)
    } else {
        s.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).map(|t| t.to_lowercase()).collect()
    };
    for t in toks {
        if let Some(&(_, l)) = NUM_WORDS.iter().find(|(w, _)| *w == t) {
            out.push(l);
        }
    }
    for &(w, l) in NUM_WORDS_ZH {
        if s.contains(w) {
            out.push(l);
        }
    }
}

pub(super) const SEP: &str = " · ";

/// Separator between block-level parts of a label (never doubled, never leading).
pub(super) fn sep(out: &mut String) {
    let t = out.trim_end();
    if !t.is_empty() && !t.ends_with(SEP.trim()) {
        out.truncate(t.len());
        out.push_str(SEP);
    }
}

impl<'a> Ctx<'a> {
    /// Visible text under `i`. Returns false if it hit `limit` chars or nested interactive.
    pub(super) fn collect(&self, i: usize, out: &mut String, limit: usize, strict: bool) -> bool {
        match self.n.node_type[i] {
            3 => {
                if self.text_visible(i) {
                    let v = self.s(self.n.node_value[i]);
                    let lbl = if is_count(v) { self.number_label(self.n.parent_index[i]) } else { None };
                    let lead = v.starts_with(char::is_whitespace);
                    for (k, w) in v.split_whitespace().chain(lbl).enumerate() {
                        // Chinese/Japanese text has no spaces: a highlighted word in its own tag
                        // (<strong>天气</strong>预报) joins its neighbours
                        let joined = k == 0
                            && !lead
                            && out.chars().last().is_some_and(is_cjk)
                            && w.chars().next().is_some_and(is_cjk);
                        if !out.is_empty() && !out.ends_with(' ') && !joined {
                            out.push(' ');
                        }
                        out.push_str(w);
                    }
                    if out.chars().count() > limit {
                        return false;
                    }
                }
                true
            }
            1 => {
                let name = self.name(i);
                if is_skipped(name) || self.hidden_subtree(i) {
                    return true;
                }
                if strict && (self.clickable[i] || is_interactive_tag(name) || self.is_item(i) || self.has_control_role(i) || self.is_editable(i)) {
                    return false;
                }
                if name.eq_ignore_ascii_case("img") {
                    if let Some(alt) = self.attr(i, "alt") {
                        if !alt.trim().is_empty() && self.has_layout(i) {
                            sep(out);
                            out.push_str(alt.trim());
                            sep(out);
                        }
                    }
                    return true;
                }
                // block-level parts of a label (cover / title / stats) are separate facts
                let lname = name.to_ascii_lowercase();
                let block = is_block(&lname) || matches!(lname.as_str(), "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
                if block {
                    sep(out);
                }
                let mut c = self.first_child[i];
                while c >= 0 {
                    if !self.collect(c as usize, out, limit, strict) {
                        return false;
                    }
                    c = self.next_sib[c as usize];
                }
                if block {
                    sep(out);
                }
                true
            }
            _ => true,
        }
    }

    pub(super) fn label_of(&self, i: usize, limit: usize, strict: bool) -> Option<String> {
        let mut out = String::new();
        // strict: the element itself may be a widget (an option); only what is inside it counts
        let complete = if strict {
            let mut c = self.first_child[i];
            let mut ok = true;
            while c >= 0 && ok {
                ok = self.collect(c as usize, &mut out, limit, true);
                c = self.next_sib[c as usize];
            }
            ok
        } else {
            self.collect(i, &mut out, limit, false)
        };
        if !complete {
            if strict { return None }
            out = out.chars().take(limit).collect();
            out.push('…');
        }
        let out = out.trim().trim_start_matches(SEP.trim()).trim_end_matches(SEP.trim()).trim().to_string();
        if out.is_empty() {
            for k in ["aria-label", "title", "alt", "placeholder", "value", "name"] {
                if let Some(v) = self.attr(i, k) {
                    if !v.trim().is_empty() {
                        return Some(v.trim().chars().take(limit).collect());
                    }
                }
            }
        }
        Some(out)
    }

    /// Hint words from an element's own naming attributes.
    pub(super) fn own_hints(&self, i: usize, out: &mut Vec<&'static str>) {
        let Some(a) = self.n.attributes.get(i) else { return };
        for p in a.chunks_exact(2) {
            let k = self.s(p[0]).to_ascii_lowercase();
            match k.as_str() {
                "class" | "id" | "href" | "xlink:href" | "data-icon" | "icon" | "name" => word_labels_kind(self.s(p[1]), true, out),
                "aria-label" | "title" | "alt" => word_labels_kind(self.s(p[1]), false, out),
                _ => {}
            }
        }
    }

    /// Hints from an icon-like element (svg, i, img, ...), including <use href="#icon-x"> and <title>.
    pub(super) fn icon_hints(&self, i: usize, depth: usize, out: &mut Vec<&'static str>) {
        if depth > 3 {
            return;
        }
        match self.n.node_type[i] {
            1 => {
                self.own_hints(i, out);
                let mut c = self.first_child[i];
                while c >= 0 {
                    self.icon_hints(c as usize, depth + 1, out);
                    c = self.next_sib[c as usize];
                }
            }
            3 => {
                // <title> text inside an svg
                let p = self.n.parent_index[i];
                if p >= 0 && self.name(p as usize).eq_ignore_ascii_case("title") {
                    word_labels_kind(self.s(self.n.node_value[i]), false, out);
                }
            }
            _ => {}
        }
    }

    pub(super) fn count_numbers(&self, i: usize, cap: usize, n: &mut usize) {
        if *n >= cap {
            return;
        }
        match self.n.node_type[i] {
            3 => {
                if is_count(self.s(self.n.node_value[i])) {
                    *n += 1;
                }
            }
            1 => {
                let mut c = self.first_child[i];
                while c >= 0 && *n < cap {
                    self.count_numbers(c as usize, cap, n);
                    c = self.next_sib[c as usize];
                }
            }
            _ => {}
        }
    }

    /// Label for a bare count, from the nearest container (up to 2 levels) that holds only this
    /// number: its own naming attributes and its icon-like children. Ambiguous -> no label.
    pub(super) fn number_label(&self, start: i64) -> Option<&'static str> {
        let en = self.number_label_en(start)?;
        if !self.zh {
            return Some(en);
        }
        Some(match en {
            "views" => "播放", "likes" => "点赞", "votes" => "投票", "comments" => "评论",
            "replies" => "回复", "danmaku" => "弹幕", "shares" => "分享", "favorites" => "收藏",
            "stars" => "星标", "forks" => "复刻", "downloads" => "下载", "followers" => "粉丝",
            other => other,
        })
    }

    pub(super) fn number_label_en(&self, start: i64) -> Option<&'static str> {
        let mut c = start;
        for _ in 0..2 {
            if c < 0 {
                return None;
            }
            let cu = c as usize;
            let mut n = 0;
            self.count_numbers(cu, 2, &mut n);
            if n > 1 {
                return None;
            }
            let mut cats: Vec<&'static str> = Vec::new();
            self.own_hints(cu, &mut cats);
            let mut ch = self.first_child[cu];
            while ch >= 0 {
                let chu = ch as usize;
                if self.n.node_type[chu] == 1 {
                    let nm = self.name(chu).to_ascii_lowercase();
                    if matches!(nm.as_str(), "svg" | "img" | "use") || !self.has_text(chu) {
                        self.icon_hints(chu, 0, &mut cats);
                    }
                }
                ch = self.next_sib[chu];
            }
            cats.sort_unstable();
            cats.dedup();
            match cats.len() {
                1 => return Some(cats[0]),
                0 => {}
                _ => return None,
            }
            c = self.n.parent_index[cu];
        }
        None
    }

    pub(super) fn page_is_zh(&self) -> bool {
        (0..self.n.node_type.len())
            .find(|&i| self.n.node_type[i] == 1 && self.name(i).eq_ignore_ascii_case("html"))
            .and_then(|i| self.attr(i, "lang"))
            .is_some_and(|l| l.trim().to_ascii_lowercase().starts_with("zh"))
    }

}
