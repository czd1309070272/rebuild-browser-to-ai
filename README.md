# aib: a browser built for AI, not for people

一个给 AI 用的浏览器：把网页重构成紧凑的文本，每个可操作的元素带一个编号，AI 用 `click` / `type` / `fill` 这类工具直接操作，不需要看截图。

`aib` drives a real, installed Chrome or Edge through the DevTools Protocol, then rebuilds each page as compact text that a language model can read cheaply and act on by element id. It is served as an [MCP](https://modelcontextprotocol.io) server over stdio, so any MCP client (Claude Code, Claude Desktop, and others) can use it.

```
# Form test
http://127.0.0.1:8766/forms.html

Full name | [1 input text name="f_101" required]
Email     | [2 input email name="f_102" required]
Country   | [3 select name="f_103": -- | China | Japan | *United States]
Comments  | [4 textarea name="f_104"]
[5 toggle checkbox name="agree"] I agree to the terms
```

## Why

- **Text, not pixels.** A page becomes a few thousand characters of text with numbered controls, instead of an image the model has to look at and guess coordinates on.
- **Fast.** The page reformer runs in about 1 to 10 ms on pages with 1k to 20k DOM nodes. Page load dominates.
- **Generic.** It works from page structure (roles, input types, layout), not from per-site rules.
- **Human in the loop where it matters.** Logins, 2FA and human-verification pages are handed to the user in a visible window. The AI never types credentials or solves captchas.

## Requirements

- Rust (edition 2024, a recent stable toolchain)
- Chrome or Edge installed. Set `AIB_CHROME` to the executable if it is not found automatically.
- Developed and tested on Windows 11. Linux and macOS browser paths are included but less tested. The orphan-browser cleanup (a Windows job object) is Windows only.

## Build

```powershell
cargo build --release
```

The binary is `target/release/aib` (`aib.exe` on Windows). `.cargo/config.toml` limits cargo to 4 parallel jobs.

## Use it as an MCP server

Add it to your MCP client. For Claude Code, a project-level `.mcp.json` looks like this (use your own path):

```json
{
  "mcpServers": {
    "aib": {
      "command": "C:\\path\\to\\aib.exe",
      "args": ["mcp"]
    }
  }
}
```

### Tools

| Tool | What it does |
|---|---|
| `open` | Open a URL and return page 1 of the reformed page |
| `read` | Read another page of the document, or one section from `outline` |
| `outline` | List the page's headings with sizes, so `read section=N` can fetch just one part |
| `find` | Search the page (including collapsed regions) and return only matching lines |
| `expand` | Show a collapsed region (nav, aside, footer are collapsed by default) |
| `scroll` | Scroll like a user so lazy-loaded content appears |
| `click` | Click an element by id |
| `type` | Replace the value of a text field, input or rich-text editor; optional Enter |
| `select` | Choose an option in a `<select>` |
| `fill` | Fill several fields in one call: text, selects, custom dropdowns, checkboxes, radios, switches, file inputs |
| `upload` | Give files to a file input or an upload / drop area |
| `tab` | List, switch or close tabs (links that open new tabs are followed automatically) |
| `screenshot` | Only with `AIB_VISION=1` (for models that can look at pictures). The viewport with the id of every element on it drawn over it (`marks: false` for a plain one), or one element by `id` (canvas, undescribed image, icon-only control; the page is put back where it was). A picture never goes out alone: it comes with its page, section, the lines around it and what the page's own markup says about it (id, class words, icon name, the link it sits in). `grid: true` draws a coordinate grid (px from the picture's top-left corner) to read positions off for `click_at`. |
| `click_at` | Only with `AIB_VISION=1`. Click a point for what has no element id (a canvas, a map, a self-drawn control): `x`, `y` in viewport px, or from an element's top-left corner with `id`. Real mouse events. It answers with a picture that has a red cross where the click landed, so the model can check it hit what it meant to; out-of-range points are refused with the size. |
| `handoff` | Show the current page to the user in a visible window (login, 2FA, captcha, payment confirmation) |
| `resume` | Go back to automation after the user is done, keeping the login |
| `clear_site` | Forget one site: its cookies and stored data (only on the user's request) |

Element ids change after every action. Always use ids from the latest returned page.

### Page format

- Interactive elements appear inline as `[id kind: label]`, for example `[12 click: Sign in]`, `[3 input text name="q"]`, `[7 toggle checkbox: Remember me checked]`.
- Custom widgets are recognised by structure: hidden-input checkboxes and radios become `toggle`, searchable dropdowns and cascaders become `combobox`, upload and drop areas become `upload` / `dropzone`.
- Long pages are paginated by a character budget (`budget`, default 8000, or `AIB_BUDGET`).
- After an action the reply also lists what appeared on the page because of it.

## Browser modes and login

- **Headless** by default, which is fast.
- **Background**: a real window kept off-screen, used automatically for sites that are known to challenge headless browsers. The list is remembered in `%LOCALAPPDATA%\aib\headed-sites.txt`.
- **Visible**: used by `handoff`, so a person can finish a step.

aib keeps a **persistent browser profile** (`%LOCALAPPDATA%\aib\profile`), so logins survive between runs. You sign in yourself, either through `handoff` or ahead of time:

```powershell
aib login https://example.com/
```

If another aib process already holds the profile, a throwaway profile is used and the reply says so. `aib clear <site>` forgets one site, `aib clear` wipes the whole profile.

## Watch and evidence

- **Watch page.** `http://127.0.0.1:7777` (the next free port if taken) shows every tool call with before and after screenshots, the target element boxed, and the exact text the AI received. Loopback only. Screenshots are taken only while the page is open. `AIB_DASHBOARD_PORT=off` disables it.
- **Evidence trail.** After every action that changes the page, aib saves a screenshot and one log line to `%LOCALAPPDATA%\aib\evidence\<start>-<pid>\` (`0001-open.jpg`, ..., `log.jsonl`). None of it is sent to the AI. Typed text is never logged, only its length. Folders older than 14 days are deleted at startup.

## Command line

```
aib <url> [--json]      print the reformed page and timings
aib mcp                 run the MCP server
aib login [url]         open the saved profile in a window to sign in
aib clear [site] [-y]   forget one site, or the whole profile
```

## Configuration

| Variable | Meaning |
|---|---|
| `AIB_CHROME` | Path to the Chrome / Edge executable |
| `AIB_VISION=1` | The model can look at pictures: offer `screenshot`, load pictures in the headless view, and mark what only a picture shows (`[3 canvas ...]`, `[5 image 300x150: no description]`, `[7 click: icon only]`). Off by default: the text view is the only view and no hint mentions a screenshot |
| `AIB_PROFILE` | `temp` for a throwaway profile, or a directory to use instead of the default |
| `AIB_HEADED=1` | Start visible instead of headless |
| `AIB_HEADED_SITES` | File listing hosts that need a window, or `off` |
| `AIB_AUTO_HANDOFF=off` | Report a verification page but do not pop up a window (unattended runs) |
| `AIB_BUDGET` | Default characters per page of output |
| `AIB_QUIET_MS` | How long the DOM must stay unchanged before a snapshot (default 150) |
| `AIB_DASHBOARD_PORT` | Watch page port, or `off` |
| `AIB_EVIDENCE` | `off`, or a directory for the evidence trail |

## Playbooks

[`playbooks/`](playbooks) holds short, plain-text notes that describe a site flow by intent and rough shape (no element ids, no credentials), so an AI can follow it faster the second time and adapt when a button changes. Example: [`tieba-post.md`](playbooks/tieba-post.md). A playbook never authorises a final publish, payment or send: that always needs the user's go-ahead.

## Tests

Unit tests run with `cargo test`. The end-to-end test suite (Python scripts that drive `aib mcp` over stdio against local test pages) is kept out of this repository.

## Safety rules the tool is built around

- The AI never enters credentials or solves verifications. It hands the page to the user.
- Publishing, sending, buying and deleting need the user's explicit go-ahead.
- Evidence and watch data stay on the local machine.

## License

No license has been chosen yet; all rights reserved until one is added.
