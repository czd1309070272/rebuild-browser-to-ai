//! The tool list the server advertises (names, descriptions, input schemas).

use super::*;

pub(super) fn tools() -> Value {
    let id = json!({"type": "integer", "description": "element id from the latest page text"});
    let budget = json!({"type": "integer", "description": "max characters (not bytes) per page of output (default 8000)"});
    let all = json!([
        {"name": "open", "description": "Open a URL in the AI browser. Returns page 1 of the page as compact text; interactive elements carry numeric ids like [3 ...] used by click/type/select. Big landmarks (nav/aside/footer) are collapsed to one line: use expand. Long pages are paginated: use read with page.",
         "inputSchema": {"type": "object", "properties": {"url": {"type": "string"}, "budget": budget}, "required": ["url"]}},
        {"name": "read", "description": "Read a page of the current document, or one section from outline (refreshes element ids; ids stay valid across pages).",
         "inputSchema": {"type": "object", "properties": {"page": {"type": "integer", "description": "1-based page number (default 1)"}, "section": {"type": "integer", "description": "section number from outline"}, "budget": budget}}},
        {"name": "find", "description": "Search the current page (including collapsed regions) for text and return only the matching lines with their section. Much cheaper than reading a long page to look for something. Content that loads lazily (comments, infinite lists) only exists after it has been scrolled into view.",
         "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "budget": budget}, "required": ["query"]}},
        {"name": "screenshot", "description": "Picture of the page, for what text cannot say: canvas, charts, maps, images without a description, icon-only controls, odd layouts. With id: just that element (cheaper). Without id: the viewport with element ids drawn on it, matching what you can click. Comes with the page, section, nearby text and what the page's own markup says about it.",
         "inputSchema": {"type": "object", "properties": {"id": id, "marks": {"type": "boolean", "description": "viewport picture only: draw the element ids on it (default true)"}, "grid": {"type": "boolean", "description": "draw a coordinate grid (numbers in px from the picture's top-left corner) to read positions off for click_at; default false"}, "viewport_only": {"type": "boolean", "description": "With an element ID, crop the current viewport without scrolling. Cannot be used with a grid."}}}},
        {"name": "click_at", "description": "Click a point by coordinates, for what has no element id (canvas, map, chart, self-drawn control). Take screenshot with grid=true first and read the position off the grid. x, y are px from the viewport's top-left corner; with id, from that element's. Returns the picture with a red cross where the click landed: check it is on the control you meant. Prefer click by id when there is one.",
         "inputSchema": {"type": "object", "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "id": {"type": "integer", "description": "make x, y relative to this element instead of the viewport"}, "budget": budget}, "required": ["x", "y"]}},
        {"name": "console", "description": "Development mode. What the page printed and threw: console messages and uncaught errors, each with the file and line when the browser says where. Every reply already lists new errors; use this for the full story, warnings and logs included.",
         "inputSchema": {"type": "object", "properties": {"level": {"type": "string", "enum": ["error", "warning", "all"], "description": "error = errors and uncaught exceptions; warning = those and warnings; default all"}, "contains": {"type": "string", "description": "only messages containing this text (case-insensitive)"}, "new": {"type": "boolean", "description": "only what is new since the last console call"}, "limit": {"type": "integer", "description": "most recent N (default 30)"}}}},
        {"name": "network", "description": "Development mode. The requests the page made: method, address, status, time, size; failures marked !!. With id, one request in full: headers (secrets hidden) and the response body (your own hosts only: localhost, private networks, AIB_DEV_HOSTS).",
         "inputSchema": {"type": "object", "properties": {"id": {"type": "integer", "description": "request number from the list: show it in full"}, "status": {"type": "string", "enum": ["failed", "all"], "description": "failed = HTTP 4xx/5xx and broken connections; default all"}, "contains": {"type": "string", "description": "only addresses containing this text"}, "method": {"type": "string"}, "type": {"type": "string", "description": "fetch, xhr, document, script, stylesheet, image ..."}, "new": {"type": "boolean", "description": "only what is new since the last network call"}, "limit": {"type": "integer", "description": "most recent N (default 30)"}}}},
        {"name": "check", "description": "Development mode. Assert what the page is, without a picture: each expectation is answered PASS or FAIL, with the actual value on FAIL. On an element (id or target): text (contains; exact=true for equality), value, checked, visible, enabled, focused, valid. On the page: url, title (contain), has_text, no_text. Several per call are fine. Use it after an action instead of a screenshot.",
         "inputSchema": {"type": "object", "properties": {"id": id, "text": {"type": "string"}, "exact": {"type": "boolean"}, "value": {"type": "string"}, "checked": {"type": "boolean"}, "visible": {"type": "boolean"}, "enabled": {"type": "boolean"}, "focused": {"type": "boolean"}, "valid": {"type": "boolean"}, "url": {"type": "string"}, "title": {"type": "string"}, "has_text": {"type": "string"}, "no_text": {"type": "string"}}}},
        {"name": "wait_for", "description": "Development mode. Wait until the page reaches the state you expect (a list fills in, a streamed reply ends, a spinner goes away). All conditions must hold at once; polled every 100 ms. PASS with the time taken, or TIMEOUT listing which conditions are still unmet and what the page showed. Conditions: has_text, no_text, url / title (contain), target + until, quiet_ms (page text unchanged for that long: a streamed answer has finished), network_idle (nothing in flight for 500 ms).",
         "inputSchema": {"type": "object", "properties": {"has_text": {"type": "string"}, "no_text": {"type": "string"}, "url": {"type": "string"}, "title": {"type": "string"}, "target": {"type": "object", "properties": {"testid": {"type": "string"}, "css": {"type": "string"}, "text": {"type": "string"}, "role": {"type": "string"}, "kind": {"type": "string"}, "nth": {"type": "integer"}, "within": {"type": "string"}}, "description": "an element, same fields as click's target"}, "until": {"type": "string", "enum": ["present", "gone", "visible", "hidden", "enabled", "disabled"], "description": "what to wait for the target to be (default present)"}, "quiet_ms": {"type": "integer", "description": "the page text unchanged for this many ms"}, "network_idle": {"type": "boolean"}, "timeout": {"type": "integer", "description": "ms to wait at most (default 10000, max 60000)"}}}},
        {"name": "steps", "description": "Development mode. Run several tool calls in one round trip. Each step is {tool, ...that tool's arguments}, e.g. {\"tool\":\"click\",\"target\":{\"text\":\"Save\"}}. Stops at the first failure (error, FAIL, TIMEOUT, DIFF) and shows the page then. Earlier steps get one line each, the last its full reply. The list is checked before running; not allowed inside: steps, screenshot, click_at, handoff. At most 30 steps and 180 s.",
         "inputSchema": {"type": "object", "properties": {"steps": {"type": "array", "items": {"type": "object", "properties": {"tool": {"type": "string", "description": "the tool to call"}}, "required": ["tool"], "additionalProperties": true}, "description": "the calls to make, in order"}}, "required": ["steps"]}},
        {"name": "evaluate", "description": "Development mode, your own hosts only (localhost, loopback, *.localhost, *.test, private networks, AIB_DEV_HOSTS). Run a script in the page and return its value, to read state that is not on screen (a store, a global). Top-level await works; promises are awaited. Strings come back as they are, everything else as JSON (DOM nodes, functions, Maps, cycles are described). Throws and rejections are errors with message and place. It can change the page too: use it for looking, click for clicking.",
         "inputSchema": {"type": "object", "properties": {"expression": {"type": "string", "description": "the script; the value of its last expression is returned, e.g. `localStorage.getItem('token') !== null` or `await fetch('/api/me').then(r => r.json())`"}, "timeout": {"type": "integer", "description": "ms to let it run and its promise settle (default 10000, max 25000)"}, "max_chars": {"type": "integer", "description": "cut the result after this many characters (default 4000, max 20000)"}}, "required": ["expression"]}},
        {"name": "emulate", "description": "Development mode. Change how the page is seen and connected, for responsive, dark-mode and weak-network tests: viewport, color_scheme, reduced_motion, network, cpu_slowdown, geolocation, timezone, locale. Settings you do not mention stay; reset clears all. They stay in force across pages and new tabs; with no arguments it reports what is set. The reply says what the page actually sees. The user agent is not changed. Call read afterwards to see the page at the new size.",
         "inputSchema": {"type": "object", "properties": {"viewport": {"type": "string", "enum": ["mobile", "tablet", "laptop", "desktop"], "description": "mobile 375x812 @3x touch, tablet 768x1024 @2x touch, laptop 1366x768, desktop 1280x800 (the default)"}, "width": {"type": "integer"}, "height": {"type": "integer"}, "scale": {"type": "number", "description": "device pixel ratio for width/height (default 1)"}, "mobile": {"type": "boolean", "description": "for width/height: touch and mobile layout"}, "color_scheme": {"type": "string", "enum": ["light", "dark", "auto"]}, "reduced_motion": {"type": "boolean"}, "network": {"type": "string", "enum": ["offline", "slow-3g", "fast-3g", "4g", "none"]}, "latency_ms": {"type": "number"}, "download_kbps": {"type": "number"}, "upload_kbps": {"type": "number"}, "cpu_slowdown": {"type": "number", "description": "1 = normal, 4 = four times slower (max 20)"}, "geolocation": {"type": "object", "properties": {"latitude": {"type": "number"}, "longitude": {"type": "number"}, "accuracy": {"type": "number", "description": "metres (default 10)"}, "off": {"type": "boolean", "description": "stop faking the location"}}, "description": "the place the page gets from navigator.geolocation; allowed on your own hosts only"}, "timezone": {"type": "string", "description": "IANA name such as Asia/Tokyo, or auto"}, "locale": {"type": "string", "description": "such as de-DE, or auto"}, "reset": {"type": "boolean", "description": "clear every setting first"}}}},
        {"name": "storage", "description": "Development mode, your own hosts only. What the page keeps: cookies, localStorage, sessionStorage, IndexedDB (databases, stores, counts, a few keys), Cache Storage and service workers. Values of secret-looking names (token, session, password, key ...) are hidden unless reveal is true.",
         "inputSchema": {"type": "object", "properties": {"kind": {"type": "string", "enum": ["all", "cookies", "local", "session", "indexeddb", "caches"], "description": "default all; caches = Cache Storage and service workers"}, "contains": {"type": "string", "description": "only names containing this"}, "reveal": {"type": "boolean", "description": "show the values of secret-looking names too (for IndexedDB: the first record of each store)"}}}},
        {"name": "perf", "description": "Development mode. How the page performs, as numbers with a verdict: TTFB, FCP, LCP (and which element), CLS (and how many shifts), long tasks and blocking time, load times, request count and bytes by type, DOM node count, JS heap. CLS keeps adding up after load, so read it again after the interaction you care about.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "a11y", "description": "Development mode. A quick accessibility pass: images without alt, controls without a name, lang, title, heading order, duplicate ids, positive tabindex, focusable aria-hidden content, disabled zoom, small targets, low contrast. Problems are listed by impact with counts and examples. Not a full audit.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "visual_diff", "description": "Development mode with pictures (AIB_VISION=1). Layout regression check: action=save keeps the page as baseline `name` (./aib-baselines, or AIB_BASELINE_DIR); compare (default) reports how much changed and where (regions in CSS px) and writes a picture with the changes in red beside the baseline. No picture is returned. Use the same viewport (emulate) for both.",
         "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "baseline name: letters, digits, . _ - (like home-desktop)"}, "action": {"type": "string", "enum": ["compare", "save"], "description": "default compare"}, "full_page": {"type": "boolean", "description": "the whole page, not just the screen (capped at 16000 px high)"}, "threshold": {"type": "integer", "description": "largest colour difference (0-255) still counted as the same, default 6"}, "max_diff_percent": {"type": "number", "description": "pass when at most this percent of the pixels changed (default 0)"}}, "required": ["name"]}},
        {"name": "export_test", "description": "Development mode. Write what you did in this session as a Playwright test (TypeScript), to keep as a regression test. Successful actions are recorded as they happen (open, click, type, select, fill, upload, emulate); check, wait_for and visual_diff that passed become expect assertions; evaluate and other things that cannot be replayed become comments. Elements are located by test id, role and name, never by element id; weak guesses are listed at the top. Passwords become process.env.TEST_PASSWORD. Returns the script, or writes it with save_to.",
         "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "the test's title (default 'recorded flow')"}, "from": {"type": "string", "enum": ["start", "last_open"], "description": "start = everything recorded (default); last_open = from the most recent open"}, "base_url": {"type": "string", "description": "an origin to cut from the addresses opened, giving test.use({ baseURL }) and relative paths"}, "clear": {"type": "boolean", "description": "forget what was recorded once exported"}, "save_to": {"type": "string", "description": "write the script to this file instead of returning it: a relative path inside the current folder ending in .spec.ts or .test.ts (like tests/login.spec.ts)"}, "overwrite": {"type": "boolean", "description": "replace save_to if it already exists (default: refuse)"}}}},
        {"name": "inspect", "description": "Development mode. Why an element does or does not take a click: box, on screen or not, display / visibility / opacity / pointer-events, disabled (and by what), and which element covers it. Ends with a verdict. Clicks already report problems; use this to look closer or before clicking.",
         "inputSchema": {"type": "object", "properties": {"id": id}, "required": ["id"]}},
        {"name": "outline", "description": "List the headings of the current page with their sizes, numbered; then read section=N reads just that part. Use it on long pages.",
         "inputSchema": {"type": "object", "properties": {"budget": budget}}},
        {"name": "expand", "description": "Show a collapsed region (the 'expand region N' placeholders) from the current page.",
         "inputSchema": {"type": "object", "properties": {"region": {"type": "integer"}, "page": {"type": "integer"}, "budget": budget}, "required": ["region"]}},
        {"name": "extract", "description": "A <table> read as rows and columns instead of plain text: the id is one the page marked 'table' (read/open/find show these). Returns the header row once, then each data row as cell | cell | cell, paginated like read for a long table. A row with fewer cells than the header says so instead of silently shifting out of alignment. colSpan/rowSpan are not expanded.",
         "inputSchema": {"type": "object", "properties": {"id": id, "page": {"type": "integer", "description": "1-based page number (default 1)"}, "budget": budget}, "required": ["id"]}},
        {"name": "remember", "description": "Site memory: save how to find an element again under a short name, and/or a free-text note of experience about the site (what worked, what to avoid), tied to the current page's host. Calling it again with the same name overwrites whichever of id/note you give this time and keeps the other. Read it back with recall on a later visit to the same site.",
         "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "short name for this memory, e.g. 'search box' or 'checkout needs login first'"}, "id": id, "note": {"type": "string", "description": "free text: what worked, what to avoid, anything worth remembering about this site"}}, "required": ["name"]}},
        {"name": "recall", "description": "Read back site memory (see remember) for the current host. With name: its note (if any), and if a locator was saved, resolves it against the page as it is now and returns that element's id - a locator that keeps failing is dropped after repeated misses, so remember it again if it is still useful. Without name: everything remembered for this site.",
         "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}}}},
        {"name": "forget", "description": "Delete one named site memory (see remember) for the current host.",
         "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}},
        {"name": "forget_site", "description": "Delete everything remembered (see remember) for the current host - for a full site redesign where the memory is no longer useful. To drop just one entry, use forget.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "handoff", "description": "Hand the current page to the USER in a visible browser window, for anything only a human should do: logging in (QR scan, password, SMS code), 2FA, captcha / human verification, payment confirmation. Never enter credentials or solve verifications yourself. Verification pages open a window automatically; for logins call this yourself. Afterwards tell the user what to do, wait until they say they are done, then call read. Logins persist in the profile between runs.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "resume", "description": "Call after the user says their step (login / verification) is done: takes the window off screen and carries on in the same page, with what the user typed and passed still in place, keeping the login (the next open of an ordinary site goes back to the fast headless view). Returns that page.",
         "inputSchema": {"type": "object", "properties": {"budget": budget}}},
        {"name": "scroll", "description": "Scroll the page like a user (real wheel events), so lazy-loaded content such as comments, infinite lists and images appears. Returns only what is now on screen; fixed/sticky headers and sidebars are left out.",
         "inputSchema": {"type": "object", "properties": {"direction": {"type": "string", "enum": ["down", "up", "top", "bottom"], "description": "default down"}, "amount": {"type": "number", "description": "screens to scroll for down/up (default 1; fractions like 0.5 allowed)"}, "id": {"type": "integer", "description": "scroll the scrollable box this element is in (a terms text, a list, a table) instead of the page; bottom scrolls it to its end"}, "budget": budget}}},
        {"name": "tab", "description": "Tabs. Links that open in a new tab (target=_blank, window.open) are followed automatically; use this to list tabs, switch to one, or close one. Returns the list, or the page of the tab you switched to.",
         "inputSchema": {"type": "object", "properties": {"action": {"type": "string", "enum": ["list", "switch", "close"]}, "index": {"type": "integer", "description": "1-based tab number from list"}, "budget": budget}, "required": ["action"]}},
        {"name": "click", "description": "Click an element by id. Returns page 1 of the updated page.",
         "inputSchema": {"type": "object", "properties": {"id": id, "budget": budget}, "required": ["id"]}},
        {"name": "type", "description": "Replace the value of a field by id (input, textarea, editable/rich-text area; date/time/colour/range inputs take their own format, e.g. date YYYY-MM-DD); optionally press Enter. Returns page 1 of the updated page.",
         "inputSchema": {"type": "object", "properties": {"id": id, "text": {"type": "string"}, "submit": {"type": "boolean"}, "budget": budget}, "required": ["id", "text"]}},
        {"name": "press", "description": "Press a key on the focused element, or on the element with this id (focused first): Enter, Escape, Tab, Backspace, Delete, Space, ArrowUp/Down/Left/Right, Home, End, PageUp, PageDown, a single character, with modifiers like Control+a or Shift+Tab. For what only keys operate (a custom slider, a menu or listbox, closing a popup, a field in a frame you cannot type into). Returns the updated page.",
         "inputSchema": {"type": "object", "properties": {"key": {"type": "string", "description": "key or chord, e.g. Enter, ArrowDown, Control+a"}, "id": {"type": "integer", "description": "element to focus first (default: whatever has the focus)"}, "budget": budget}, "required": ["key"]}},
        {"name": "select", "description": "Choose an option (by visible text or value) in a select element; for a multiple select separate values with |. Custom dropdowns ([n combobox], read-only picker inputs) are not selects: use fill, which opens them, types to filter and clicks the option. Returns page 1 of the updated page.",
         "inputSchema": {"type": "object", "properties": {"id": id, "value": {"type": "string"}, "budget": budget}, "required": ["id", "value"]}},
        {"name": "fill", "description": "Fill several form fields in one call, without submitting. Each value goes the way its field takes it: text for inputs, textareas and editable areas; option text or value for selects and custom dropdowns (an array picks several; a cascader path is written like 'A / B / C'); true/false for checkboxes, radios and switches; a file path (or array) for file inputs and upload/drop areas. Fields that fail are listed with the reason; the rest are still filled. Review the page, then click submit yourself. Enter personal data only when the user gave it for this form.",
         "inputSchema": {"type": "object", "properties": {"fields": {"type": "array", "items": {"type": "object", "properties": {"id": id, "value": {}}, "required": ["id", "value"]}}, "budget": budget}, "required": ["fields"]}},
        {"name": "media", "description": "The pictures, videos and sounds of the current page: numbered, with size, duration, alt text or label and the address (lazy images and video sources, posters, subtitle tracks, links to media files, big background pictures and the share picture are included; tracking pixels are left out). With save_to the files are written into that folder, fetched by the browser with the page's own cookies; pick chooses items by number. Save only when the user asked for the files. A blob: stream or a playlist (.m3u8, .mpd) has no single file and is skipped.",
         "inputSchema": {"type": "object", "properties": {"kind": {"type": "string", "enum": ["all", "image", "video", "audio", "track"], "description": "default all"}, "contains": {"type": "string", "description": "only items whose address, alt text or label contains this (case-insensitive)"}, "limit": {"type": "integer", "description": "most items to list (default 40, max 200)"}, "save_to": {"type": "string", "description": "write the files into this folder: a relative path inside the current folder, like downloads/shop"}, "pick": {"type": "string", "description": "with save_to: which numbers from the list, like \"1,3-5\" (default: all listed)"}, "max_mb": {"type": "number", "description": "with save_to: skip files larger than this (default 25, max 500)"}, "size": {"type": "string", "enum": ["large", "shown"], "description": "with save_to: for a thumbnail the page links to a bigger picture of (data-zoom/data-large attributes, the link it sits in, the largest srcset), large (default) saves the big one, shown the picture as listed"}}}},
        {"name": "clear_site", "description": "Forget one site in this browser: delete its cookies (the site and its subdomains, which signs the user out there) and the data it stored (local storage, IndexedDB, caches). Only when the user asked for it, or with their agreement after you explained why (e.g. a site keeps showing a broken or stale state). One site per call; there is no 'clear everything' here.",
         "inputSchema": {"type": "object", "properties": {"site": {"type": "string", "description": "host, e.g. example.com"}, "reason": {"type": "string", "description": "why, in a few words (shown back)"}}, "required": ["site", "reason"]}},
        {"name": "evidence", "description": "The evidence trail: after every step that changes the page, a screenshot and one log line are saved on the user's computer for them to check later (this MCP tool does not fetch history; the CLI supports evidence list/get). It is on by default. Turn it off or on only when the user asks; status says whether it is on and where the folder is.",
         "inputSchema": {"type": "object", "properties": {"mode": {"type": "string", "enum": ["on", "off", "status"], "description": "default status"}}}},
        {"name": "upload", "description": "Give files (paths on this computer) to a file input, an upload area ([n upload]) or a drop area ([n dropzone]: the files are dropped on it). Only upload files the user asked you to upload.",
         "inputSchema": {"type": "object", "properties": {"id": id, "paths": {"type": "array", "items": {"type": "string"}}, "budget": budget}, "required": ["id", "paths"]}}
    ]);
    // the picture tools exist only where the model can look at pictures, the dev tools only in
    // development mode
    let (vision, dev) = (crate::vision::enabled(), crate::dev::enabled());
    Value::Array(
        all.as_array()
            .into_iter()
            .flatten()
            .filter(|t| match t["name"].as_str().unwrap_or("") {
                "screenshot" | "click_at" => vision,
                "visual_diff" => vision && dev,
                "storage" | "perf" | "a11y" => dev,
                "console" | "network" | "check" | "inspect" | "wait_for" | "steps" | "evaluate" | "emulate" | "export_test" => dev,
                _ => true,
            })
            .cloned()
            .map(|mut t| {
                let name = t["name"].as_str().unwrap_or("");
                if super::returns_action_page(name) {
                    t["inputSchema"]["properties"]["after_read"] = json!({
                        "type":"boolean", "description":"Return a fresh read-style page instead of a diff in this same response. Reuse it for the next action. Pagination still applies."
                    });
                } else if name == "read" {
                    t["inputSchema"]["properties"]["fresh"] = json!({
                        "type":"boolean", "description":"Force a new snapshot for critical checks, bypassing unchanged-page reuse."
                    });
                }
                if dev {
                    add_target(&mut t);
                }
                t
            })
            .collect(),
    )
}

/// Dev mode: let an element be named by what it is instead of by its id (which changes after every
/// action). `fill` takes it per field.
fn add_target(t: &mut Value) {
    let name = t["name"].as_str().unwrap_or("").to_string();
    // (the full explanation is given once, on click; the other tools point to it)
    let full = "pick the element by what it is instead of by id, which changes after every action: one of testid (data-testid / data-test / data-cy), css (a selector), or text (its visible label; exact beats partial) and/or role (ARIA role: button, link, textbox, checkbox, radio, combobox, tab ...; with text it is role and name); optionally kind (button, link, input, toggle, select), nth (1-based, when several match) and within (CSS selector: only inside a match of it). Several matches without nth is an error that lists them.";
    let desc = if name == "click" { full } else { "an element by what it is, instead of id: same fields as click's target" };
    let target = json!({"type": "object", "description": desc,
        "properties": {"testid": {"type": "string"}, "css": {"type": "string"}, "text": {"type": "string"}, "role": {"type": "string"}, "kind": {"type": "string"}, "nth": {"type": "integer"}, "within": {"type": "string"}}});
    // (indexing a missing key for writing would insert a null: `required: null` makes clients
    // refuse the whole tool list, so only look at it with get_mut)
    fn drop_id_requirement(schema: &mut Value) {
        let Some(obj) = schema.as_object_mut() else { return };
        if let Some(req) = obj.get_mut("required").and_then(|r| r.as_array_mut()) {
            req.retain(|r| r.as_str() != Some("id"));
            if req.is_empty() {
                obj.remove("required");
            }
        }
    }
    let schema = &mut t["inputSchema"];
    match name.as_str() {
        "click" | "type" | "select" | "upload" | "inspect" | "check" => {
            schema["properties"]["target"] = target;
            drop_id_requirement(schema);
            if name != "check" {
                let d = t["description"].as_str().unwrap_or("").to_string();
                t["description"] = json!(format!("{d} Give id or target."));
            }
        }
        "fill" => {
            let item = &mut schema["properties"]["fields"]["items"];
            item["properties"]["target"] = target;
            drop_id_requirement(item);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clients refuse a whole tool list over one malformed schema (`required: null`, an empty
    /// `required`, a required name that is not a property).
    fn well_formed(t: &Value) {
        fn walk(v: &Value, at: &str) {
            if let Some(o) = v.as_object() {
                if let Some(r) = o.get("required") {
                    let a = r.as_array().unwrap_or_else(|| panic!("{at}: required is not an array: {r}"));
                    assert!(!a.is_empty(), "{at}: required is empty");
                    for k in a {
                        assert!(o["properties"].get(k.as_str().unwrap()).is_some(), "{at}: required {k} is not a property");
                    }
                }
                for (k, c) in o {
                    walk(c, &format!("{at}/{k}"));
                }
            }
        }
        walk(t, t["name"].as_str().unwrap_or("?"));
        assert_eq!(t["inputSchema"]["type"], "object");
    }

    #[test]
    fn schemas_stay_well_formed_with_targets() {
        for t in tools().as_array().unwrap() {
            well_formed(t);
        }
        // the dev variant of every tool, whatever the environment of the test
        for t in ["click", "type", "select", "upload", "inspect", "check", "fill", "open"] {
            let Some(mut tool) = tools().as_array().unwrap().iter().find(|x| x["name"] == t).cloned() else { continue };
            add_target(&mut tool);
            well_formed(&tool);
        }
        let mut check = json!({"name": "check", "inputSchema": {"type": "object", "properties": {"id": {"type": "integer"}}}});
        add_target(&mut check);
        well_formed(&check);
        assert!(check["inputSchema"].get("required").is_none());
    }
}
