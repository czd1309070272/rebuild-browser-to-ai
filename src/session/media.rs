//! The pictures, videos and sounds a page holds: what they are, where they live, and (when asked)
//! the files themselves, fetched by the browser with the page's own cookies.

use super::*;
use base64::Engine;

/// Everything the page offers as media, from the page as it is now. Open shadow roots are searched.
/// A lazy image gets the address it will load, a video its sources and poster, a link to a media
/// file counts, and so do large CSS background pictures and the page's own share picture.
const LIST_JS: &str = r#"(()=>{
const out=[],seen=new Set();
const abs=u=>{if(!u)return null;u=String(u).trim();if(/^(data|blob):/i.test(u))return u;try{return new URL(u,document.baseURI).href}catch(e){return null}};
const add=(kind,url,o)=>{const u=abs(url);if(!u)return;const key=kind+'|'+u;if(seen.has(key))return;seen.add(key);out.push(Object.assign({kind,url:u},o||{}))};
const roots=[document];for(let k=0;k<roots.length&&k<300;k++)for(const h of roots[k].querySelectorAll('*'))if(h.shadowRoot)roots.push(h.shadowRoot);
const all=s=>roots.flatMap(r=>[...r.querySelectorAll(s)]);
const best=s=>{let b=null,bw=-1;for(const p of String(s||'').split(',')){const t=p.trim().split(/\s+/);if(!t[0])continue;const w=t[1]?parseFloat(t[1]):1;if(w>bw){bw=w;b=t[0]}}return b};
const box=e=>{const r=e.getBoundingClientRect();return [Math.round(r.width),Math.round(r.height)]};
const shown=e=>{const r=e.getBoundingClientRect();const s=getComputedStyle(e);return r.width>0&&r.height>0&&s.visibility!=='hidden'&&s.display!=='none'};
const fulls=new Set();
const LARGE=['data-large','data-zoom','data-zoom-image','data-full','data-fullsize','data-hires','data-highres','data-big','data-large-src','data-full-src','data-src-large','data-image-large','data-original-src','data-origin'];
for(const e of all('img')){
  const sset=e.getAttribute('srcset')||e.getAttribute('data-srcset');
  const u=e.currentSrc||e.src||e.getAttribute('data-src')||e.getAttribute('data-original')||e.getAttribute('data-lazy-src')||best(sset);
  const [sw,sh]=box(e);
  // the big picture behind a thumbnail: a data-* attribute that names it, the picture file the
  // enclosing link opens, or the largest of the srcset
  let full=null;
  for(const k of LARGE){const v=e.getAttribute(k);if(v&&!/^(javascript:|#)/i.test(v)){full=v;break}}
  if(!full){const a=e.closest('a[href]');const h=a&&a.getAttribute('href');
    if(h&&!/^(javascript:|#)/i.test(h)){try{if(/\.(png|jpe?g|gif|webp|avif|bmp)$/.test(new URL(h,document.baseURI).pathname.toLowerCase()))full=h}catch(_){}}}
  if(!full){const b=best(sset);if(b&&abs(b)!==abs(u))full=b}
  const f=abs(full);if(f&&f!==abs(u))fulls.add(f);
  add('image',u,{alt:e.alt||e.title||'',w:e.naturalWidth||0,h:e.naturalHeight||0,sw,sh,hidden:!shown(e),full:f&&f!==abs(u)?f:''});
}
for(const e of all('video,audio')){
  const k=e.tagName.toLowerCase(),[sw,sh]=box(e);
  const srcs=[e.currentSrc||e.src,...[...e.querySelectorAll('source')].map(s=>s.src||s.getAttribute('src'))].filter(Boolean);
  const label=e.getAttribute('aria-label')||e.title||'';
  const dur=isFinite(e.duration)&&e.duration>0?Math.round(e.duration):null;
  for(const u of srcs)add(k,u,{dur,sw,sh,label,hidden:!shown(e)});
  if(!srcs.length)out.push({kind:k,url:'',dur,sw,sh,label,none:true,hidden:!shown(e)});
  if(e.poster)add('image',e.poster,{alt:'poster of a '+k});
  for(const t of e.querySelectorAll('track'))add('track',t.src||t.getAttribute('src'),{label:t.label||t.srclang||''});
}
const ext={png:'image',jpg:'image',jpeg:'image',gif:'image',webp:'image',avif:'image',svg:'image',bmp:'image',ico:'image',mp4:'video',webm:'video',mov:'video',m4v:'video',mkv:'video',m3u8:'video',mpd:'video',mp3:'audio',wav:'audio',ogg:'audio',m4a:'audio',aac:'audio',flac:'audio',opus:'audio'};
for(const a of all('a[href]')){try{if(fulls.has(abs(a.href)))continue;const p=new URL(a.href,document.baseURI).pathname.toLowerCase();const m=p.match(/\.([a-z0-9]{2,5})$/);if(m&&ext[m[1]]&&!/^javascript:/i.test(a.getAttribute('href')))add(ext[m[1]],a.href,{label:(a.innerText||a.getAttribute('aria-label')||'').trim().slice(0,80),link:true})}catch(e){}}
for(const m of all('meta[property],meta[name]')){const n=(m.getAttribute('property')||m.getAttribute('name')||'').toLowerCase();const c=m.getAttribute('content');
  if(['og:image','og:image:url','twitter:image','twitter:image:src'].includes(n))add('image',c,{alt:'share picture ('+n+')',meta:true});
  else if(['og:video','og:video:url','og:video:secure_url'].includes(n))add('video',c,{label:'share video ('+n+')',meta:true});
  else if(['og:audio','og:audio:url'].includes(n))add('audio',c,{label:'share sound ('+n+')',meta:true});}
let n=0;for(const e of all('*')){if(++n>4000)break;if(e.tagName==='IMG'||e.tagName==='HTML'||e.tagName==='BODY')continue;
  const bg=getComputedStyle(e).backgroundImage;if(!bg||bg==='none'||bg.indexOf('url(')<0)continue;const [sw,sh]=box(e);if(sw<40||sh<40)continue;
  const re=/url\(["']?([^"')]+)["']?\)/g;let m;while((m=re.exec(bg)))add('image',m[1],{alt:'background of a '+e.tagName.toLowerCase(),sw,sh,css:true});}
return out})()"#;

const MAX_LIST: usize = 40;
const DEFAULT_MAX_MB: f64 = 25.0;

pub struct Item {
    pub kind: String,
    pub url: String,
    note: Value,
}

fn secs(s: i64) -> String {
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn short(u: &str, n: usize) -> String {
    if u.starts_with("data:") {
        let head: String = u.chars().take(40).collect();
        return format!("{}… ({} chars)", head.split(',').next().unwrap_or("data:"), u.len());
    }
    if u.chars().count() <= n { u.to_string() } else { format!("{}…", u.chars().take(n).collect::<String>()) }
}

fn is_manifest(u: &str) -> bool {
    let p = u.split(['?', '#']).next().unwrap_or(u).to_ascii_lowercase();
    p.ends_with(".m3u8") || p.ends_with(".mpd")
}

impl Item {
    fn line(&self, n: usize) -> String {
        let nu = |k: &str| self.note[k].as_i64().unwrap_or(0);
        let txt = |k: &str| self.note[k].as_str().unwrap_or("").trim().to_string();
        let mut s = format!("#{n} {}", self.kind);
        match self.kind.as_str() {
            "image" => {
                let (w, h, sw, sh) = (nu("w"), nu("h"), nu("sw"), nu("sh"));
                if w > 0 && h > 0 {
                    s += &format!(" {w}x{h}");
                    if sw > 0 && (sw != w || sh != h) {
                        s += &format!(" (shown {sw}x{sh})");
                    }
                } else if sw > 0 && self.note["css"].as_bool() == Some(true) {
                    s += &format!(" shown {sw}x{sh}");
                }
                // (an image that was not loaded has no size of its own, and the box of its alt text says nothing)
            }
            "video" | "audio" => {
                if let Some(d) = self.note["dur"].as_i64() {
                    s += &format!(" {}", secs(d));
                }
                if nu("sw") > 0 && self.kind == "video" {
                    s += &format!(" {}x{}", nu("sw"), nu("sh"));
                }
            }
            _ => {}
        }
        let alt = if self.kind == "image" { txt("alt") } else { txt("label") };
        if !alt.is_empty() {
            s += &format!(" {:?}", alt.chars().take(80).collect::<String>());
        }
        if self.note["hidden"].as_bool() == Some(true) {
            s += " [not shown]";
        }
        if self.url.starts_with("blob:") {
            s += " blob: a stream the page builds itself, no address to fetch";
        } else if self.note["none"].as_bool() == Some(true) {
            s += " no address (the page has not set a source yet)";
        } else {
            s += &format!(" {}", short(&self.url, 220));
            if is_manifest(&self.url) {
                s += " [stream playlist: the pieces are not fetched]";
            }
            if let Some(f) = self.large() {
                s += &format!("\n    large: {}", short(f, 220));
            }
        }
        s
    }

    /// The bigger picture behind a thumbnail, when the page names one.
    fn large(&self) -> Option<&str> {
        self.note["full"].as_str().filter(|f| !f.is_empty())
    }

    fn saveable(&self) -> bool {
        !self.url.is_empty() && !self.url.starts_with("blob:") && !is_manifest(&self.url)
    }
}

/// "1,3-5" -> [1,3,4,5]
fn picks(spec: &str, max: usize) -> Result<Vec<usize>> {
    let mut out = Vec::new();
    for part in spec.split([',', ' ']).filter(|p| !p.is_empty()) {
        let nums: Vec<&str> = part.trim_start_matches('#').split('-').collect();
        let (a, b) = match nums.as_slice() {
            [a] => (a.parse::<usize>(), a.parse::<usize>()),
            [a, b] => (a.parse::<usize>(), b.parse::<usize>()),
            _ => bail!("pick is a list of numbers like 1,3-5, got {spec:?}"),
        };
        let (Ok(a), Ok(b)) = (a, b) else { bail!("pick is a list of numbers like 1,3-5, got {spec:?}") };
        if a == 0 || b < a || b > max {
            bail!("pick {part:?} is outside the list (1 to {max})");
        }
        out.extend(a..=b);
    }
    out.dedup();
    Ok(out)
}

fn ext_of(url: &str, mime: &str) -> &'static str {
    let m = mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match m.as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/avif" => "avif",
        "image/svg+xml" => "svg",
        "image/bmp" => "bmp",
        "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        "audio/mpeg" => "mp3",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/ogg" => "ogg",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/aac" => "aac",
        "audio/flac" => "flac",
        "text/vtt" => "vtt",
        _ => {
            let p = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
            const KNOWN: [&str; 21] = ["png", "jpg", "gif", "webp", "avif", "svg", "bmp", "ico", "mp4", "webm", "mov", "m4v", "mp3", "wav", "ogg", "m4a", "aac", "flac", "opus", "vtt", "srt"];
            if p.ends_with(".jpeg") {
                return "jpg";
            }
            KNOWN.iter().find(|e| p.ends_with(&format!(".{e}"))).copied().unwrap_or("bin")
        }
    }
}

/// A folder name that may be written to: relative, inside the folder aib runs in, nothing hidden.
fn save_dir(p: &str) -> Result<std::path::PathBuf> {
    let path = std::path::Path::new(p);
    let plain = path.components().all(|c| matches!(c, std::path::Component::Normal(n) if !n.to_string_lossy().starts_with('.')));
    if p.trim().is_empty() || path.is_absolute() || !plain {
        bail!("save_to must be a relative folder inside the current folder (like downloads/shop), got {p:?}");
    }
    Ok(path.to_path_buf())
}

fn file_name(n: usize, item: &Item, url: &str, ext: &str) -> String {
    let u = url.split(['?', '#']).next().unwrap_or("");
    let stem = u.rsplit('/').next().unwrap_or("").rsplit_once('.').map_or(u.rsplit('/').next().unwrap_or(""), |(s, _)| s);
    let clean: String = stem.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(40).collect();
    let clean = if clean.is_empty() || url.starts_with("data:") { if url.starts_with("data:") { "inline".to_string() } else { item.kind.clone() } } else { clean };
    format!("{n:02}-{clean}.{ext}")
}

impl Session {
    /// The media of the page as it is now, filtered; each item keeps its number in this list.
    pub async fn media_list(&self, kind: &str, contains: &str) -> Result<(Vec<Item>, usize)> {
        let v = self.eval(LIST_JS).await?;
        let arr = v.as_array().cloned().unwrap_or_default();
        let want = contains.to_lowercase();
        let mut tiny = 0;
        let mut items = Vec::new();
        for o in arr {
            let it = Item { kind: o["kind"].as_str().unwrap_or("").to_string(), url: o["url"].as_str().unwrap_or("").to_string(), note: o.clone() };
            if kind != "all" && it.kind != kind {
                continue;
            }
            // 1x1 tracking pixels and spacers are not pictures anyone wants
            let sized = |k: &str| it.note[k].as_i64().unwrap_or(0);
            if it.kind == "image" && it.note["css"].as_bool() != Some(true) && ((sized("w") > 0 && sized("w") <= 3 && sized("h") <= 3) || (sized("w") == 0 && sized("sw") > 0 && sized("sw") <= 3 && sized("sh") <= 3)) {
                tiny += 1;
                continue;
            }
            if !want.is_empty() && !format!("{} {} {}", it.url, it.note["alt"].as_str().unwrap_or(""), it.note["label"].as_str().unwrap_or("")).to_lowercase().contains(&want) {
                continue;
            }
            items.push(it);
        }
        Ok((items, tiny))
    }

    /// Fetch one address the way the page's own tab would (its cookies, its referrer), up to `cap` bytes.
    async fn fetch_media(&self, url: &str, cap: usize) -> Result<(Vec<u8>, String)> {
        if let Some(rest) = url.strip_prefix("data:") {
            let (head, body) = rest.split_once(',').ok_or_else(|| anyhow!("malformed data: address"))?;
            let mime = head.split(';').next().unwrap_or("").to_string();
            let bytes = if head.contains(";base64") {
                base64::engine::general_purpose::STANDARD.decode(body.trim()).map_err(|e| anyhow!("data: address is not valid base64: {e}"))?
            } else {
                let mut out = Vec::new();
                let b = body.as_bytes();
                let mut i = 0;
                while i < b.len() {
                    if b[i] == b'%' && i + 2 < b.len() {
                        if let Ok(v) = u8::from_str_radix(&String::from_utf8_lossy(&b[i + 1..i + 3]), 16) {
                            out.push(v);
                            i += 3;
                            continue;
                        }
                    }
                    out.push(b[i]);
                    i += 1;
                }
                out
            };
            if bytes.len() > cap {
                bail!("{} bytes, over the limit", bytes.len());
            }
            return Ok((bytes, mime));
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            bail!("only http, https and data addresses can be saved");
        }
        let ft = self.cdp().send("Page.getFrameTree", json!({}), self.s()).await?;
        let ft: Value = serde_json::from_str(ft.get())?;
        let frame = ft["frameTree"]["frame"]["id"].as_str().ok_or_else(|| anyhow!("no frame"))?.to_string();
        let r = self
            .cdp()
            .send("Network.loadNetworkResource", json!({"frameId": frame, "url": url, "options": {"disableCache": false, "includeCredentials": true}}), self.s())
            .await?;
        let r: Value = serde_json::from_str(r.get())?;
        let res = &r["resource"];
        if res["success"].as_bool() != Some(true) {
            let code = res["httpStatusCode"].as_i64().unwrap_or(0);
            let why = res["netErrorName"].as_str().unwrap_or("");
            let status = if code > 0 { format!("HTTP {code}") } else { why.to_string() };
            if let Some(h) = res["stream"].as_str() {
                let _ = self.cdp().send("IO.close", json!({"handle": h}), self.s()).await;
            }
            bail!("{}", if status.is_empty() { "the browser could not fetch it".to_string() } else { status });
        }
        let handle = res["stream"].as_str().ok_or_else(|| anyhow!("no data came back"))?.to_string();
        let mime = res["headers"].as_object().and_then(|h| h.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).and_then(|(_, v)| v.as_str())).unwrap_or("").to_string();
        let mut bytes: Vec<u8> = Vec::new();
        let mut over = false;
        loop {
            let c = self.cdp().send("IO.read", json!({"handle": handle, "size": 1_048_576}), self.s()).await?;
            let c: Value = serde_json::from_str(c.get())?;
            let data = c["data"].as_str().unwrap_or("");
            if c["base64Encoded"].as_bool() == Some(true) {
                bytes.extend(base64::engine::general_purpose::STANDARD.decode(data).unwrap_or_default());
            } else {
                bytes.extend(data.as_bytes());
            }
            if bytes.len() > cap {
                over = true;
                break;
            }
            if c["eof"].as_bool() == Some(true) {
                break;
            }
        }
        let _ = self.cdp().send("IO.close", json!({"handle": handle}), self.s()).await;
        if over {
            bail!("larger than the limit ({} MB): raise max_mb, or it is a long video", cap / 1_048_576);
        }
        Ok((bytes, mime))
    }

    /// List the media of the page (kind: image, video, audio, track or all) or, with `save_to`,
    /// write the chosen items into that folder.
    pub async fn media(&self, args: &Value) -> Result<String> {
        let kind = args["kind"].as_str().unwrap_or("all");
        if !matches!(kind, "all" | "image" | "video" | "audio" | "track") {
            bail!("kind must be all, image, video, audio or track, got {kind:?}");
        }
        let contains = args["contains"].as_str().unwrap_or("");
        let limit = args["limit"].as_u64().map_or(MAX_LIST, |l| (l as usize).clamp(1, 200));
        let (items, tiny) = self.media_list(kind, contains).await?;
        let page_url = self.current_url().await.unwrap_or_default();
        let head = format!("{page_url}\n");
        let tiny_note = if tiny > 0 { format!("\n({tiny} tracking pixel{} of 1-3 px left out)", if tiny == 1 { "" } else { "s" }) } else { String::new() };
        let save_to = args["save_to"].as_str().map(str::trim).filter(|s| !s.is_empty());
        let Some(dir) = save_to else {
            if items.is_empty() {
                return Ok(format!("{head}no {} found on this page{tiny_note}", if kind == "all" { "pictures, videos or sounds" } else { kind }));
            }
            let mut out = format!("{head}{} item{} (save_to=<folder> writes them; pick=\"1,3-5\" chooses):\n", items.len(), if items.len() == 1 { "" } else { "s" });
            for (i, it) in items.iter().take(limit).enumerate() {
                out += &it.line(i + 1);
                out.push('\n');
            }
            if items.len() > limit {
                out += &format!("(+{} more: narrow with kind or contains, or raise limit)\n", items.len() - limit);
            }
            out += tiny_note.trim_start_matches('\n');
            return Ok(out.trim_end().to_string());
        };
        let dir = save_dir(dir)?;
        let want_large = match args["size"].as_str().unwrap_or("large") {
            "large" => true,
            "shown" => false,
            other => bail!("size must be large or shown, got {other:?}"),
        };
        let max_mb = args["max_mb"].as_f64().filter(|m| *m > 0.0).unwrap_or(DEFAULT_MAX_MB).min(500.0);
        let cap = (max_mb * 1_048_576.0) as usize;
        let chosen: Vec<usize> = match args["pick"].as_str().map(str::trim).filter(|p| !p.is_empty() && *p != "all") {
            Some(p) => picks(p, items.len())?,
            None => (1..=items.len().min(limit)).collect(),
        };
        if items.is_empty() {
            return Ok(format!("{head}nothing to save: no {} found on this page", if kind == "all" { "pictures, videos or sounds" } else { kind }));
        }
        std::fs::create_dir_all(&dir).map_err(|e| anyhow!("cannot create {}: {e}", dir.display()))?;
        let mut lines = Vec::new();
        let (mut ok, mut failed, mut total) = (0, 0, 0usize);
        for n in chosen {
            let it = &items[n - 1];
            if !it.saveable() {
                lines.push(format!("#{n} {} skipped: {}", it.kind, if it.url.starts_with("blob:") { "a blob: stream has no address to fetch" } else if is_manifest(&it.url) { "a stream playlist, not a single file" } else { "no address" }));
                failed += 1;
                continue;
            }
            // the big picture when the page names one (size=large, the default); if that cannot be
            // fetched, the picture as shown
            let (mut used, mut fell_back) = (it.url.as_str(), false);
            let mut got = None;
            if want_large {
                if let Some(f) = it.large() {
                    match self.fetch_media(f, cap).await {
                        Ok(r) => {
                            used = f;
                            got = Some(Ok(r));
                        }
                        Err(_) => fell_back = true,
                    }
                }
            }
            let got = match got {
                Some(r) => r,
                None => self.fetch_media(&it.url, cap).await,
            };
            match got {
                Ok((bytes, mime)) => {
                    let name = file_name(n, it, used, ext_of(used, &mime));
                    let path = dir.join(&name);
                    match std::fs::write(&path, &bytes) {
                        Ok(()) => {
                            ok += 1;
                            total += bytes.len();
                            let which = if used != it.url { ", the large one" } else if fell_back { ", the large one could not be fetched: this is the picture as shown" } else { "" };
                            lines.push(format!("#{n} {} saved: {} ({} KB{}{})", it.kind, path.display(), (bytes.len() + 1023) / 1024, if mime.is_empty() { String::new() } else { format!(", {}", mime.split(';').next().unwrap_or("")) }, which));
                        }
                        Err(e) => {
                            failed += 1;
                            lines.push(format!("#{n} {} not saved: cannot write {}: {e}", it.kind, path.display()));
                        }
                    }
                }
                Err(e) => {
                    failed += 1;
                    lines.push(format!("#{n} {} not saved: {e} ({})", it.kind, short(&it.url, 90)));
                }
            }
        }
        Ok(format!("{head}saved {ok} file{} ({} KB) into {}{}\n{}", if ok == 1 { "" } else { "s" }, (total + 1023) / 1024, dir.display(), if failed > 0 { format!(", {failed} not saved") } else { String::new() }, lines.join("\n")))
    }
}
