//! Dev mode `storage`, `perf` and `a11y`: what the page keeps (cookies, web storage), how it
//! performs (Web Vitals and loading numbers) and what a quick accessibility pass finds. All read-only.

use super::*;

/// Web storage of the page: [{area, key, value}].
const STORAGE_JS: &str = r#"(()=>{
  const out=[];
  for(const [area,st] of [['local',()=>localStorage],['session',()=>sessionStorage]]){
    try{ const s=st(); for(let i=0;i<s.length;i++){const k=s.key(i); out.push({area,key:k,value:String(s.getItem(k))});} }
    catch(e){ out.push({area,error:String(e&&e.message||e)}); }
  }
  return out;
})()"#;

/// IndexedDB databases (stores, record counts, a few keys, the first record), Cache Storage and
/// service workers. Read-only: databases are opened at their current version, so nothing upgrades.
const IDB_JS: &str = r#"(async()=>{
  const out={idb:[],caches:[],sw:[]};
  const T=(p,ms)=>Promise.race([p,new Promise((_,r)=>setTimeout(()=>r(new Error('timed out')),ms))]);
  const req=r=>new Promise((res,rej)=>{r.onsuccess=()=>res(r.result);r.onerror=()=>rej(r.error);});
  try{
    if(indexedDB.databases){
      for(const d of await T(indexedDB.databases(),2000)){
        const info={name:d.name,version:d.version,stores:[]};
        try{
          const db=await T(new Promise((res,rej)=>{const r=indexedDB.open(d.name);r.onsuccess=()=>res(r.result);r.onerror=()=>rej(r.error);r.onblocked=()=>rej(new Error('blocked'));}),2000);
          try{
            for(const n of Array.from(db.objectStoreNames)){
              const st=db.transaction(n,'readonly').objectStore(n);
              const count=await T(req(st.count()),2000);
              const keys=await T(req(st.getAllKeys(undefined,3)),2000);
              let first=null; try{ const a=await T(req(st.getAll(undefined,1)),2000); if(a.length) first=JSON.stringify(a[0]); }catch(e){}
              info.stores.push({name:n,keyPath:st.keyPath,autoIncrement:st.autoIncrement,indexes:Array.from(st.indexNames),count,keys:keys.map(k=>String(k)),first});
            }
          } finally { db.close(); }
        }catch(e){ info.error=String(e&&e.message||e); }
        out.idb.push(info);
      }
    }
  }catch(e){ out.idbError=String(e&&e.message||e); }
  try{ for(const k of await caches.keys()){ const c=await caches.open(k); out.caches.push({name:k,count:(await c.keys()).length}); } }catch(e){}
  try{ for(const r of await navigator.serviceWorker.getRegistrations()) out.sw.push({scope:r.scope,state:(r.active||r.waiting||r.installing||{}).state||''}); }catch(e){}
  return out;
})()"#;

/// Loading and rendering numbers. Resolves after a short moment so buffered observers have reported.
const PERF_JS: &str = r#"new Promise(res=>{
  const desc=e=>{ if(!e) return ''; let s=e.tagName.toLowerCase(); if(e.id) s+='#'+e.id; else if(typeof e.className==='string'&&e.className.trim()) s+='.'+e.className.trim().split(/\s+/)[0]; return '<'+s+'>'; };
  let lcp=null, cls=0, shifts=0, blocking=0, tasks=0;
  const watch=(type,cb)=>{ try{ const o=new PerformanceObserver(l=>l.getEntries().forEach(cb)); o.observe({type,buffered:true}); }catch(e){} };
  watch('largest-contentful-paint',e=>{ lcp={t:e.startTime,el:desc(e.element),size:e.size,url:e.url||''}; });
  watch('layout-shift',e=>{ if(!e.hadRecentInput){ cls+=e.value; shifts++; } });
  watch('longtask',e=>{ tasks++; blocking+=Math.max(0,e.duration-50); });
  setTimeout(()=>{
    const nav=performance.getEntriesByType('navigation')[0]||{};
    const fcp=(performance.getEntriesByType('paint').find(p=>p.name==='first-contentful-paint')||{}).startTime;
    const res_=performance.getEntriesByType('resource');
    const by={};
    for(const r of res_){ const t=r.initiatorType==='img'||r.initiatorType==='image'?'images':(r.initiatorType==='script'?'scripts':(r.initiatorType==='css'||r.initiatorType==='link'&&/\.css/.test(r.name)?'styles':(r.initiatorType==='fetch'||r.initiatorType==='xmlhttprequest'?'fetch/xhr':'other')));
      const b=by[t]||(by[t]={n:0,bytes:0}); b.n++; b.bytes+=r.transferSize||0; }
    res({
      ttfb:nav.responseStart, domContentLoaded:nav.domContentLoadedEventEnd, load:nav.loadEventEnd||null,
      fcp, lcp, cls, shifts, longTasks:tasks, blocking,
      requests:res_.length, bytes:res_.reduce((a,r)=>a+(r.transferSize||0),0), by,
      nodes:document.getElementsByTagName('*').length,
      heap:(performance.memory&&performance.memory.usedJSHeapSize)||null,
      documentBytes:nav.transferSize||0
    });
  },300);
})"#;

/// A quick accessibility pass: [{rule, impact, help, count, examples}]. Static checks on the
/// page as it is now; not a replacement for a full audit.
const A11Y_JS: &str = r#"(()=>{
  const issues=[]; const add=(rule,impact,help,els)=>{ if(els.length) issues.push({rule,impact,help,count:els.length,examples:els.slice(0,3).map(sel)}); };
  const norm=s=>(s||'').replace(/\s+/g,' ').trim();
  const sel=e=>{ if(typeof e==='string') return e; let s=e.tagName.toLowerCase(); if(e.id) s+='#'+e.id; else if(typeof e.className==='string'&&e.className.trim()) s+='.'+e.className.trim().split(/\s+/)[0];
    const t=norm(e.innerText||e.getAttribute('alt')||e.getAttribute('src')||e.getAttribute('href')||'').slice(0,30); return t?s+' "'+t+'"':s; };
  const all=Array.from(document.querySelectorAll('body *'));
  const shown=e=>{ const r=e.getBoundingClientRect(), cs=getComputedStyle(e); return r.width>0&&r.height>0&&cs.visibility!=='hidden'&&cs.display!=='none'&&parseFloat(cs.opacity)>0; };
  const nameOf=e=>{
    let n=e.getAttribute('aria-label');
    if(!n&&e.getAttribute('aria-labelledby')) n=e.getAttribute('aria-labelledby').split(/\s+/).map(i=>{const x=document.getElementById(i);return x?x.textContent:''}).join(' ');
    if(!n&&e.labels&&e.labels.length) n=Array.from(e.labels).map(l=>l.textContent).join(' ');
    if(!n){ const t=e.tagName.toLowerCase(), ty=(e.getAttribute('type')||'').toLowerCase();
      if(t==='input'&&['button','submit','reset'].includes(ty)) n=e.value||(ty==='submit'?'Submit':'Reset');
      else if(t==='input'&&ty==='image') n=e.getAttribute('alt');
      else n=e.innerText||e.textContent; }
    if(!norm(n)){ const im=e.querySelector&&e.querySelector('img[alt],svg title,[aria-label]'); if(im) n=im.getAttribute('alt')||im.getAttribute('aria-label')||im.textContent; }
    if(!norm(n)) n=e.getAttribute('title');
    return norm(n);
  };
  // text alternatives
  add('image-alt','critical','Images need an alt attribute (alt="" for decoration)',all.filter(e=>e.tagName==='IMG'&&!e.hasAttribute('alt')&&e.getAttribute('role')!=='presentation'&&e.getAttribute('role')!=='none'&&shown(e)));
  add('control-name','critical','Buttons, links and form fields need a name a screen reader can read',
    all.filter(e=>(e.matches('button,a[href],select,textarea,input:not([type=hidden]),[role=button],[role=link],[role=checkbox],[role=textbox],[role=combobox],[role=menuitem],[role=tab],[role=switch]'))&&shown(e)&&!e.disabled&&!nameOf(e)));
  add('frame-title','serious','Frames need a title',all.filter(e=>(e.tagName==='IFRAME'||e.tagName==='FRAME')&&!e.getAttribute('title')&&shown(e)));
  // document
  const doc=[]; if(!document.documentElement.getAttribute('lang')) doc.push('<html>'); add('html-lang','serious','The page needs a lang attribute on <html>',doc);
  const tt=[]; if(!norm(document.title)) tt.push('<title>'); add('document-title','serious','The page needs a title',tt);
  const vp=document.querySelector('meta[name=viewport]'); const zoom=[];
  if(vp&&/user-scalable\s*=\s*(no|0)|maximum-scale\s*=\s*(0?\.\d+|1(\.0+)?)\b/i.test(vp.getAttribute('content')||'')) zoom.push('meta viewport');
  add('zoom','critical','Zooming must not be disabled (user-scalable, maximum-scale)',zoom);
  const mains=[]; if(!document.querySelector('main,[role=main]')) mains.push('page'); add('landmark-main','moderate','A page should have one main landmark',mains);
  // structure
  const hs=Array.from(document.querySelectorAll('h1,h2,h3,h4,h5,h6,[role=heading]')).filter(shown);
  const lvl=e=>e.hasAttribute('aria-level')?+e.getAttribute('aria-level'):(/^H[1-6]$/.test(e.tagName)?+e.tagName[1]:2);
  const skip=[]; let prev=0; for(const h of hs){ const l=lvl(h); if(prev&&l>prev+1) skip.push(h); prev=l; }
  add('heading-order','moderate','Heading levels should go down one at a time (h1, h2, h3)',skip);
  const h1=hs.filter(h=>lvl(h)===1); const h1x=[]; if(h1.length===0&&hs.length) h1x.push('page has no h1'); if(h1.length>1) h1.slice(1).forEach(h=>h1x.push(h));
  add('page-h1','moderate','A page should have exactly one h1',h1x);
  const seen={}, dup=[]; for(const e of document.querySelectorAll('[id]')){ (seen[e.id]=seen[e.id]||[]).push(e); }
  for(const k in seen) if(seen[k].length>1) dup.push('#'+k+' (×'+seen[k].length+')');
  add('duplicate-id','minor','ids must be unique',dup);
  // keyboard
  add('tabindex','serious','Do not use a tabindex above 0 (it breaks the natural tab order)',all.filter(e=>+e.getAttribute('tabindex')>0));
  add('aria-hidden-focusable','serious','Content hidden with aria-hidden must not contain focusable elements',
    all.filter(e=>e.closest('[aria-hidden=true]')&&e.matches('a[href],button,input:not([type=hidden]),select,textarea,[tabindex]:not([tabindex="-1"])')&&!e.disabled));
  add('target-size','minor','Click targets should be at least 24x24 px (small ones are hard to hit on a phone)',
    all.filter(e=>e.matches('button,a[href],input:not([type=hidden]):not([type=checkbox]):not([type=radio]),select,[role=button]')&&shown(e)&&(()=>{const r=e.getBoundingClientRect(); if(e.tagName==='A'&&e.closest('p,li,span')&&!e.closest('nav')&&getComputedStyle(e).display==='inline') return false; return r.width<24||r.height<24;})()));
  // contrast: text with a plain background (anything with an image or gradient behind it is skipped)
  const parse=c=>{ const m=c.match(/rgba?\(([^)]+)\)/); if(!m) return null; const p=m[1].split(/[ ,\/]+/).filter(Boolean).map(Number); return {r:p[0],g:p[1],b:p[2],a:p.length>3?p[3]:1}; };
  const over=(f,b)=>({r:f.r*f.a+b.r*(1-f.a),g:f.g*f.a+b.g*(1-f.a),b:f.b*f.a+b.b*(1-f.a),a:1});
  const lum=c=>{ const f=v=>{v/=255;return v<=0.03928?v/12.92:Math.pow((v+0.055)/1.055,2.4)}; return 0.2126*f(c.r)+0.7152*f(c.g)+0.0722*f(c.b); };
  const bgOf=e=>{ const stack=[]; for(let n=e;n&&n.nodeType===1;n=n.parentElement){ const cs=getComputedStyle(n); if(cs.backgroundImage!=='none') return null; const c=parse(cs.backgroundColor); if(c&&c.a>0){ stack.push(c); if(c.a>=1) break; } }
    let b={r:255,g:255,b:255,a:1}; for(let i=stack.length-1;i>=0;i--) b=over(stack[i],b); return b; };
  const low=[]; let looked=0;
  for(const e of all){ if(looked>1500) break;
    if(![...e.childNodes].some(n=>n.nodeType===3&&norm(n.nodeValue))||!shown(e)) continue; looked++;
    const cs=getComputedStyle(e); const fg=parse(cs.color); const bg=bgOf(e); if(!fg||!bg||fg.a===0) continue;
    const f=over(fg,bg); const l1=lum(f), l2=lum(bg); const ratio=(Math.max(l1,l2)+0.05)/(Math.min(l1,l2)+0.05);
    const size=parseFloat(cs.fontSize), bold=parseInt(cs.fontWeight)>=700; const large=size>=24||(size>=18.66&&bold);
    if(ratio<(large?3:4.5)) low.push(sel(e)+' ('+ratio.toFixed(1)+':1)'); }
  add('color-contrast','serious','Text needs a contrast ratio of 4.5:1 (3:1 for large text) against its background',low);
  return {issues,checked:{elements:all.length,textNodes:looked}};
})()"#;

fn cut(s: &str, n: usize) -> String {
    if s.chars().count() > n { format!("{}…", s.chars().take(n).collect::<String>()) } else { s.to_string() }
}

fn ago(secs: f64) -> String {
    let a = secs.abs();
    let t = if a >= 86400.0 { format!("{:.0} d", a / 86400.0) } else if a >= 3600.0 { format!("{:.0} h", a / 3600.0) } else if a >= 60.0 { format!("{:.0} min", a / 60.0) } else { format!("{a:.0} s") };
    if secs >= 0.0 { format!("in {t}") } else { format!("{t} ago") }
}

/// Names that hold secrets: their values stay hidden unless asked for.
pub fn secret_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "sid" || n.ends_with("_sid") || ["token", "secret", "passw", "auth", "session", "jwt", "key", "credential", "csrf", "xsrf", "otp", "cookie"].iter().any(|w| n.contains(w))
}

fn value_text(name: &str, v: &str, reveal: bool) -> String {
    if secret_name(name) && !reveal {
        format!("«hidden, {} chars; reveal=true shows it»", v.chars().count())
    } else {
        format!("{:?}", cut(&v.split_whitespace().collect::<Vec<_>>().join(" "), 100))
    }
}

impl Session {
    /// Cookies and web storage of the current page as text. Values of secret-looking names stay
    /// hidden unless `reveal`. Own hosts only (checked by the caller).
    pub async fn dev_storage(&self, kind: &str, contains: &str, reveal: bool) -> Result<String> {
        let url = self.current_url().await.unwrap_or_default();
        if !super::evaluate::own_page(&url) {
            bail!(
                "storage shows cookies and stored data, so it works only on your own hosts (localhost, loopback, *.localhost, *.test, private network addresses, and hosts listed in AIB_DEV_HOSTS). This page is {}",
                if url.is_empty() { "not loaded".to_string() } else { crate::dev::url_host(&url).to_string() }
            );
        }
        let host = crate::dev::url_host(&url).to_string();
        let want = |k: &str| kind == "all" || kind == k;
        let filt = |n: &str| contains.is_empty() || n.to_ascii_lowercase().contains(&contains.to_ascii_lowercase());
        let mut out: Vec<String> = Vec::new();
        if want("cookies") {
            let r = self.call_json("Network.getCookies", json!({"urls": [url]})).await?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
            let cs: Vec<&Value> = r["cookies"].as_array().into_iter().flatten().filter(|c| filt(c["name"].as_str().unwrap_or(""))).collect();
            out.push(format!("Cookies ({}) for {host}:", cs.len()));
            for c in cs {
                let name = c["name"].as_str().unwrap_or("");
                let mut flags: Vec<String> = Vec::new();
                if c["httpOnly"] == true {
                    flags.push("httpOnly".into());
                }
                if c["secure"] == true {
                    flags.push("secure".into());
                }
                flags.push(format!("sameSite={}", c["sameSite"].as_str().unwrap_or("none")));
                flags.push(format!("path={}", c["path"].as_str().unwrap_or("/")));
                flags.push(match c["expires"].as_f64().filter(|e| *e > 0.0) {
                    Some(e) => format!("expires {}", ago(e - now)),
                    None => "session cookie".into(),
                });
                out.push(format!("  {name}  {}  {}", flags.join(" "), value_text(name, c["value"].as_str().unwrap_or(""), reveal)));
            }
        }
        if want("local") || want("session") {
            let v = self.eval(STORAGE_JS).await?;
            for (area, label) in [("local", "localStorage"), ("session", "sessionStorage")] {
                if !want(area) {
                    continue;
                }
                let rows: Vec<&Value> = v.as_array().into_iter().flatten().filter(|r| r["area"] == area).collect();
                if let Some(e) = rows.iter().find_map(|r| r["error"].as_str()) {
                    out.push(format!("{label}: not readable ({e})"));
                    continue;
                }
                let rows: Vec<&&Value> = rows.iter().filter(|r| filt(r["key"].as_str().unwrap_or(""))).collect();
                out.push(format!("{label} ({}):", rows.len()));
                for r in rows {
                    let k = r["key"].as_str().unwrap_or("");
                    out.push(format!("  {k}  {}", value_text(k, r["value"].as_str().unwrap_or(""), reveal)));
                }
            }
        }
        if want("indexeddb") || want("caches") {
            let r = self.call_json("Runtime.evaluate", json!({"expression": IDB_JS, "awaitPromise": true, "returnByValue": true})).await?;
            if r.get("exceptionDetails").is_some() {
                bail!("IndexedDB could not be read: {}", r["exceptionDetails"]["exception"]["description"].as_str().unwrap_or("script error"));
            }
            let v = &r["result"]["value"];
            let explicit = |k: &str| kind == k;
            if want("indexeddb") {
                let dbs: Vec<&Value> = v["idb"].as_array().into_iter().flatten().filter(|d| filt(d["name"].as_str().unwrap_or("")) || d["stores"].as_array().is_some_and(|s| s.iter().any(|x| filt(x["name"].as_str().unwrap_or(""))))).collect();
                if let Some(e) = v["idbError"].as_str() {
                    out.push(format!("IndexedDB: not readable ({e})"));
                } else if !dbs.is_empty() || explicit("indexeddb") {
                    out.push(format!("IndexedDB ({} database{}):", dbs.len(), if dbs.len() == 1 { "" } else { "s" }));
                    for d in dbs {
                        let dn = d["name"].as_str().unwrap_or("");
                        out.push(format!("  {dn} (version {})", d["version"]));
                        if let Some(e) = d["error"].as_str() {
                            out.push(format!("    not readable: {e}"));
                        }
                        for s in d["stores"].as_array().into_iter().flatten() {
                            let sn = s["name"].as_str().unwrap_or("");
                            let key = match &s["keyPath"] {
                                Value::String(k) => format!("keyPath {k}"),
                                Value::Array(a) => format!("keyPath [{}]", a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")),
                                _ if s["autoIncrement"] == true => "auto keys".to_string(),
                                _ => "out-of-line keys".to_string(),
                            };
                            let idx: Vec<&str> = s["indexes"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
                            let secret = secret_name(sn) || secret_name(dn);
                            let keys: Vec<&str> = s["keys"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
                            let mut line = format!("    {sn}: {} record{}, {key}", s["count"], if s["count"].as_u64() == Some(1) { "" } else { "s" });
                            if !idx.is_empty() {
                                line.push_str(&format!(", indexes [{}]", idx.join(", ")));
                            }
                            if !keys.is_empty() {
                                line.push_str(&if secret && !reveal { format!(", keys «hidden; reveal=true shows them»") } else { format!(", first keys {}", keys.join(", ")) });
                            }
                            out.push(line);
                            if reveal {
                                if let Some(f) = s["first"].as_str() {
                                    out.push(format!("      first record: {}", cut(f, 200)));
                                }
                            }
                        }
                    }
                    if !reveal {
                        out.push("  (record contents are not shown; reveal=true shows the first record of each store)".into());
                    }
                }
            }
            if want("caches") {
                let cs: Vec<&Value> = v["caches"].as_array().into_iter().flatten().filter(|c| filt(c["name"].as_str().unwrap_or(""))).collect();
                if !cs.is_empty() || explicit("caches") {
                    out.push(format!("Cache Storage ({}):", cs.len()));
                    for c in cs {
                        out.push(format!("  {}  {} entries", c["name"].as_str().unwrap_or(""), c["count"]));
                    }
                }
                let sw: Vec<&Value> = v["sw"].as_array().into_iter().flatten().collect();
                if !sw.is_empty() || explicit("caches") {
                    out.push(format!("Service workers ({}):", sw.len()));
                    for w in sw {
                        out.push(format!("  {}  {}", w["scope"].as_str().unwrap_or(""), w["state"].as_str().unwrap_or("")));
                    }
                }
            }
        }
        Ok(out.join("\n"))
    }

    /// Web Vitals and loading numbers of the page, as text.
    pub async fn dev_perf(&self) -> Result<String> {
        let v = self.call_json("Runtime.evaluate", json!({"expression": PERF_JS, "awaitPromise": true, "returnByValue": true})).await?;
        if v.get("exceptionDetails").is_some() {
            bail!("the page could not be measured: {}", v["exceptionDetails"]["exception"]["description"].as_str().unwrap_or("script error"));
        }
        let p = &v["result"]["value"];
        let rate = |val: f64, good: f64, poor: f64| if val <= good { "good" } else if val <= poor { "needs improvement" } else { "poor" };
        let ms = |k: &str| p[k].as_f64().filter(|x| *x > 0.0);
        let mut l: Vec<String> = Vec::new();
        let url = self.current_url().await.unwrap_or_default();
        l.push(format!("Performance of {}:", cut(&url, 100)));
        let mut vit: Vec<String> = Vec::new();
        vit.push(match ms("ttfb") { Some(t) => format!("TTFB {t:.0} ms ({})", rate(t, 800.0, 1800.0)), None => "TTFB not reported".into() });
        vit.push(match ms("fcp") { Some(t) => format!("FCP {t:.0} ms ({})", rate(t, 1800.0, 3000.0)), None => "FCP not reported".into() });
        vit.push(match p["lcp"]["t"].as_f64() {
            Some(t) => format!("LCP {t:.0} ms ({}){}", rate(t, 2500.0, 4000.0), p["lcp"]["el"].as_str().filter(|e| !e.is_empty()).map(|e| format!(" {e}")).unwrap_or_default()),
            None => "LCP not reported (nothing large painted yet)".into(),
        });
        let cls = p["cls"].as_f64().unwrap_or(0.0);
        vit.push(format!("CLS {cls:.3} ({}){}", rate(cls, 0.1, 0.25), if cls > 0.0 { format!(" in {} shifts", p["shifts"].as_u64().unwrap_or(0)) } else { String::new() }));
        l.push(format!("  {}", vit.join(" | ")));
        let tasks = p["longTasks"].as_u64().unwrap_or(0);
        l.push(format!("  long tasks (over 50 ms): {tasks}{}", if tasks > 0 { format!(", ~{:.0} ms of blocking", p["blocking"].as_f64().unwrap_or(0.0)) } else { String::new() }));
        let nums: Vec<String> = [("DOMContentLoaded", "domContentLoaded"), ("load", "load")].iter().filter_map(|(n, k)| ms(k).map(|t| format!("{n} {t:.0} ms"))).collect();
        if !nums.is_empty() {
            l.push(format!("  {}", nums.join(", ")));
        }
        let bytes = |b: f64| if b >= 1_048_576.0 { format!("{:.1} MB", b / 1_048_576.0) } else if b >= 1024.0 { format!("{:.0} KB", b / 1024.0) } else { format!("{b:.0} B") };
        let mut by: Vec<String> = Vec::new();
        if let Some(o) = p["by"].as_object() {
            let mut kinds: Vec<(&String, &Value)> = o.iter().collect();
            kinds.sort_by(|a, b| b.1["bytes"].as_f64().partial_cmp(&a.1["bytes"].as_f64()).unwrap_or(std::cmp::Ordering::Equal));
            for (k, x) in kinds {
                by.push(format!("{} {} ({})", x["n"], k, bytes(x["bytes"].as_f64().unwrap_or(0.0))));
            }
        }
        l.push(format!("  requests: {}, transferred {}{}", p["requests"], bytes(p["bytes"].as_f64().unwrap_or(0.0)), if by.is_empty() { String::new() } else { format!(" — {}", by.join(", ")) }));
        let heap = p["heap"].as_f64().map(|h| format!(", JS heap {}", bytes(h))).unwrap_or_default();
        l.push(format!("  DOM nodes: {}{heap}", p["nodes"]));
        l.push("  (CLS counts the shifts since the page loaded: read it again after the interaction you care about; thresholds are Google's Core Web Vitals)".into());
        Ok(l.join("\n"))
    }

    /// A quick accessibility pass over the page as it is now.
    pub async fn dev_a11y(&self) -> Result<String> {
        let v = self.call_json("Runtime.evaluate", json!({"expression": A11Y_JS, "returnByValue": true})).await?;
        if v.get("exceptionDetails").is_some() {
            bail!("the page could not be checked: {}", v["exceptionDetails"]["exception"]["description"].as_str().unwrap_or("script error"));
        }
        let r = &v["result"]["value"];
        let mut issues: Vec<&Value> = r["issues"].as_array().into_iter().flatten().collect();
        let rank = |i: &Value| match i["impact"].as_str().unwrap_or("") { "critical" => 0, "serious" => 1, "moderate" => 2, _ => 3 };
        issues.sort_by_key(|i| rank(i));
        let total: u64 = issues.iter().map(|i| i["count"].as_u64().unwrap_or(0)).sum();
        let checked = format!("{} elements", r["checked"]["elements"]);
        if issues.is_empty() {
            return Ok(format!("a11y: no problems found by these checks ({checked}). It covers names, alt text, headings, ids, focus order, target size, zoom and contrast; it is not a full audit."));
        }
        let mut l = vec![format!("a11y: {total} problems in {} rules ({checked}):", issues.len())];
        for i in issues {
            let ex: Vec<&str> = i["examples"].as_array().into_iter().flatten().filter_map(|e| e.as_str()).collect();
            let more = i["count"].as_u64().unwrap_or(0).saturating_sub(ex.len() as u64);
            l.push(format!(
                "  [{}] {} ×{} — {}\n      e.g. {}{}",
                i["impact"].as_str().unwrap_or(""),
                i["rule"].as_str().unwrap_or(""),
                i["count"],
                i["help"].as_str().unwrap_or(""),
                ex.join("; "),
                if more > 0 { format!(" (+{more} more)") } else { String::new() }
            ));
        }
        l.push("  (quick static checks, not a full audit: keyboard use, screen reader wording and anything that needs judgement still need a person)".into());
        Ok(l.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_looking_names() {
        for n in ["token", "access_token", "JSESSIONID", "X-CSRF", "apiKey", "password", "auth", "sid"] {
            assert!(secret_name(n), "{n}");
        }
        for n in ["theme", "lang", "count", "sidebar_width"] {
            assert!(!secret_name(n), "{n}");
        }
    }

    #[test]
    fn values_are_hidden_or_cut() {
        assert!(value_text("token", "abc", false).contains("hidden, 3 chars"));
        assert_eq!(value_text("token", "abc", true), "\"abc\"");
        assert_eq!(value_text("theme", "dark", false), "\"dark\"");
        assert!(value_text("theme", &"x".repeat(300), false).ends_with("…\""));
    }

    #[test]
    fn times() {
        assert_eq!(ago(7200.0), "in 2 h");
        assert_eq!(ago(-90.0), "2 min ago");
    }
}
