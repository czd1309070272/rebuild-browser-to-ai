//! Advertisement marking from structural signals only.

use super::*;

// ---------- generic semantics: ad marking and number labels ----------
// Only structural signals and common UI words; nothing is keyed to a particular site.

pub(super) const AD_TOKENS: &[&str] = &["ad", "ads", "advert", "adverts", "advertisement", "advertising", "sponsored", "promoted"]; // not "sponsor": "Sponsor this project" buttons are not ads
pub(super) const AD_TEXTS: &[&str] = &["广告", "推广", "赞助", "ad", "ads", "sponsored", "promoted", "advertisement"];

impl<'a> Ctx<'a> {
    pub(super) fn ad_marked(&self, i: usize) -> bool {
        let Some(a) = self.n.attributes.get(i) else { return false };
        for p in a.chunks_exact(2) {
            let (k, v) = (self.s(p[0]).to_ascii_lowercase(), self.s(p[1]));
            match k.as_str() {
                "class" | "id" => {
                    if tokens(v).iter().any(|t| AD_TOKENS.contains(&t.as_str())) {
                        return true;
                    }
                }
                "aria-label" | "title" => {
                    if AD_TEXTS.contains(&v.trim().to_lowercase().as_str()) {
                        return true;
                    }
                }
                _ if k == "data-ad" || k.starts_with("data-ad-") || k == "data-adid" => return true,
                _ => {}
            }
        }
        false
    }

    /// Items to mark as ads: for every ad signal, the repeated item (card) that contains it, so the
    /// whole card is flagged rather than a tiny label inside it.
    pub(super) fn find_ad_roots(&self) -> std::collections::HashSet<usize> {
        let len = self.n.node_type.len();
        let mut marked: Vec<usize> = Vec::new();
        for i in 0..len {
            match self.n.node_type[i] {
                1 if self.ad_marked(i) => marked.push(i),
                3 => {
                    let v = self.s(self.n.node_value[i]).trim().to_lowercase();
                    if !v.is_empty() && AD_TEXTS.contains(&v.as_str()) && self.n.parent_index[i] >= 0 {
                        marked.push(self.n.parent_index[i] as usize);
                    }
                }
                _ => {}
            }
        }
        let mut roots = std::collections::HashSet::new();
        if marked.is_empty() {
            return roots;
        }
        let (sigs, count) = self.sig_counts();
        for m in marked {
            let mut a = m as i64;
            let mut root = m;
            for _ in 0..8 {
                if a < 0 {
                    break;
                }
                let au = a as usize;
                let nm = self.name(au);
                if nm.eq_ignore_ascii_case("body") || nm.eq_ignore_ascii_case("html") {
                    break;
                }
                if count.get(&(self.n.parent_index[au], sigs[au])).copied().unwrap_or(0) >= 3 {
                    root = au;
                    break;
                }
                a = self.n.parent_index[au];
            }
            roots.insert(root);
        }
        roots
    }

}
