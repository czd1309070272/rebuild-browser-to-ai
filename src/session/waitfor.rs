//! `wait_for`: poll the page until a set of conditions all hold, or say which ones did not.

use super::*;

/// Evaluated in the page with the conditions as its argument. Returns one row per condition
/// ({k, ok, got}) and a signature of the text a person can read (to tell when it stops changing).
const WAIT_JS: &str = r#"(c=>{
  const norm=s=>(s||'').replace(/\s+/g,' ').trim();
  const body=norm(document.body?document.body.innerText:'');
  const rows=[];
  if(c.url!=null) rows.push({k:'url',ok:location.href.includes(c.url),got:location.href});
  if(c.title!=null) rows.push({k:'title',ok:document.title.includes(c.title),got:document.title});
  if(c.has_text!=null) rows.push({k:'has_text',ok:body.includes(norm(c.has_text))});
  if(c.no_text!=null){const w=norm(c.no_text),i=body.indexOf(w);
    rows.push({k:'no_text',ok:i<0,got:i<0?'':body.slice(Math.max(0,i-30),i+w.length+60)});}
  if(c.target){
    const t=c.target,sel='a,button,input,select,textarea,summary,[role=button],[role=link],[role=checkbox],[role=switch],[role=radio],[role=combobox],[role=tab],[role=menuitem],[role=option],[contenteditable=""],[contenteditable=true],[onclick]';
    let list=[];
    try{
      // (within: only inside a match of that selector; _rolesel / _kindsel are filled in by aib)
      // (open shadow roots count: component libraries keep their inputs and buttons there)
      const roots=[document]; for(let k=0;k<roots.length&&k<200;k++) for(const h of roots[k].querySelectorAll('*')) if(h.shadowRoot) roots.push(h.shadowRoot);
      const inScope=e=>{ if(t.within==null) return true; for(let n=e;n;n=n.parentNode||n.host) if(n.nodeType===1&&n.matches(t.within)) return true; return false; };
      const qa=s=>{ const out=[]; for(const r of roots) for(const e of r.querySelectorAll(s)) if(!out.includes(e)&&inScope(e)) out.push(e); return out; };
      const lab=e=>norm(e.innerText||e.getAttribute('aria-label')||e.getAttribute('placeholder')||e.title||(e.value&&typeof e.value==='string'?e.value:'')).toLowerCase();
      const byText=all=>{ const w=norm(t.text).toLowerCase(); const ex=all.filter(e=>lab(e)===w); return ex.length?ex:all.filter(e=>lab(e).includes(w)); };
      if(t.testid!=null){const q=String(t.testid).replace(/\\/g,'\\\\').replace(/"/g,'\\"');
        list=qa('[data-testid="'+q+'"],[data-test-id="'+q+'"],[data-test="'+q+'"],[data-cy="'+q+'"]');}
      else if(t.css!=null) list=qa(t.css);
      else if(t._rolesel!=null){ list=qa(t._rolesel); if(t.text!=null) list=byText(list); }
      else if(t.text!=null) list=byText(qa(sel));
      if(t._kindsel) list=list.filter(e=>e.matches(t._kindsel));
      if(t.nth!=null) list=list[t.nth-1]?[list[t.nth-1]]:[];
    }catch(e){rows.push({k:'target',ok:false,got:'invalid selector',bad:true});}
    if(!rows.some(r=>r.bad)){
      const vis=e=>{const s=getComputedStyle(e),r=e.getBoundingClientRect();return r.width>0&&r.height>0&&s.visibility!=='hidden'&&s.display!=='none'&&parseFloat(s.opacity)>0;};
      const en=e=>!(e.matches(':disabled')||e.getAttribute('aria-disabled')==='true');
      const u=c.until||'present';
      const ok={present:list.length>0,gone:list.length===0,visible:list.some(vis),hidden:!list.some(vis),
        enabled:list.some(e=>vis(e)&&en(e)),disabled:list.length>0&&list.every(e=>!en(e))}[u];
      rows.push({k:'target',ok:!!ok,got:list.length+' match'+(list.length===1?'':'es')+(list.length?' ('+list.filter(vis).length+' visible, '+list.filter(en).length+' enabled)':'')});
    }
  }
  let h=0;const s=body.slice(0,200000);for(let i=0;i<s.length;i++)h=(h*31+s.charCodeAt(i))|0;
  return {rows,sig:body.length+':'+h};
})"#;

pub struct Waited {
    pub ok: bool,
    pub ms: u128,
    pub rows: Vec<(bool, String)>,
}

fn q(s: &str) -> String {
    let s = if s.chars().count() > 80 { format!("{}…", s.chars().take(80).collect::<String>()) } else { s.to_string() };
    format!("\"{s}\"")
}

impl Session {
    /// Wait until every condition in `c` holds at once. Conditions: `url`, `title` (contain),
    /// `has_text`, `no_text`, `target` + `until` (present, gone, visible, hidden, enabled, disabled),
    /// `quiet_ms` (the readable text has not changed for that long: a streamed answer has ended) and
    /// `network_idle` (nothing in flight for 500 ms). Polls every 100 ms up to `timeout_ms`.
    pub async fn wait_for(&mut self, c: &Value, timeout_ms: u64) -> Result<Waited> {
        let quiet = c["quiet_ms"].as_u64();
        let idle = c["network_idle"].as_bool() == Some(true);
        let start = Instant::now();
        let deadline = start + Duration::from_millis(timeout_ms);
        // the page is given the selectors for `role` and `kind` (one table, kept in Rust)
        let mut cc = c.clone();
        if let Some(t) = cc.get_mut("target").and_then(|t| t.as_object_mut()) {
            if let Some(r) = t.get("role").and_then(|r| r.as_str()).map(str::to_string) {
                if !super::target::valid_role(&r) {
                    bail!("role must be a plain ARIA role like button, link, textbox, checkbox or tab, got {r:?}");
                }
                t.insert("_rolesel".into(), json!(super::target::role_selector(&r)));
            }
            if let Some(k) = t.get("kind").and_then(|k| k.as_str()).and_then(super::target::kind_selector) {
                t.insert("_kindsel".into(), json!(k));
            }
        }
        let expr = format!("({WAIT_JS})({})", cc);
        let (mut sig, mut changed) = (String::new(), Instant::now());
        let mut busy_until = Instant::now();
        loop {
            let v = self.eval(&expr).await?;
            let now = Instant::now();
            let s = v["sig"].as_str().unwrap_or("").to_string();
            if s != sig {
                sig = s;
                changed = now;
            }
            let pending = if idle { self.dev_pending() } else { Vec::new() };
            if !pending.is_empty() {
                busy_until = now + Duration::from_millis(500);
            }
            let mut rows: Vec<(bool, String)> = Vec::new();
            if !v.is_object() {
                // mid-navigation or a page that throws: not ready yet, never a pass
                rows.push((false, "FAIL the page could not be read (still loading?)".to_string()));
            }
            for r in v["rows"].as_array().into_iter().flatten() {
                let (ok, got) = (r["ok"].as_bool() == Some(true), r["got"].as_str().unwrap_or(""));
                let line = match (r["k"].as_str().unwrap_or(""), ok) {
                    ("url", true) => format!("PASS url contains {}", q(c["url"].as_str().unwrap_or(""))),
                    ("url", false) => format!("FAIL url contains {}: actual {}", q(c["url"].as_str().unwrap_or("")), q(got)),
                    ("title", true) => format!("PASS title contains {}", q(c["title"].as_str().unwrap_or(""))),
                    ("title", false) => format!("FAIL title contains {}: actual {}", q(c["title"].as_str().unwrap_or("")), q(got)),
                    ("has_text", true) => format!("PASS the page shows {}", q(c["has_text"].as_str().unwrap_or(""))),
                    ("has_text", false) => format!("FAIL the page does not show {}", q(c["has_text"].as_str().unwrap_or(""))),
                    ("no_text", true) => format!("PASS the page no longer shows {}", q(c["no_text"].as_str().unwrap_or(""))),
                    ("no_text", false) => format!("FAIL the page still shows {}: …{}…", q(c["no_text"].as_str().unwrap_or("")), got),
                    (_, true) => format!("PASS target {} is {}", c["target"], c["target"]["until"].as_str().unwrap_or("present")),
                    (_, false) if got == "invalid selector" => bail!("target {} is not a valid CSS selector", c["target"]),
                    (_, false) => format!("FAIL target {} is not {}: {got}", c["target"], c["target"]["until"].as_str().unwrap_or("present")),
                };
                rows.push((ok, line));
            }
            if let Some(ms) = quiet {
                let for_ms = now.duration_since(changed).as_millis();
                let ok = for_ms >= ms as u128;
                rows.push((ok, if ok { format!("PASS the page text has not changed for {ms} ms") } else { format!("FAIL the page text changed {for_ms} ms ago (needs {ms} ms of quiet)") }));
            }
            if idle {
                let ok = now >= busy_until;
                rows.push((ok, if ok { "PASS no requests in flight for 500 ms".to_string() } else { format!("FAIL {} request(s) in flight: {}", pending.len(), pending.iter().take(3).map(|p| p.chars().take(100).collect::<String>()).collect::<Vec<_>>().join("; ")) }));
            }
            let ok = rows.iter().all(|(o, _)| *o);
            if ok || now >= deadline {
                return Ok(Waited { ok, ms: start.elapsed().as_millis(), rows });
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}
