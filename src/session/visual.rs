//! Dev mode `visual_diff`: compare the page with a saved picture and report only what changed (how
//! much, and where), never the pictures themselves. The pixel work is done by the browser (decode,
//! compare, mark), so aib needs no image library.

use super::*;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use std::path::{Path, PathBuf};

/// (baseline png, now png, per-channel tolerance, device pixel ratio) -> where they differ.
const COMPARE_JS: &str = r#"(async (a,b,thr,dpr)=>{
  const bmp=async s=>createImageBitmap(new Blob([Uint8Array.from(atob(s),c=>c.charCodeAt(0))],{type:'image/png'}));
  const [A,B]=await Promise.all([bmp(a),bmp(b)]);
  if(A.width!==B.width||A.height!==B.height) return {size:[A.width,A.height,B.width,B.height]};
  const w=A.width,h=A.height;
  const px=bm=>{const c=new OffscreenCanvas(w,h),x=c.getContext('2d',{willReadFrequently:true});x.drawImage(bm,0,0);return x.getImageData(0,0,w,h).data;};
  const da=px(A), db=px(B);
  const cell=16, cw=Math.ceil(w/cell), ch=Math.ceil(h/cell), grid=new Uint32Array(cw*ch);
  const mark=new Uint8Array(w*h);
  let diff=0;
  for(let y=0;y<h;y++) for(let x=0;x<w;x++){
    const i=(y*w+x)*4;
    const d=Math.max(Math.abs(da[i]-db[i]),Math.abs(da[i+1]-db[i+1]),Math.abs(da[i+2]-db[i+2]),Math.abs(da[i+3]-db[i+3]));
    if(d>thr){ diff++; grid[Math.floor(y/cell)*cw+Math.floor(x/cell)]++; mark[y*w+x]=1; }
  }
  // changed cells next to each other are one region
  const seen=new Uint8Array(cw*ch), regions=[];
  for(let s=0;s<grid.length;s++){
    if(!grid[s]||seen[s]) continue;
    let x0=cw,y0=ch,x1=-1,y1=-1,n=0; const st=[s]; seen[s]=1;
    while(st.length){ const c=st.pop(), cx=c%cw, cy=(c-cx)/cw; n+=grid[c];
      x0=Math.min(x0,cx);y0=Math.min(y0,cy);x1=Math.max(x1,cx);y1=Math.max(y1,cy);
      for(let dy=-1;dy<=1;dy++) for(let dx=-1;dx<=1;dx++){ const nx=cx+dx, ny=cy+dy;
        if(nx<0||ny<0||nx>=cw||ny>=ch) continue; const k=ny*cw+nx; if(grid[k]&&!seen[k]){seen[k]=1;st.push(k);} } }
    regions.push({x:x0*cell,y:y0*cell,w:Math.min(w,(x1+1)*cell)-x0*cell,h:Math.min(h,(y1+1)*cell)-y0*cell,px:n});
  }
  regions.sort((p,q)=>q.px-p.px);
  let png=null;
  if(diff){
    const c=new OffscreenCanvas(w,h), x=c.getContext('2d'); x.globalAlpha=0.35; x.drawImage(B,0,0); x.globalAlpha=1;
    const im=x.getImageData(0,0,w,h), o=im.data;
    for(let i=0;i<mark.length;i++) if(mark[i]){ o[i*4]=255;o[i*4+1]=0;o[i*4+2]=60;o[i*4+3]=255; }
    x.putImageData(im,0,0);
    const buf=new Uint8Array(await (await c.convertToBlob({type:'image/png'})).arrayBuffer());
    let s=''; for(let i=0;i<buf.length;i+=0x8000) s+=String.fromCharCode.apply(null,buf.subarray(i,i+0x8000));
    png=btoa(s);
  }
  return {w,h,diff,regions:regions.slice(0,8),count:regions.length,png};
})"#;

fn dir() -> PathBuf {
    std::env::var("AIB_BASELINE_DIR").ok().filter(|d| !d.trim().is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("aib-baselines"))
}

/// A baseline name is a file name: letters, digits, `.`, `_`, `-`; nothing that walks out of the folder.
pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) && !n.contains("..")
}

/// Width and height of a PNG, read from its header.
pub fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 || &b[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    Some((u32::from_be_bytes(b[16..20].try_into().ok()?), u32::from_be_bytes(b[20..24].try_into().ok()?)))
}

fn shown(p: &Path) -> String {
    std::env::current_dir().ok().and_then(|c| p.strip_prefix(&c).ok().map(|r| r.display().to_string())).unwrap_or_else(|| p.display().to_string())
}

impl Session {
    async fn png(&mut self, full_page: bool) -> Result<(Vec<u8>, f64)> {
        self.wait_idle().await;
        let dpr = self.eval("devicePixelRatio").await.ok().and_then(|v| v.as_f64()).unwrap_or(1.0);
        let mut params = json!({"format": "png"});
        if full_page {
            let m = self.call_json("Page.getLayoutMetrics", json!({})).await?;
            let (w, h) = (m["cssContentSize"]["width"].as_f64().unwrap_or(0.0), m["cssContentSize"]["height"].as_f64().unwrap_or(0.0));
            if w > 0.0 && h > 0.0 {
                // (a very long page would make a huge picture)
                params = json!({"format": "png", "captureBeyondViewport": true, "clip": {"x": 0, "y": 0, "width": w, "height": h.min(16000.0), "scale": 1}});
            }
        }
        let r = self.call_json("Page.captureScreenshot", params).await?;
        let b = B64.decode(r["data"].as_str().unwrap_or("")).map_err(|e| anyhow!("the picture could not be read: {e}"))?;
        Ok((b, dpr))
    }

    /// Save the page as the baseline `name`, or compare it with the one saved earlier.
    pub async fn dev_visual(&mut self, name: &str, save: bool, full_page: bool, threshold: u32, max_percent: f64) -> Result<String> {
        if !valid_name(name) {
            bail!("name must be a file name of letters, digits, '.', '_' and '-' (like home-desktop), got {name:?}");
        }
        let d = dir();
        let base = d.join(format!("{name}.png"));
        let diffp = d.join(format!("{name}.diff.png"));
        let (now, dpr) = self.png(full_page).await?;
        let (nw, nh) = png_size(&now).unwrap_or((0, 0));
        if save {
            let existed = base.exists();
            std::fs::create_dir_all(&d).map_err(|e| anyhow!("cannot create {}: {e}", d.display()))?;
            std::fs::write(&base, &now).map_err(|e| anyhow!("cannot write {}: {e}", base.display()))?;
            let _ = std::fs::remove_file(&diffp);
            return Ok(format!(
                "SAVED baseline {name}: {nw}x{nh} px ({}x{} CSS px at {dpr}x{}) in {}{}",
                (nw as f64 / dpr).round(),
                (nh as f64 / dpr).round(),
                if full_page { ", whole page" } else { "" },
                shown(&base),
                if existed { " (replaced the earlier one)" } else { "" }
            ));
        }
        let old = std::fs::read(&base).map_err(|_| anyhow!("no baseline {name:?} in {}: call visual_diff with action=save first, on a page you have checked is right", shown(&d)))?;
        let (ow, oh) = png_size(&old).ok_or_else(|| anyhow!("{} is not a PNG", shown(&base)))?;
        if (ow, oh) != (nw, nh) {
            return Ok(format!(
                "DIFF visual {name}: the size is different, so nothing was compared: baseline {ow}x{oh} px, now {nw}x{nh} px. Use the same viewport (emulate) and the same full_page setting, or save a new baseline."
            ));
        }
        let expr = format!("({COMPARE_JS})({}, {}, {threshold}, {dpr})", json!(B64.encode(&old)), json!(B64.encode(&now)));
        let r = self.call_json("Runtime.evaluate", json!({"expression": expr, "awaitPromise": true, "returnByValue": true})).await?;
        if r.get("exceptionDetails").is_some() {
            bail!("the pictures could not be compared: {}", r["exceptionDetails"]["exception"]["description"].as_str().unwrap_or("script error"));
        }
        let v = &r["result"]["value"];
        let total = (nw as u64) * (nh as u64);
        let diff = v["diff"].as_u64().unwrap_or(0);
        let pct = if total > 0 { diff as f64 * 100.0 / total as f64 } else { 0.0 };
        if pct <= max_percent {
            let _ = std::fs::remove_file(&diffp);
            return Ok(if diff == 0 {
                format!("PASS visual {name}: identical to the baseline ({nw}x{nh} px, tolerance {threshold})")
            } else {
                format!("PASS visual {name}: {diff} of {total} pixels differ ({pct:.3}%), within the allowed {max_percent}%")
            });
        }
        let mut l = vec![format!("DIFF visual {name}: {pct:.2}% of the pixels changed ({diff} of {total}), {} region{}", v["count"], if v["count"].as_u64() == Some(1) { "" } else { "s" })];
        for g in v["regions"].as_array().into_iter().flatten() {
            let f = |k: &str| (g[k].as_f64().unwrap_or(0.0) / dpr).round() as i64;
            l.push(format!("  at x={} y={}, {}x{} (CSS px) — {:.1}% of the changed pixels", f("x"), f("y"), f("w"), f("h"), g["px"].as_f64().unwrap_or(0.0) * 100.0 / diff.max(1) as f64));
        }
        if v["count"].as_u64().unwrap_or(0) > 8 {
            l.push(format!("  (+{} smaller regions)", v["count"].as_u64().unwrap_or(0) - 8));
        }
        if let Some(png) = v["png"].as_str().and_then(|p| B64.decode(p).ok()) {
            if std::fs::write(&diffp, png).is_ok() {
                l.push(format!("  changes marked in red: {}", shown(&diffp)));
            }
        }
        l.push("  (if the change is intended, call visual_diff with action=save to replace the baseline)".into());
        Ok(l.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_file_names() {
        for n in ["home", "home-desktop", "a.b_c-1"] {
            assert!(valid_name(n), "{n}");
        }
        for n in ["", "../x", "a/b", "a\\b", ".hidden", "a b", "x..y", &"a".repeat(65)] {
            assert!(!valid_name(n), "{n}");
        }
    }

    #[test]
    fn png_headers() {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend_from_slice(&375u32.to_be_bytes());
        b.extend_from_slice(&812u32.to_be_bytes());
        assert_eq!(png_size(&b), Some((375, 812)));
        assert_eq!(png_size(b"not a png at all, really not....."), None);
    }
}
