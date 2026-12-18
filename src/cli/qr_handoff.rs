//! A short-lived QR viewer attached to one local CLI daemon and its active page.

use super::{REMOTE_TARGET, args::Parsed, request, token};
use crate::mcp::Runner;
use anyhow::{Context, Result, bail};
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{Request, State},
    http::{Method, StatusCode, header},
    response::Response,
};
use regex::Regex;
use rqrr::BitGrid;
use serde_json::{Value, json};
use std::{
    future::pending,
    io::Cursor,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, task::JoinHandle, time::Instant};
use url::Url;

const POLL: Duration = Duration::from_millis(1500);
const CAPTURE: Duration = Duration::from_secs(5);
const PAGE_TIMEOUT: Duration = Duration::from_secs(8);
const IMAGE_TIMEOUT: Duration = Duration::from_secs(8);
const VIEW: &str = include_str!("qr_view.html");

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("valid QR detection pattern")
}

static QR_CONTEXT: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)扫码|扫描二维码|二維碼|qr code|scan (?:the )?(?:code|qr)"));
static LOGIN_CUE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)扫码登录|扫描二维码登录|scan.{0,16}(?:log in|sign in)"));
static LABEL: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\[img: (登录二维码|登入二維碼|(?:login|sign.in) QR code)\]"));
static LOGIN_TITLE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?im)^# [^\r\n]*(?:登录|登陆|登入|log[ -]?in|sign[ -]?in)"));
static FRAME: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\[(\d+) iframe[^\r\n]*: not available as text;"));
static COMPLETE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)登录成功|已成功登录|signed in successfully"));
static VISUAL: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\[(\d+) (?:image|canvas) (\d+)\s*[x×]\s*(\d+)"));
static EXPIRED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)二维码.{0,12}(?:过期|失效)|QR code.{0,16}expired"));
static SCANNED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)扫码成功|已扫码|手机.{0,10}确认|scanned.{0,16}confirm"));
static VERIFY: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?im)^\s*身份验证\s*$|请先完成身份验证|手机刷脸验证|verify your identity")
});

pub(super) async fn command(p: &Parsed, name: &str) -> Result<()> {
    if REMOTE_TARGET.get().is_some() {
        bail!(
            "run qr-handoff with the local CLI on the browser's computer and forward its loopback port over SSH"
        );
    }
    let stop = p.pos == ["stop"]
        && !p
            .val
            .keys()
            .any(|key| matches!(key.as_str(), "port" | "ttl" | "success-path"));
    if !stop && !p.pos.is_empty() {
        bail!(
            "usage: aib qr-handoff [--port N] [--ttl SECONDS] [--success-path /PATH] or aib qr-handoff stop"
        );
    }
    let port: u16 = p
        .val
        .get("port")
        .map_or(Ok(0), |value| value.parse())
        .context("invalid --port")?;
    let ttl: u64 = p
        .val
        .get("ttl")
        .map_or(Ok(600), |value| value.parse())
        .context("invalid --ttl")?;
    let response = request(name, json!({
        "op": "qr_handoff", "stop": stop, "port": port, "ttl": ttl, "success_path": p.val.get("success-path"),
    }), false, Duration::from_secs(40)).await?;
    if response["ok"] != true {
        bail!(
            "{}",
            response["text"].as_str().unwrap_or("QR handoff failed")
        );
    }
    println!("{}", response["text"].as_str().unwrap_or(""));
    Ok(())
}

struct Frame {
    bytes: Bytes,
    version: String,
}

struct ViewState {
    deadline: Instant,
    status: &'static str,
    frame: Option<Frame>,
}

struct HttpView {
    host: String,
    secret: String,
    site: String,
    data: Mutex<ViewState>,
}

pub(super) struct Viewer {
    origin: String,
    initial_path: String,
    success_path: Option<String>,
    next_poll: Instant,
    next_capture: Instant,
    http: Arc<HttpView>,
    server: JoinHandle<()>,
}

impl Drop for Viewer {
    fn drop(&mut self) {
        let mut view = self.http.data.lock().expect("QR view lock");
        view.frame = None;
        view.deadline = Instant::now();
        self.server.abort();
    }
}

pub(super) async fn next_poll(viewer: &Option<Viewer>) {
    match viewer {
        Some(viewer) => tokio::time::sleep_until(viewer.next_poll).await,
        None => pending().await,
    }
}

pub(super) async fn handle(runner: &mut Runner, viewer: &mut Option<Viewer>, req: &Value) -> Value {
    if req["stop"] == true {
        *viewer = None;
        return json!({"ok": true, "text": "QR handoff stopped"});
    }
    if viewer.is_some() {
        return json!({"ok": false, "text": "a QR handoff is already active; stop it before starting another"});
    }
    match Viewer::start(runner, req).await {
        Ok((active, url)) => {
            *viewer = Some(active);
            json!({"ok": true, "text": url})
        }
        Err(error) => json!({"ok": false, "text": error.to_string()}),
    }
}

impl Viewer {
    async fn start(runner: &mut Runner, req: &Value) -> Result<(Self, String)> {
        let ttl = req["ttl"]
            .as_u64()
            .filter(|ttl| (30..=900).contains(ttl))
            .context("--ttl must be 30–900 seconds")?;
        let port = req["port"]
            .as_u64()
            .and_then(|port| u16::try_from(port).ok())
            .context("invalid --port")?;
        let success_path = req["success_path"].as_str();
        if success_path.is_some_and(|path| {
            !path.starts_with('/') || path.starts_with("//") || path.contains(['?', '#'])
        }) {
            bail!("--success-path must be an exact same-origin path, such as /index");
        }
        let page = read_page(runner).await?;
        if VERIFY.is_match(&page.text)
            || EXPIRED.is_match(&page.text)
            || SCANNED.is_match(&page.text)
        {
            bail!("the login page is not waiting for a scan; check it in the original browser");
        }
        let origin = page.url.origin().ascii_serialization();
        let frame = capture(runner, &page.text, &origin, None)
            .await?
            .context("no verified QR code found; open or refresh the scan dialog and try again")?;
        let listener = TcpListener::bind(("127.0.0.1", port)).await?;
        let host = listener.local_addr()?.to_string();
        let secret = token();
        let url = format!("http://{host}/{secret}/");
        let now = Instant::now();
        let http = Arc::new(HttpView {
            host,
            secret,
            site: page.url.host_str().unwrap_or("").to_owned(),
            data: Mutex::new(ViewState {
                deadline: now + Duration::from_secs(ttl),
                status: "scan",
                frame: Some(frame),
            }),
        });
        let router = Router::new().fallback(serve).with_state(http.clone());
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok((
            Self {
                origin,
                initial_path: page.url.path().to_owned(),
                success_path: success_path.map(str::to_owned),
                next_poll: now + POLL,
                next_capture: now + CAPTURE,
                http,
                server,
            },
            url,
        ))
    }

    pub(super) async fn poll(&mut self, runner: &mut Runner) -> bool {
        let deadline = self.http.data.lock().expect("QR view lock").deadline;
        if Instant::now() >= deadline || self.server.is_finished() {
            return false;
        }
        if self.http.data.lock().expect("QR view lock").status == "complete" {
            self.next_poll = deadline;
            return true;
        }

        match read_page(runner).await {
            Ok(page) if page.url.origin().ascii_serialization() == self.origin => {
                self.update_page(runner, page).await
            }
            _ => self.clear("manual"),
        }
        self.next_poll = Instant::now() + POLL;
        true
    }

    async fn update_page(&mut self, runner: &mut Runner, page: Page) {
        let text = &page.text;
        let has_login =
            QR_CONTEXT.is_match(text) || LABEL.is_match(text) || login_frame(text).is_some();
        let confirmed = self.http.data.lock().expect("QR view lock").status == "confirm";
        if VERIFY.is_match(text) {
            self.clear("verify");
        } else if self.success_path.as_deref() == Some(page.url.path())
            && !has_login
            && (page.url.path() != self.initial_path || confirmed || COMPLETE.is_match(text))
        {
            self.clear("complete");
            let mut view = self.http.data.lock().expect("QR view lock");
            view.deadline = view.deadline.min(Instant::now() + Duration::from_secs(30));
        } else if EXPIRED.is_match(text) {
            self.clear("expired");
        } else if SCANNED.is_match(text) {
            self.clear("confirm");
        } else if !has_login {
            self.clear("manual");
        } else if Instant::now() >= self.next_capture {
            self.next_capture = Instant::now() + CAPTURE;
            let previous = self
                .http
                .data
                .lock()
                .expect("QR view lock")
                .frame
                .as_ref()
                .map(|frame| (frame.bytes.clone(), frame.version.clone()));
            match capture(runner, text, &self.origin, previous.as_ref()).await {
                Ok(Some(frame)) => {
                    let mut view = self.http.data.lock().expect("QR view lock");
                    view.frame = Some(frame);
                    view.status = "scan";
                }
                _ => self.clear("manual"),
            }
        }
    }

    fn clear(&self, status: &'static str) {
        let mut view = self.http.data.lock().expect("QR view lock");
        view.frame = None;
        view.status = status;
    }
}

struct Page {
    text: String,
    url: Url,
}

async fn read_page(runner: &mut Runner) -> Result<Page> {
    let result = tokio::time::timeout(
        PAGE_TIMEOUT,
        runner.run("read", &json!({"fresh": true, "budget": 30000})),
    )
    .await?;
    if !result.ok {
        bail!("could not read the active login page");
    }
    let url = result
        .text
        .lines()
        .find_map(|line| {
            Url::parse(line.trim())
                .ok()
                .filter(|url| matches!(url.scheme(), "http" | "https") && url.host().is_some())
        })
        .context("open an HTTP(S) login page first")?;
    Ok(Page {
        text: result.text,
        url,
    })
}

fn candidate(page: &str) -> Option<u64> {
    if !QR_CONTEXT.is_match(page) {
        return None;
    }
    let lines: Vec<_> = page.lines().collect();
    let images: Vec<_> = lines
        .iter()
        .enumerate()
        .flat_map(|(line, text)| {
            VISUAL.captures_iter(text).filter_map(move |m| {
                let width: u32 = m[2].parse().ok()?;
                let height: u32 = m[3].parse().ok()?;
                if !(96..=640).contains(&width) || width.abs_diff(height) > 8 {
                    return None;
                }
                Some((line, m[1].parse::<u64>().ok()?))
            })
        })
        .collect();
    if let [(_, image)] = images.as_slice() {
        return Some(*image);
    }
    let mut nearby = images.iter().filter(|(line, _)| {
        let first = line.saturating_sub(6);
        let last = (*line + 7).min(lines.len());
        lines[first..last]
            .iter()
            .any(|text| LOGIN_CUE.is_match(text))
    });
    let &(_, image) = nearby.next()?;
    nearby.next().is_none().then_some(image)
}

fn login_frame(page: &str) -> Option<u64> {
    if !LOGIN_TITLE.is_match(page) {
        return None;
    }
    let mut frames = FRAME.captures_iter(page);
    let id = frames.next()?[1].parse().ok()?;
    frames.next().is_none().then_some(id)
}

async fn capture(
    runner: &mut Runner,
    page: &str,
    origin: &str,
    previous: Option<&(Bytes, String)>,
) -> Result<Option<Frame>> {
    if runner.qr_origin().await? != origin {
        return Ok(None);
    }
    let mut frame = None;
    if let Some(label) = LABEL.captures(page) {
        frame = take(
            runner,
            "media",
            &json!({"kind": "image", "contains": &label[1]}),
            previous,
        )
        .await;
    }
    if frame.is_none() {
        if let Some(id) = candidate(page).or_else(|| login_frame(page)) {
            frame = take(
                runner,
                "screenshot",
                &json!({"id": id, "marks": false, "viewport_only": true}),
                previous,
            )
            .await;
        }
    }
    if runner.qr_origin().await? != origin {
        return Ok(None);
    }
    Ok(frame)
}

async fn take(
    runner: &mut Runner,
    tool: &str,
    args: &Value,
    previous: Option<&(Bytes, String)>,
) -> Option<Frame> {
    let input = tokio::time::timeout(IMAGE_TIMEOUT, runner.image_bytes(tool, args))
        .await
        .ok()?
        .ok()?;
    let bytes = tokio::task::spawn_blocking(move || render_verified_qr(&input))
        .await
        .ok()??;
    let version = previous
        .filter(|(old, _)| *old == bytes)
        .map_or_else(token, |(_, version)| version.clone());
    Some(Frame { bytes, version })
}

fn render_verified_qr(bytes: &[u8]) -> Option<Bytes> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(1536);
    limits.max_alloc = Some(24 * 1024 * 1024);
    reader.limits(limits);
    let gray = reader.decode().ok()?.into_luma8();
    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(
        gray.width() as usize,
        gray.height() as usize,
        |x, y| gray.get_pixel(x as u32, y as u32)[0],
    );
    let mut codes = prepared
        .detect_grids()
        .into_iter()
        .filter(|code| code.decode_to(std::io::sink()).is_ok());
    let code = codes.next()?;
    if codes.next().is_some() {
        return None;
    }
    // Render only the verified modules, including a quiet zone. Frame chrome and surrounding
    // text never reach the viewer, and changes around an unchanged code do not invalidate it.
    let size = code.grid.size() as u32;
    let edge = (size + 8) * 4;
    let image = image::GrayImage::from_fn(edge, edge, |x, y| {
        let col = (x / 4).wrapping_sub(4);
        let row = (y / 4).wrapping_sub(4);
        image::Luma([
            if col < size && row < size && code.grid.bit(row as usize, col as usize) {
                0
            } else {
                255
            },
        ])
    });
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(Bytes::from(out.into_inner()))
}

async fn serve(State(view): State<Arc<HttpView>>, req: Request) -> Response {
    let response = |status, mime, body| {
        Response::builder().status(status)
            .header(header::CONTENT_TYPE, mime)
            .header(header::CACHE_CONTROL, "no-store")
            .header("referrer-policy", "no-referrer")
            .header("x-content-type-options", "nosniff")
            .header("content-security-policy", "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; img-src 'self'; connect-src 'self'; frame-ancestors 'none'")
            .body(body).expect("valid QR response")
    };
    let missing = || response(StatusCode::NOT_FOUND, "text/plain", Body::empty());
    if req.method() != Method::GET
        || req
            .headers()
            .get(header::HOST)
            .and_then(|value| value.to_str().ok())
            != Some(view.host.as_str())
    {
        return missing();
    }
    let Some((secret, route)) = req
        .uri()
        .path()
        .strip_prefix('/')
        .and_then(|path| path.split_once('/'))
    else {
        return missing();
    };
    if secret != view.secret {
        return missing();
    }
    let data = view.data.lock().expect("QR view lock");
    let live = Instant::now() < data.deadline;
    match route {
        "state" => {
            let frame = data.frame.as_ref().filter(|_| live);
            let body = json!({"site": view.site, "status": if live { data.status } else { "closed" },
                "version": frame.map(|frame| &frame.version)});
            response(
                StatusCode::OK,
                "application/json",
                Body::from(body.to_string()),
            )
        }
        "" if live => response(StatusCode::OK, "text/html; charset=utf-8", Body::from(VIEW)),
        "viewer.js" if live => response(
            StatusCode::OK,
            "text/javascript; charset=utf-8",
            Body::from(include_str!("qr_view.js")),
        ),
        "image" if live => {
            let version = req.uri().query().and_then(|query| query.strip_prefix("v="));
            match data
                .frame
                .as_ref()
                .filter(|frame| Some(frame.version.as_str()) == version)
            {
                Some(frame) => {
                    response(StatusCode::OK, "image/png", Body::from(frame.bytes.clone()))
                }
                None => missing(),
            }
        }
        _ => missing(),
    }
}
