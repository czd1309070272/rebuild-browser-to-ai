//! Dev mode `emulate`: how the page is seen (screen size, colour scheme, motion preference), how
//! it is connected (offline, slow network, slow CPU) and where it is (location, time zone,
//! language). Kept on the session so a new tab or a restarted browser gets the same settings.

use super::*;

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub mobile: bool,
}

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Net {
    pub offline: bool,
    pub latency_ms: f64,
    pub down_kbps: f64, // 0 = unlimited
    pub up_kbps: f64,
    pub name: String,
}

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Emu {
    pub viewport: Option<Viewport>,
    pub scheme: Option<String>,
    pub reduced_motion: bool,
    pub net: Option<Net>,
    pub geo: Option<(f64, f64, f64)>,
    pub timezone: Option<String>,
    pub locale: Option<String>,
    pub cpu: Option<f64>,
}

impl Emu {
    pub fn is_default(&self) -> bool {
        *self == Emu::default()
    }

    /// The settings in force, one per line, for the reply.
    pub fn describe(&self) -> String {
        let mut l: Vec<String> = Vec::new();
        if let Some(v) = &self.viewport {
            l.push(format!("viewport {}x{} at {}x{}", v.width, v.height, v.scale, if v.mobile { ", mobile (touch)" } else { "" }));
        }
        if let Some(s) = &self.scheme {
            l.push(format!("color scheme {s}"));
        }
        if self.reduced_motion {
            l.push("reduced motion".into());
        }
        if let Some(n) = &self.net {
            l.push(if n.offline {
                "network offline".into()
            } else {
                format!("network {} ({} ms latency, {} down / {} up kbit/s)", n.name, n.latency_ms, n.down_kbps, n.up_kbps)
            });
        }
        if let Some((a, b, acc)) = self.geo {
            l.push(format!("location {a}, {b} (±{acc} m)"));
        }
        if let Some(t) = &self.timezone {
            l.push(format!("time zone {t}"));
        }
        if let Some(x) = &self.locale {
            l.push(format!("language {x}"));
        }
        if let Some(c) = self.cpu {
            l.push(format!("CPU {c}x slower"));
        }
        if l.is_empty() { "nothing emulated (the browser as it is)".into() } else { l.join("\n") }
    }
}

/// Screen presets: (width, height, device scale, mobile).
pub fn preset(name: &str) -> Option<Option<Viewport>> {
    Some(match name {
        "desktop" => None,
        "mobile" => Some(Viewport { width: 375, height: 812, scale: 3.0, mobile: true }),
        "tablet" => Some(Viewport { width: 768, height: 1024, scale: 2.0, mobile: true }),
        "laptop" => Some(Viewport { width: 1366, height: 768, scale: 1.0, mobile: false }),
        _ => return None,
    })
}

/// Network presets, in the numbers Chrome's own throttling profiles use.
pub fn net_preset(name: &str) -> Option<Option<Net>> {
    let n = |offline, latency_ms, down_kbps, up_kbps| Some(Net { offline, latency_ms, down_kbps, up_kbps, name: name.to_string() });
    Some(match name {
        "none" => None,
        "offline" => n(true, 0.0, 0.0, 0.0),
        "slow-3g" => n(false, 400.0, 400.0, 400.0),
        "fast-3g" => n(false, 150.0, 1600.0, 750.0),
        "4g" => n(false, 20.0, 9000.0, 9000.0),
        _ => return None,
    })
}

impl Session {
    pub fn emu(&self) -> &Emu {
        &self.emu
    }

    pub fn set_emu(&mut self, e: Emu) {
        self.emu = e;
    }

    /// Put the settings on the tab `sid`. `origin` (the page's origin, own hosts only) is the one
    /// the location permission is given to. A visible window a human is using is left alone.
    pub(super) async fn emu_apply(&self, sid: &str, origin: Option<&str>, clear_lang: bool) -> Result<()> {
        let cdp = self.cdp();
        let s = Some(sid);
        let e = &self.emu;
        // screen
        match &e.viewport {
            Some(v) => {
                cdp.send("Emulation.setDeviceMetricsOverride", json!({"width": v.width, "height": v.height, "deviceScaleFactor": v.scale, "mobile": v.mobile}), s).await?;
                let _ = cdp.send("Emulation.setTouchEmulationEnabled", json!({"enabled": v.mobile, "maxTouchPoints": 5}), s).await;
            }
            None => {
                if self.mode == Mode::Visible {
                    let _ = cdp.send("Emulation.clearDeviceMetricsOverride", json!({}), s).await;
                } else {
                    // the headless default, set when the tab was opened
                    cdp.send("Emulation.setDeviceMetricsOverride", json!({"width": 1280, "height": 800, "deviceScaleFactor": 1, "mobile": false}), s).await?;
                }
                let _ = cdp.send("Emulation.setTouchEmulationEnabled", json!({"enabled": false}), s).await;
            }
        }
        // media preferences (the list is replaced as a whole)
        let features = json!([
            {"name": "prefers-color-scheme", "value": e.scheme.clone().unwrap_or_default()},
            {"name": "prefers-reduced-motion", "value": if e.reduced_motion { "reduce" } else { "" }},
        ]);
        cdp.send("Emulation.setEmulatedMedia", json!({"features": features}), s).await?;
        // connection
        let net = match &e.net {
            Some(n) => json!({"offline": n.offline, "latency": n.latency_ms,
                "downloadThroughput": if n.down_kbps > 0.0 { n.down_kbps * 1000.0 / 8.0 } else { -1.0 },
                "uploadThroughput": if n.up_kbps > 0.0 { n.up_kbps * 1000.0 / 8.0 } else { -1.0 }}),
            None => json!({"offline": false, "latency": 0, "downloadThroughput": -1, "uploadThroughput": -1}),
        };
        cdp.send("Network.emulateNetworkConditions", net, s).await?;
        cdp.send("Emulation.setCPUThrottlingRate", json!({"rate": e.cpu.unwrap_or(1.0)}), s).await?;
        // place and language
        match e.geo {
            Some((lat, lon, acc)) => {
                if let Some(o) = origin {
                    let _ = cdp.send("Browser.grantPermissions", json!({"origin": o, "permissions": ["geolocation"]}), None).await;
                }
                cdp.send("Emulation.setGeolocationOverride", json!({"latitude": lat, "longitude": lon, "accuracy": acc}), s).await?;
            }
            None => {
                let _ = cdp.send("Emulation.setGeolocationOverride", json!({}), s).await;
            }
        }
        cdp.send("Emulation.setTimezoneOverride", json!({"timezoneId": e.timezone.clone().unwrap_or_default()}), s).await?;
        cdp.send("Emulation.setLocaleOverride", json!({"locale": e.locale.clone().unwrap_or_default()}), s).await?;
        // navigator.language and the Accept-Language header come from the user agent override; it
        // is given the browser's own user agent string, so nothing but the language changes
        if e.locale.is_some() || clear_lang {
            let ua = cdp
                .send("Runtime.evaluate", json!({"expression": "navigator.userAgent", "returnByValue": true}), s)
                .await
                .ok()
                .and_then(|r| serde_json::from_str::<Value>(r.get()).ok())
                .and_then(|v| v["result"]["value"].as_str().map(str::to_owned));
            if let Some(ua) = ua {
                cdp.send("Emulation.setUserAgentOverride", json!({"userAgent": ua, "acceptLanguage": e.locale.clone().unwrap_or_default()}), s).await?;
            }
        }
        Ok(())
    }

    /// Apply the settings to the tab being looked at, and say what the page now sees.
    /// `clear_lang`: the language was set before and is not now, so the override has to be undone.
    pub async fn emu_apply_current(&self, clear_lang: bool) -> Result<String> {
        let url = self.current_url().await.unwrap_or_default();
        let own = super::evaluate::own_page(&url);
        let origin = own.then(|| {
            let rest = url.split_once("://").map(|(s, r)| (s, r.split(['/', '?', '#']).next().unwrap_or(""))).unwrap_or(("", ""));
            format!("{}://{}", rest.0, rest.1)
        });
        let mut note = String::new();
        if self.emu.geo.is_some() && !own && !url.is_empty() {
            note = "\n(location is set, but the page is not on one of your own hosts, so aib did not give it the location permission)".into();
        }
        self.emu_apply(&self.sid.clone(), origin.as_deref(), clear_lang).await?;
        if self.emu.is_default() {
            // permissions given for the location go back to the browser's own
            let _ = self.cdp().send("Browser.resetPermissions", json!({}), None).await;
        }
        let seen = self
            .eval(
                "[innerWidth,innerHeight,devicePixelRatio,matchMedia('(prefers-color-scheme: dark)').matches,matchMedia('(prefers-reduced-motion: reduce)').matches,navigator.onLine,Intl.DateTimeFormat().resolvedOptions().timeZone,navigator.language,navigator.maxTouchPoints>0,!!document.querySelector('meta[name=viewport]')]",
            )
            .await
            .ok()
            .and_then(|v| {
                let a = v.as_array()?;
                // a phone lays a page without <meta name=viewport> out about 980 px wide and shrinks it
                if let (Some(vp), Some(w), Some(false)) = (&self.emu.viewport, a.first().and_then(|w| w.as_f64()), a.get(9).and_then(|m| m.as_bool())) {
                    if vp.mobile && (w - vp.width as f64).abs() > 1.0 {
                        note.push_str(&format!(
                            "\n(this page has no <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">, so a phone lays it out {}px wide and shrinks it: the mobile layout will not show)",
                            w as i64
                        ));
                    }
                }
                Some(format!(
                    "the page sees: {}x{} at {}x, {} scheme{}, {}, time zone {}, language {}{}",
                    a.first()?.as_f64()? as i64,
                    a.get(1)?.as_f64()? as i64,
                    a.get(2)?.as_f64()?,
                    if a.get(3)?.as_bool()? { "dark" } else { "light" },
                    if a.get(4)?.as_bool()? { ", reduced motion" } else { "" },
                    if a.get(5)?.as_bool()? { "online" } else { "offline" },
                    a.get(6)?.as_str()?,
                    a.get(7)?.as_str()?,
                    if a.get(8)?.as_bool()? { ", touch" } else { "" },
                ))
            })
            .unwrap_or_else(|| "(the page could not be read to confirm)".into());
        Ok(format!("{seen}{note}"))
    }

    /// The browser takes any time zone or language name without complaint and then ignores a bad
    /// one, so ask the page's own `Intl` first.
    pub async fn emu_validate(&self, e: &Emu) -> Result<()> {
        let js = format!(
            "(()=>{{const r=[];try{{new Intl.DateTimeFormat('en',{{timeZone:{}}})}}catch(x){{r.push('time zone')}}try{{Intl.getCanonicalLocales({})}}catch(x){{r.push('language')}}return r}})()",
            json!(e.timezone.clone().unwrap_or_else(|| "UTC".into())),
            json!(e.locale.clone().unwrap_or_else(|| "en".into())),
        );
        let bad = self.eval(&js).await.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
        if let Some(b) = bad.first().and_then(|b| b.as_str()) {
            let (what, val) = if b == "time zone" { ("time zone", e.timezone.clone()) } else { ("language", e.locale.clone()) };
            bail!("{what} {:?} is not valid (a time zone is like Asia/Tokyo, a language like de-DE)", val.unwrap_or_default());
        }
        Ok(())
    }

    /// Settings for a tab that was just opened, or for a browser that was just restarted.
    pub(super) async fn emu_for_new_tab(&self, sid: &str) {
        if !self.emu.is_default() && self.mode != Mode::Visible {
            let _ = self.emu_apply(sid, None, false).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets() {
        assert_eq!(preset("desktop"), Some(None));
        assert_eq!(preset("mobile").unwrap().unwrap().width, 375);
        assert!(preset("watch").is_none());
        assert_eq!(net_preset("none"), Some(None));
        assert!(net_preset("offline").unwrap().unwrap().offline);
        assert!(net_preset("slow-3g").unwrap().unwrap().latency_ms > 100.0);
        assert!(net_preset("dial-up").is_none());
    }

    #[test]
    fn describing() {
        assert!(Emu::default().is_default());
        let e = Emu { scheme: Some("dark".into()), viewport: preset("mobile").unwrap(), ..Default::default() };
        let d = e.describe();
        assert!(d.contains("375x812") && d.contains("mobile") && d.contains("dark"), "{d}");
        assert!(Emu::default().describe().contains("nothing emulated"));
    }
}
