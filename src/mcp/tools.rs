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
        {"name": "screenshot", "description": "Picture of the page, for what the text cannot say: drawn content (canvas, charts, maps), pictures without a description, icon-only controls, odd layouts. With id it shows just that element (ids of canvas / image / icon-only marks in the page text work; any element id does), which is much cheaper than the whole viewport. Without id it shows the viewport with the ids of the elements on it drawn over them, so what you see lines up with what you can click. Every picture comes with its page, section, nearby text and what the page's own markup says about it.",
         "inputSchema": {"type": "object", "properties": {"id": id, "marks": {"type": "boolean", "description": "viewport picture only: draw the element ids on it (default true)"}, "grid": {"type": "boolean", "description": "draw a coordinate grid (numbers in px from the picture's top-left corner) to read positions off for click_at; default false"}}}},
        {"name": "click_at", "description": "Click a point by coordinates, for what has no element id: a canvas, a map, a chart or a self-drawn control. Take screenshot with grid=true first and read the position off the grid numbers. x, y are px from the top-left corner of the viewport; with id (e.g. a canvas) they are px from that element's top-left corner, as the grid on screenshot id=N shows. Returns the picture with a red cross where the click landed, then the page text: check the cross is on the control you meant. Prefer click by id whenever the control has one.",
         "inputSchema": {"type": "object", "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "id": {"type": "integer", "description": "make x, y relative to this element instead of the viewport"}, "budget": budget}, "required": ["x", "y"]}},
        {"name": "console", "description": "Development mode. What the page printed and threw: console messages and uncaught errors, each with the file and line when the browser says where. Every reply already lists new errors; use this for the full story, warnings and logs included.",
         "inputSchema": {"type": "object", "properties": {"level": {"type": "string", "enum": ["error", "warning", "all"], "description": "error = errors and uncaught exceptions; warning = those and warnings; default all"}, "contains": {"type": "string", "description": "only messages containing this text (case-insensitive)"}, "new": {"type": "boolean", "description": "only what is new since the last console call"}, "limit": {"type": "integer", "description": "most recent N (default 30)"}}}},
        {"name": "network", "description": "Development mode. The requests the page made: method, address, status, time, size; failed ones are marked !!. With id (the #number in the list) one request in full: headers (secrets hidden) and the response body (only for your own hosts: localhost, private network addresses, or those in AIB_DEV_HOSTS).",
         "inputSchema": {"type": "object", "properties": {"id": {"type": "integer", "description": "request number from the list: show it in full"}, "status": {"type": "string", "enum": ["failed", "all"], "description": "failed = HTTP 4xx/5xx and broken connections; default all"}, "contains": {"type": "string", "description": "only addresses containing this text"}, "method": {"type": "string"}, "type": {"type": "string", "description": "fetch, xhr, document, script, stylesheet, image ..."}, "new": {"type": "boolean", "description": "only what is new since the last network call"}, "limit": {"type": "integer", "description": "most recent N (default 30)"}}}},
        {"name": "check", "description": "Development mode. Assert what the page is, without a picture: every expectation you give is answered PASS or FAIL, and a FAIL carries the actual value. With id: text (contains; exact=true for equality), value (a field's value; for a select also its shown text), checked, visible, enabled, focused, valid (the field's own validation, with the browser's message when invalid). Without id: url (contains), title (contains), has_text, no_text (what a person can read on the page). Several expectations in one call are fine. Run it after an action instead of taking a screenshot to see whether it worked.",
         "inputSchema": {"type": "object", "properties": {"id": id, "text": {"type": "string", "description": "the element's text contains this (whitespace-insensitive)"}, "exact": {"type": "boolean", "description": "make text an equality, not a contains"}, "value": {"type": "string", "description": "the field's value is exactly this"}, "checked": {"type": "boolean"}, "visible": {"type": "boolean", "description": "has a box and is not hidden"}, "enabled": {"type": "boolean"}, "focused": {"type": "boolean"}, "valid": {"type": "boolean", "description": "passes its own validation (required, type, pattern, min/max)"}, "url": {"type": "string", "description": "the address contains this"}, "title": {"type": "string", "description": "the title contains this"}, "has_text": {"type": "string", "description": "this text is on the page"}, "no_text": {"type": "string", "description": "this text is not on the page"}}}},
        {"name": "wait_for", "description": "Development mode. Wait until the page is in the state you expect, then carry on: for pages that load or answer asynchronously (a list that fills in, a streamed reply, a spinner that goes away). Every condition you give must hold at the same time; polled every 100 ms. Returns PASS with how long it took, or TIMEOUT listing which conditions were still not met and what the page showed instead, so a slow page and a broken page can be told apart. Conditions: has_text (appears), no_text (gone, e.g. a 'loading' or 'stop generating' label), url / title (contain), target + until (element present, gone, visible, hidden, enabled, disabled; target is testid, css or text as in click), quiet_ms (the readable text has not changed for that long: a streamed answer has finished, without knowing its wording), network_idle (no request in flight for 500 ms; a streamed fetch counts as in flight until it ends).",
         "inputSchema": {"type": "object", "properties": {"has_text": {"type": "string"}, "no_text": {"type": "string"}, "url": {"type": "string"}, "title": {"type": "string"}, "target": {"type": "object", "properties": {"testid": {"type": "string"}, "css": {"type": "string"}, "text": {"type": "string"}, "role": {"type": "string"}, "kind": {"type": "string"}, "nth": {"type": "integer"}, "within": {"type": "string"}}, "description": "one of testid, css, or text (its visible label) and/or role (ARIA role); optionally kind (button, link, input, toggle, select), nth (1-based, picks one of several) and within (a CSS selector: only inside a match of it)"}, "until": {"type": "string", "enum": ["present", "gone", "visible", "hidden", "enabled", "disabled"], "description": "what to wait for the target to be (default present)"}, "quiet_ms": {"type": "integer", "description": "the page text unchanged for this many ms"}, "network_idle": {"type": "boolean"}, "timeout": {"type": "integer", "description": "ms to wait at most (default 10000, max 60000)"}}}},
        {"name": "steps", "description": "Development mode. Run several tool calls in one round trip, in order: open, fill, click, wait_for, check ... Each step is {tool, ...that tool's own arguments}, e.g. {\"tool\":\"click\",\"target\":{\"text\":\"Save\"}}. It stops at the first step that fails (an error, a FAIL from check, a TIMEOUT from wait_for) and says which one and shows the page as it is then; the rest are not run. Steps before the last get one line each (where they landed, plus anything wrong the page did), the last one gets its full reply, so a long flow costs about as much as one step. The list is checked before anything runs. Not allowed inside: steps, screenshot, click_at, handoff. At most 30 steps and 180 s per call.",
         "inputSchema": {"type": "object", "properties": {"steps": {"type": "array", "items": {"type": "object", "properties": {"tool": {"type": "string", "description": "the tool to call"}}, "required": ["tool"], "additionalProperties": true}, "description": "the calls to make, in order"}}, "required": ["steps"]}},
        {"name": "evaluate", "description": "Development mode, your own hosts only (localhost, loopback, *.localhost, *.test, private network addresses, and hosts listed in AIB_DEV_HOSTS; refused anywhere else). Run a script in the page and return its value: read app state (a store, a global, a computed value) that is not on screen. Top-level await works and a returned promise is awaited. Strings come back as they are, everything else as JSON (DOM nodes, functions, Maps, Sets and cycles are described, not dropped). A script that throws or rejects is an error with its message and place. Reads and changes the real page, so use it for looking; do the clicking with click.",
         "inputSchema": {"type": "object", "properties": {"expression": {"type": "string", "description": "the script; the value of its last expression is returned, e.g. `localStorage.getItem('token') !== null` or `await fetch('/api/me').then(r => r.json())`"}, "timeout": {"type": "integer", "description": "ms to let it run and its promise settle (default 10000, max 25000)"}, "max_chars": {"type": "integer", "description": "cut the result after this many characters (default 4000, max 20000)"}}, "required": ["expression"]}},
        {"name": "emulate", "description": "Development mode. Change how the page is seen, connected and located, to test responsive layout, dark mode and weak networks: viewport (mobile, tablet, laptop, desktop, or width and height), color_scheme, reduced_motion, network (offline, slow-3g, fast-3g, 4g, none, or latency_ms and download_kbps), cpu_slowdown, geolocation, timezone, locale. What you do not mention stays as it was; reset clears everything. Stays in force across pages and new tabs until changed. With no arguments it reports what is in force. The reply says what the page actually sees (size, scheme, time zone ...). The user agent string stays the same (a phone size does not pretend to be a phone to the server). Call read afterwards to see the page at the new size.",
         "inputSchema": {"type": "object", "properties": {"viewport": {"type": "string", "enum": ["mobile", "tablet", "laptop", "desktop"], "description": "mobile 375x812 @3x touch, tablet 768x1024 @2x touch, laptop 1366x768, desktop 1280x800 (the default)"}, "width": {"type": "integer"}, "height": {"type": "integer"}, "scale": {"type": "number", "description": "device pixel ratio for width/height (default 1)"}, "mobile": {"type": "boolean", "description": "for width/height: touch and mobile layout"}, "color_scheme": {"type": "string", "enum": ["light", "dark", "auto"]}, "reduced_motion": {"type": "boolean"}, "network": {"type": "string", "enum": ["offline", "slow-3g", "fast-3g", "4g", "none"]}, "latency_ms": {"type": "number"}, "download_kbps": {"type": "number"}, "upload_kbps": {"type": "number"}, "cpu_slowdown": {"type": "number", "description": "1 = normal, 4 = four times slower (max 20)"}, "geolocation": {"type": "object", "properties": {"latitude": {"type": "number"}, "longitude": {"type": "number"}, "accuracy": {"type": "number", "description": "metres (default 10)"}, "off": {"type": "boolean", "description": "stop faking the location"}}, "description": "the place the page gets from navigator.geolocation; allowed on your own hosts only"}, "timezone": {"type": "string", "description": "IANA name such as Asia/Tokyo, or auto"}, "locale": {"type": "string", "description": "such as de-DE, or auto"}, "reset": {"type": "boolean", "description": "clear every setting first"}}}},
        {"name": "storage", "description": "Development mode, your own hosts only (localhost, loopback, *.localhost, *.test, private network addresses, and hosts listed in AIB_DEV_HOSTS). What the page keeps in the browser: cookies (flags, expiry), localStorage / sessionStorage, IndexedDB (databases, stores, record counts, a few keys) and Cache Storage / service workers. Values of names that look like secrets (token, session, password, key ...) are hidden unless reveal is true.",
         "inputSchema": {"type": "object", "properties": {"kind": {"type": "string", "enum": ["all", "cookies", "local", "session", "indexeddb", "caches"], "description": "default all; caches = Cache Storage and service workers"}, "contains": {"type": "string", "description": "only names containing this"}, "reveal": {"type": "boolean", "description": "show the values of secret-looking names too (for IndexedDB: the first record of each store)"}}}},
        {"name": "perf", "description": "Development mode. How the page performs, as numbers with a verdict: TTFB, FCP, LCP (and which element), CLS (and how many shifts), long tasks and blocking time, load times, request count and bytes by type, DOM node count, JS heap. CLS keeps adding up after load, so read it again after the interaction you care about.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "a11y", "description": "Development mode. A quick accessibility pass over the page as it is now: images without alt, buttons / links / fields without a name, missing lang or title, heading order, duplicate ids, positive tabindex, focusable content inside aria-hidden, zoom disabled, small click targets, low text contrast. Lists each problem with its impact, count and examples. Quick static checks, not a full audit.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "visual_diff", "description": "Development mode with pictures (AIB_VISION=1). Layout regression check without handing you the pictures: action=save keeps the page as the baseline `name` (in ./aib-baselines, or AIB_BASELINE_DIR); action=compare (default) says whether the page still matches it, and if not how much changed and where (regions in CSS px), and writes a picture with the changes marked in red next to the baseline. Use the same viewport (emulate) for both.",
         "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "baseline name: letters, digits, . _ - (like home-desktop)"}, "action": {"type": "string", "enum": ["compare", "save"], "description": "default compare"}, "full_page": {"type": "boolean", "description": "the whole page, not just the screen (capped at 16000 px high)"}, "threshold": {"type": "integer", "description": "largest colour difference (0-255) still counted as the same, default 6"}, "max_diff_percent": {"type": "number", "description": "pass when at most this percent of the pixels changed (default 0)"}}, "required": ["name"]}},
        {"name": "export_test", "description": "Development mode. Write what you have done in this session as a Playwright test (TypeScript), to keep as a regression test. Every action that worked is recorded as it happens: open, click, type, select, fill, upload, and the check and wait_for that passed (as expect assertions that retry), emulate settings; evaluate and other things that cannot be replayed come out as comments. Elements are located by what they are (test id, role and name), never by the element ids that change after every action; weak guesses (a CSS path, a name shared by several elements) are listed at the top. A password you typed is replaced by process.env.TEST_PASSWORD. Returns the script as text, or writes it to a file with save_to.",
         "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "the test's title (default 'recorded flow')"}, "from": {"type": "string", "enum": ["start", "last_open"], "description": "start = everything recorded (default); last_open = from the most recent open"}, "base_url": {"type": "string", "description": "an origin to cut from the addresses opened, giving test.use({ baseURL }) and relative paths"}, "clear": {"type": "boolean", "description": "forget what was recorded once exported"}, "save_to": {"type": "string", "description": "write the script to this file instead of returning it: a relative path inside the current folder ending in .spec.ts or .test.ts (like tests/login.spec.ts)"}, "overwrite": {"type": "boolean", "description": "replace save_to if it already exists (default: refuse)"}}}},
        {"name": "inspect", "description": "Development mode. Why an element does or does not take a click: its box and whether it is on screen, display / visibility / opacity / pointer-events / z-index, whether it is disabled (and by what), and which element is on top of it at the click point. Ends with a verdict. Every click already says so when something is wrong; use this to look closer or before clicking.",
         "inputSchema": {"type": "object", "properties": {"id": id}, "required": ["id"]}},
        {"name": "outline", "description": "List the headings of the current page with their sizes, numbered; then read section=N reads just that part. Use it on long pages.",
         "inputSchema": {"type": "object", "properties": {"budget": budget}}},
        {"name": "expand", "description": "Show a collapsed region (the 'expand region N' placeholders) from the current page.",
         "inputSchema": {"type": "object", "properties": {"region": {"type": "integer"}, "page": {"type": "integer"}, "budget": budget}, "required": ["region"]}},
        {"name": "handoff", "description": "Hand the current page to the USER in a visible browser window, for anything only a human should do: logging in (QR scan, password, SMS code), 2FA, captcha / human verification, payment confirmation. Never enter credentials or solve verifications yourself. Verification pages open a window automatically; for logins call this yourself. Afterwards tell the user what to do, wait until they say they are done, then call read. Logins persist in the profile between runs.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "resume", "description": "Call after the user says their step (login / verification) is done: closes the visible window and returns to the fast headless browser on the page the user ended on, keeping the login. Returns that page.",
         "inputSchema": {"type": "object", "properties": {"budget": budget}}},
        {"name": "scroll", "description": "Scroll the page like a user (real wheel events), so lazy-loaded content such as comments, infinite lists and images appears. Returns only what is now on screen; fixed/sticky headers and sidebars are left out.",
         "inputSchema": {"type": "object", "properties": {"direction": {"type": "string", "enum": ["down", "up", "top", "bottom"], "description": "default down"}, "amount": {"type": "number", "description": "screens to scroll for down/up (default 1; fractions like 0.5 allowed)"}, "budget": budget}}},
        {"name": "tab", "description": "Tabs. Links that open in a new tab (target=_blank, window.open) are followed automatically; use this to list tabs, switch to one, or close one. Returns the list, or the page of the tab you switched to.",
         "inputSchema": {"type": "object", "properties": {"action": {"type": "string", "enum": ["list", "switch", "close"]}, "index": {"type": "integer", "description": "1-based tab number from list"}, "budget": budget}, "required": ["action"]}},
        {"name": "click", "description": "Click an element by id. Returns page 1 of the updated page.",
         "inputSchema": {"type": "object", "properties": {"id": id, "budget": budget}, "required": ["id"]}},
        {"name": "type", "description": "Replace the value of a field by id (input, textarea, editable/rich-text area; date/time/colour/range inputs take their own format, e.g. date YYYY-MM-DD); optionally press Enter. Returns page 1 of the updated page.",
         "inputSchema": {"type": "object", "properties": {"id": id, "text": {"type": "string"}, "submit": {"type": "boolean"}, "budget": budget}, "required": ["id", "text"]}},
        {"name": "select", "description": "Choose an option (by visible text or value) in a select element; for a multiple select separate values with |. Custom dropdowns ([n combobox], read-only picker inputs) are not selects: use fill, which opens them, types to filter and clicks the option. Returns page 1 of the updated page.",
         "inputSchema": {"type": "object", "properties": {"id": id, "value": {"type": "string"}, "budget": budget}, "required": ["id", "value"]}},
        {"name": "fill", "description": "Fill several form fields in one call, without submitting. Each value goes the way its field takes it: text for inputs/textareas/editable areas, option text or value for selects and custom dropdowns (combobox or read-only picker input: opened, filtered by typing if it is searchable, and the matching option clicked; an array picks several in a multi-select; \"A / B / C\" walks a cascader level by level), true/false for checkboxes, radios and switches, a file path (or array of paths) for file inputs and upload/drop areas. Fields that fail are listed with the reason; the rest are still filled. Review the returned page, then click the submit button yourself. Fill in personal data only when the user gave it for this form.",
         "inputSchema": {"type": "object", "properties": {"fields": {"type": "array", "items": {"type": "object", "properties": {"id": id, "value": {}}, "required": ["id", "value"]}}, "budget": budget}, "required": ["fields"]}},
        {"name": "clear_site", "description": "Forget one site in this browser: delete its cookies (the site and its subdomains, which signs the user out there) and the data it stored (local storage, IndexedDB, caches). Only when the user asked for it, or with their agreement after you explained why (e.g. a site keeps showing a broken or stale state). One site per call; there is no 'clear everything' here.",
         "inputSchema": {"type": "object", "properties": {"site": {"type": "string", "description": "host, e.g. example.com"}, "reason": {"type": "string", "description": "why, in a few words (shown back)"}}, "required": ["site", "reason"]}},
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
    let target = json!({"type": "object", "description": "pick the element by what it is instead of by id, which changes after every action: one of testid (data-testid / data-test / data-cy), css (a selector), or text (its visible label; an exact match wins over a partial one) and/or role (an ARIA role: button, link, textbox, checkbox, radio, combobox, tab, menuitem ...; with text it is role and name); optionally kind (button, link, input, toggle, select ...), nth (1-based, in page order, when several match) and within (a CSS selector: only elements inside a match of it). More than one match without nth is an error that lists them.",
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
