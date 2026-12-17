//! Tab bookkeeping: which pages exist, switching and closing, following a link that opens a tab.

use super::*;

impl Session {
    pub(super) async fn target_infos(&self) -> Vec<Value> {
        let Ok(r) = self.cdp().send("Target.getTargets", json!({}), None).await else {
            return Vec::new();
        };
        let v: Value = serde_json::from_str(r.get()).unwrap_or_default();
        v["targetInfos"].as_array().cloned().unwrap_or_default()
    }

    /// Follow what a human would see: drop tabs that closed, adopt tabs that opened
    /// (target=_blank, window.open, popups). Returns true if the active tab changed.
    pub(super) async fn sync_tabs(&mut self) -> bool {
        let infos = self.target_infos().await;
        if infos.is_empty() {
            return false;
        }
        let live: HashSet<String> = infos
            .iter()
            .filter(|t| t["type"] == "page")
            .filter_map(|t| t["targetId"].as_str().map(str::to_owned))
            .collect();
        let cur_id = self.tabs.get(self.cur).map(|t| t.target_id.clone());
        self.tabs.retain(|t| live.contains(&t.target_id));
        let mut changed = match &cur_id {
            Some(id) => match self.tabs.iter().position(|t| &t.target_id == id) {
                Some(p) => {
                    self.cur = p;
                    false
                }
                None => {
                    self.cur = self.tabs.len().saturating_sub(1);
                    self.tab_note = Some("the previous tab closed; now on the last open tab".into());
                    true
                }
            },
            None => true,
        };
        for id in infos
            .iter()
            .filter(|t| t["type"] == "page")
            .filter_map(|t| t["targetId"].as_str())
        {
            if self.known.insert(id.to_string()) {
                if let Ok(sid) = attach(self.cdp(), id).await {
                    if init_tab(self.cdp(), &sid, self.mode).await.is_ok() {
                        self.emu_for_new_tab(&sid).await;
                        self.tabs.push(Tab { target_id: id.to_string(), sid });
                        self.cur = self.tabs.len() - 1;
                        self.tab_note = Some(format!(
                            "opened in a new tab: now on tab {} of {}; the previous tab is still open (tab action=switch to go back)",
                            self.cur + 1,
                            self.tabs.len()
                        ));
                        changed = true;
                    }
                }
            }
        }
        if self.tabs.is_empty() {
            // everything closed: keep the session usable
            if let Ok(t) = self.cdp().send("Target.createTarget", json!({"url": "about:blank"}), None).await {
                if let Ok(id) = field(t.get(), "targetId") {
                    self.known.insert(id.clone());
                    if let Ok(sid) = attach(self.cdp(), &id).await {
                        let _ = init_tab(self.cdp(), &sid, self.mode).await;
                        self.emu_for_new_tab(&sid).await;
                        self.tabs.push(Tab { target_id: id, sid });
                        self.cur = 0;
                        changed = true;
                    }
                }
            }
        }
        if let Some(t) = self.tabs.get(self.cur) {
            self.sid = t.sid.clone();
        }
        if changed {
            let _ = self.cdp().send("Page.bringToFront", json!({}), self.s()).await;
            self.wait_ready().await;
        }
        changed
    }

    pub async fn tab_list(&mut self) -> Result<String> {
        let policy = crate::cdp::access::policy()?;
        self.sync_tabs().await;
        let infos = self.target_infos().await;
        let mut out = String::new();
        for (i, t) in self.tabs.iter().enumerate() {
            let info = infos.iter().find(|x| x["targetId"].as_str() == Some(t.target_id.as_str()));
            let title = info.and_then(|x| x["title"].as_str()).unwrap_or("");
            let url = info.and_then(|x| x["url"].as_str()).unwrap_or("");
            if !policy.allows(url) {
                out.push_str(&format!("  {}. [域名白名单已屏蔽]\n", i + 1));
                continue;
            }
            out.push_str(&format!(
                "{} {}. {} - {}\n",
                if i == self.cur { "*" } else { " " },
                i + 1,
                title.chars().take(60).collect::<String>(),
                url.chars().take(100).collect::<String>()
            ));
        }
        Ok(out)
    }

    pub async fn tab_switch(&mut self, index: usize) -> Result<()> {
        self.sync_tabs().await;
        if index == 0 || index > self.tabs.len() {
            bail!("no tab {index}; there are {} (use tab list)", self.tabs.len());
        }
        let policy = crate::cdp::access::policy()?;
        if policy.enabled {
            let infos = self.target_infos().await;
            let target = &self.tabs[index - 1].target_id;
            let url = infos.iter().find(|x| x["targetId"].as_str() == Some(target))
                .and_then(|x| x["url"].as_str()).unwrap_or_default();
            anyhow::ensure!(policy.allows(url), "目标标签页不在域名白名单内");
        }
        self.cur = index - 1;
        self.sid = self.tabs[self.cur].sid.clone();
        let _ = self.cdp().send("Page.bringToFront", json!({}), self.s()).await;
        Ok(())
    }

    pub async fn tab_close(&mut self, index: usize) -> Result<()> {
        self.sync_tabs().await;
        if index == 0 || index > self.tabs.len() {
            bail!("no tab {index}; there are {} (use tab list)", self.tabs.len());
        }
        if self.tabs.len() == 1 {
            bail!("cannot close the only tab");
        }
        let t = self.tabs.remove(index - 1);
        let _ = self.cdp().send("Target.closeTarget", json!({"targetId": t.target_id}), None).await;
        if index - 1 < self.cur || self.cur >= self.tabs.len() {
            self.cur = self.cur.saturating_sub(1).min(self.tabs.len() - 1);
        }
        self.sid = self.tabs[self.cur].sid.clone();
        let _ = self.cdp().send("Page.bringToFront", json!({}), self.s()).await;
        Ok(())
    }

    // ---------- scrolling ----------

}
