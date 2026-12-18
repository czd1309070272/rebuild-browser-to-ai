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

const IMG_EXTS: [&str; 7] = ["jpg", "jpeg", "png", "webp", "gif", "avif", "bmp"];
const SIZE_KEYS: [&str; 12] = ["w", "h", "width", "height", "size", "sz", "resize", "thumb", "thumbnail", "maxwidth", "maxheight", "dpr"];

/// "name_200x200" -> "name", "name-150x150" -> "name", "name.jpg_220x220q90" -> "name.jpg"
/// (a trailing size, with an optional quality, after `_`, `-` or `.`).
fn strip_dims(stem: &str) -> Option<&str> {
    let b = stem.as_bytes();
    let mut i = b.len();
    let mut j = i;
    while j > 0 && b[j - 1].is_ascii_digit() {
        j -= 1;
    }
    if j > 0 && j < i && b[j - 1] == b'q' {
        i = j - 1; // a quality like q90
    }
    let mut k = i;
    while k > 0 && b[k - 1].is_ascii_digit() {
        k -= 1; // the height (may be missing: "_200x")
    }
    if k == 0 || b[k - 1] != b'x' {
        return None;
    }
    let x = k - 1;
    let mut w = x;
    while w > 0 && b[w - 1].is_ascii_digit() {
        w -= 1;
    }
    if x - w < 2 || w == 0 || !matches!(b[w - 1], b'_' | b'-' | b'.') {
        return None;
    }
    Some(&stem[..w - 1])
}

/// Other addresses the same picture may have at a larger size, from the ways shops write the size
/// into the address. Only guesses: the caller fetches them and keeps one only if it is really bigger.
pub fn upgrades(url: &str) -> Vec<String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return vec![];
    }
    let no_frag = url.split('#').next().unwrap_or(url);
    let (base, query) = match no_frag.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (no_frag, None),
    };
    // the query without the parameters that ask for a size or a resizing service
    let mut changed = false;
    let kept: Vec<&str> = query
        .map(|q| q.split('&').filter(|kv| !kv.is_empty()).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|kv| {
            let k = kv.split('=').next().unwrap_or("").to_ascii_lowercase();
            let drop = SIZE_KEYS.contains(&k.as_str()) || k.starts_with("x-oss-process") || k.starts_with("imageview") || k.starts_with("imagemogr") || k.starts_with("x-amz-process");
            changed |= drop;
            !drop
        })
        .collect();
    let q_clean = kept.join("&");
    let with_query = |b: &str, q: &str| if q.is_empty() { b.to_string() } else { format!("{b}?{q}") };
    let mut out: Vec<String> = Vec::new();
    if changed {
        out.push(with_query(base, &q_clean));
    }
    let q_for_path = if changed { q_clean.clone() } else { query.unwrap_or("").to_string() };
    for v in path_variants(base) {
        out.push(with_query(&v, &q_for_path));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|u| u != url && seen.insert(u.clone()));
    out.truncate(4);
    out
}

fn path_variants(base: &str) -> Vec<String> {
    let mut out = Vec::new();
    let b = base.strip_suffix("_.webp").unwrap_or(base); // Taobao: "...jpg_220x220q90.jpg_.webp"
    let lower = b.to_ascii_lowercase();
    let ext = IMG_EXTS.iter().find(|e| lower.ends_with(&format!(".{e}")));
    let (stem, ext_s) = match ext {
        Some(e) => (&b[..b.len() - e.len() - 1], &b[b.len() - e.len() - 1..]),
        None => (b, ""),
    };
    // Amazon: "71abc._AC_UL320_.jpg" -> "71abc.jpg"
    if stem.ends_with('_') {
        if let Some(i) = stem.rfind("._") {
            if i + 2 < stem.len() {
                out.push(format!("{}{}", &stem[..i], ext_s));
            }
        }
    }
    // Shopify, WordPress, Taobao: a size after the name
    if let Some(s) = strip_dims(stem) {
        let has_ext = IMG_EXTS.iter().any(|e| s.to_ascii_lowercase().ends_with(&format!(".{e}")));
        out.push(if has_ext { s.to_string() } else { format!("{s}{ext_s}") });
    }
    // a size word after the name
    for w in ["_thumbnail", "_thumb", "_small", "_medium", "_large", "_grande", "_compact", "_pico", "_icon", "_mini", "-thumbnail", "-thumb", "-small"] {
        if let Some(s) = stem.strip_suffix(w) {
            out.push(format!("{s}{ext_s}"));
            break;
        }
    }
    // JD: ".../n7/s200x200_jfs/t1/..." -> ".../n0/jfs/t1/..."
    let segs: Vec<&str> = b.split('/').collect();
    for i in 0..segs.len().saturating_sub(1) {
        let (a, nx) = (segs[i], segs[i + 1]);
        if a.len() == 2 && a.starts_with('n') && a.as_bytes()[1].is_ascii_digit() && nx.starts_with('s') && nx.ends_with("_jfs") && nx.contains('x') {
            let mut v: Vec<&str> = segs.clone();
            v[i] = "n0";
            v[i + 1] = "jfs";
            out.push(v.join("/"));
            break;
        }
    }
    // Cloudinary and the like: ".../upload/w_200,h_200,c_fill/..." -> ".../upload/..."
    if let Some(u) = segs.iter().position(|s| *s == "upload") {
        let sizing = |s: &str| !s.is_empty() && s.split(',').all(|t| ["w_", "h_", "c_", "q_", "f_", "ar_", "g_", "dpr_"].iter().any(|p| t.starts_with(p))) && (s.contains("w_") || s.contains("h_"));
        if segs.get(u + 1).is_some_and(|s| sizing(s)) {
            let mut v: Vec<&str> = segs.clone();
            v.remove(u + 1);
            out.push(v.join("/"));
        }
    }
    out
}

/// Width and height of a picture file, when the header says (PNG, GIF, JPEG, WebP).
pub fn dims(b: &[u8]) -> Option<(u32, u32)> {
    let be32 = |i: usize| b.get(i..i + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]));
    let le16 = |i: usize| b.get(i..i + 2).map(|s| u16::from_le_bytes([s[0], s[1]]) as u32);
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some((be32(16)?, be32(20)?));
    }
    if b.starts_with(b"GIF8") {
        return Some((le16(6)?, le16(8)?));
    }
    if b.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xFF {
                i += 1;
                continue;
            }
            let m = b[i + 1];
            if m == 0xFF {
                i += 1;
                continue;
            }
            if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
                let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
                let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
                return Some((w, h));
            }
            if m == 0x01 || (0xD0..=0xD8).contains(&m) {
                i += 2;
                continue;
            }
            i += 2 + u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        }
        return None;
    }
    if b.len() >= 30 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        return match &b[12..16] {
            b"VP8 " => Some((le16(26)? & 0x3fff, le16(28)? & 0x3fff)),
            b"VP8L" => {
                let (b1, b2, b3, b4) = (b[21] as u32, b[22] as u32, b[23] as u32, b[24] as u32);
                Some((1 + (b1 | ((b2 & 0x3f) << 8)), 1 + ((b2 >> 6) | (b3 << 2) | ((b4 & 0xf) << 10))))
            }
            b"VP8X" => Some((1 + (b[24] as u32 | (b[25] as u32) << 8 | (b[26] as u32) << 16), 1 + (b[27] as u32 | (b[28] as u32) << 8 | (b[29] as u32) << 16))),
            _ => None,
        };
    }
    None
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

    pub(crate) async fn visible_image_bytes(&self, label: &str) -> Result<Vec<u8>> {
        let (items, _) = self.media_list("image", label).await?;
        let label = label.to_lowercase();
        let mut matches = items.iter().filter(|item| {
            item.note["hidden"] == false
                && item.note["alt"].as_str().is_some_and(|alt| alt.trim().to_lowercase() == label)
        });
        let item = matches.next().context("no visible image matches that label")?;
        if matches.next().is_some() {
            bail!("more than one visible image matches that label");
        }
        let (bytes, _) = self.fetch_media(&item.url, 1024 * 1024).await?;
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") || (bytes.starts_with(b"\xff\xd8") && bytes.ends_with(b"\xff\xd9")) {
            return Ok(bytes);
        }
        bail!("expected a PNG or JPEG image")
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

    /// Of the addresses `upgrades` guesses for `url`, the one whose picture is really bigger than the
    /// one already fetched (`first`): by width x height when both files say, else by size in bytes.
    /// (bytes, mime, address, "WxH" of the listed one, "WxH" of this one)
    async fn bigger_variant(&self, url: &str, first: &[u8], cap: usize) -> Option<(Vec<u8>, String, String, String, String)> {
        let base = dims(first);
        let mut best: Option<(Vec<u8>, String, String, Option<(u32, u32)>)> = None;
        for cand in upgrades(url) {
            let Ok((b, m)) = self.fetch_media(&cand, cap).await else { continue };
            if !m.is_empty() && !m.to_ascii_lowercase().starts_with("image/") {
                continue; // an error page or something else answered
            }
            let d = dims(&b);
            let (cur_len, cur_dims) = best.as_ref().map_or((first.len(), base), |(bb, _, _, dd)| (bb.len(), *dd));
            let bigger = match (d, cur_dims) {
                (Some((w, h)), Some((cw, ch))) => (w as u64 * h as u64) > (cw as u64 * ch as u64),
                _ => b.len() > cur_len,
            };
            if bigger {
                best = Some((b, m, cand, d));
            }
        }
        let show = |d: Option<(u32, u32)>, len: usize| d.map_or(format!("{} KB", (len + 1023) / 1024), |(w, h)| format!("{w}x{h}"));
        best.map(|(b, m, u, d)| {
            let to = show(d, b.len());
            (b, m, u, show(base, first.len()), to)
        })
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
            let mut used = it.url.clone();
            let mut note = String::new();
            let mut got: Option<Result<(Vec<u8>, String)>> = None;
            if want_large {
                if let Some(f) = it.large() {
                    match self.fetch_media(f, cap).await {
                        Ok(r) => {
                            used = f.to_string();
                            got = Some(Ok(r));
                            note = ", the large one".into();
                        }
                        Err(_) => note = ", the large one could not be fetched: this is the picture as shown".into(),
                    }
                }
            }
            let mut got = match got {
                Some(r) => r,
                None => self.fetch_media(&it.url, cap).await,
            };
            // A thumbnail whose address carries its size (_200x200, ?w=200, ._AC_UL320_): try the same
            // address without it and keep that only if the picture is really bigger.
            if want_large && used == it.url && it.kind == "image" && note.is_empty() {
                let better = match &got {
                    Ok((b0, _)) => self.bigger_variant(&it.url, b0, cap).await,
                    Err(_) => None,
                };
                if let Some((b, m, u, from, to)) = better {
                    note = format!(", bigger version of the listed address ({from} -> {to})");
                    used = u;
                    got = Ok((b, m));
                }
            }
            match got {
                Ok((bytes, mime)) => {
                    let used = used.as_str();
                    let name = file_name(n, it, used, ext_of(used, &mime));
                    let path = dir.join(&name);
                    match std::fs::write(&path, &bytes) {
                        Ok(()) => {
                            ok += 1;
                            total += bytes.len();
                            lines.push(format!("#{n} {} saved: {} ({} KB{}{})", it.kind, path.display(), (bytes.len() + 1023) / 1024, if mime.is_empty() { String::new() } else { format!(", {}", mime.split(';').next().unwrap_or("")) }, note));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn has(u: &str, want: &str) {
        let got = upgrades(u);
        assert!(got.iter().any(|g| g == want), "{u}: wanted {want}, got {got:?}");
    }

    #[test]
    fn sizes_in_addresses() {
        has("https://cdn.shop.com/p/abc_200x200.jpg", "https://cdn.shop.com/p/abc.jpg"); // Shopify
        has("https://cdn.shop.com/p/abc_200x.jpg?v=3", "https://cdn.shop.com/p/abc.jpg?v=3");
        has("https://blog.com/wp-content/u/photo-150x150.png", "https://blog.com/wp-content/u/photo.png"); // WordPress
        has("https://gd1.alicdn.com/imgextra/i1/1/x.jpg_220x220q90.jpg_.webp", "https://gd1.alicdn.com/imgextra/i1/1/x.jpg"); // Taobao
        has("https://m.media-amazon.com/images/I/71abc._AC_UL320_.jpg", "https://m.media-amazon.com/images/I/71abc.jpg"); // Amazon
        has("https://img10.360buyimg.com/n7/s200x200_jfs/t1/1/2/abc.jpg", "https://img10.360buyimg.com/n0/jfs/t1/1/2/abc.jpg"); // JD
        has("https://res.cloudinary.com/x/image/upload/w_200,h_200,c_fill/v1/pic.jpg", "https://res.cloudinary.com/x/image/upload/v1/pic.jpg");
        has("https://img.example.com/a.png?w=100&sig=ab", "https://img.example.com/a.png?sig=ab"); // size parameter, signature kept
        has("https://img.example.com/a.png?x-oss-process=image/resize,w_100", "https://img.example.com/a.png");
        has("https://img.example.com/p/name_thumb.jpg", "https://img.example.com/p/name.jpg");
        // nothing to guess from: no candidates, and never for data: / relative addresses
        assert!(upgrades("https://example.com/photos/sunset.jpg").is_empty());
        assert!(upgrades("https://example.com/a/hoodie-3x4.jpg").is_empty());
        assert!(upgrades("data:image/png;base64,AAAA").is_empty());
        // the original is never its own candidate, and there are at most four
        assert!(upgrades("https://c.com/a_200x200.jpg").iter().all(|u| u != "https://c.com/a_200x200.jpg"));
        assert!(upgrades("https://c.com/a_200x200_thumb.jpg?w=1&h=2").len() <= 4);
    }

    #[test]
    fn sizes_of_files() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 0, 2, 88, 0, 0, 1, 144]);
        assert_eq!(dims(&png), Some((600, 400)));
        assert_eq!(dims(b"GIF89a\x14\x00\x0a\x00rest"), Some((20, 10)));
        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0, 0xFF, 0xC0, 0, 17, 8, 0, 60, 0, 90, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(dims(&jpeg), Some((90, 60)));
        assert_eq!(dims(b"not a picture at all, just text"), None);
    }
}
