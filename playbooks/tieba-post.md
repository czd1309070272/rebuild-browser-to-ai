# Playbook: post a thread on Baidu Tieba (stop before publishing)

Site: tieba.baidu.com. Written from one real run and verified once by a fresh agent (steps 1-5, 6 tool calls).
Labels may change, so match by meaning, not exact text. This note holds intent and rough shape only: no element ids (they change after every action), no credentials.

## Rules
- Never enter credentials. If the page asks for login, call `handoff`, tell the user what to do, wait for "done", then `resume`.
- The publish button (发布) is the last step. Never click it unless the user says so in chat for this exact post.
- Typed content comes from the user's request, never from this note.
- Use a large `budget` (about 20000) on `open`, `click` and `read`. The form is long and the default budget splits it, so its ids can land on page 2.

## Steps
1. **Open the forum page.** `open https://tieba.baidu.com/f?kw=<URL-encoded forum name>`.
   - Signed in if the page shows 我关注的吧 / 我常逛的吧. If not, do the login handoff (see Rules).
2. **Open the post form.** Click a button labelled 发贴. There are two (header and next to the board name); either works.
   - The form opens inline on the same URL, after the thread list. It shows `发布到吧 <forum>`, 版块分区 and then the fields.
3. **Fill title and body.** `type` into the editable whose placeholder mentions 贴子标题 (title, 5-31 characters) and the one whose placeholder mentions 正文 (body). The labels appear only as placeholders. Take ids from the latest page each time.
4. **Content declaration.** Under 内容声明 there are two independent toggles: 贴子含AI内容 and 贴子原创声明.
   - Set only what applies to the user's post. If you cannot tell whether it counts as AI content or original, ask the user.
   - Toggle with `fill {id, value: true}` or `click` on its id; confirm it then shows `checked`.
5. **Verify, then stop.** `read` the page and confirm the title and body text appear in their fields and the chosen declaration shows `checked`. Report this to the user and ask before publishing.
6. **(Only on explicit user go-ahead)** click 发布. Afterwards read the page to confirm the post appeared or report any error shown.
   - 版块分区 (e.g. 吧友互助 / 网络安全 / ...) was left unselected in the test run; whether it is required is unverified. If 发布 reports a missing section, ask the user which one.

## If something does not match
- A step's label is missing: read the whole page again, look for a near-synonym or a popup/overlay, and say what you found instead of guessing.
- A required field or declaration appears that is not listed here: fill what the user's request covers; otherwise stop and ask.
- Never click blindly to get past a mismatch.

## Update this note
After a run where a label or step differed, edit that step (one line). Keep it short.
