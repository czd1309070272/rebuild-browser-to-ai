# aib：给 AI 用的浏览器

把网页重构成紧凑的文本，每个可操作的元素带一个编号，AI 用 `click` / `type` / `fill` 等工具按编号操作，不用靠截图猜坐标。遇到只有图片才看得清的东西（自绘控件、图表、地图），可以打开视觉能力，让会看图的模型直接看图、按坐标点。

`aib` is a browser for AI agents. It drives an installed Chrome or Edge over the DevTools Protocol, rebuilds each page as compact text with numbered controls, and exposes it through the CLI or as an [MCP](https://modelcontextprotocol.io) server over stdio (Claude Code, Claude Desktop and any other MCP client). For models that can look at pictures, an opt-in vision mode adds numbered screenshots and click-by-coordinate for self-drawn pages.

```
# Form test
http://127.0.0.1:8766/forms.html

Full name | [1 input text name="f_101" required]
Email     | [2 input email name="f_102" required]
Country   | [3 select name="f_103": -- | China | Japan | *United States]
Comments  | [4 textarea name="f_104"]
[5 toggle checkbox name="agree"] I agree to the terms
```

[架构与目录树](docs/architecture.md) · [维护约定](AGENTS.md) · [插件使用](docs/plugins.md) · [插件设计草案](docs/plugin-architecture.md)

## 特点

- **文本优先。** 一个页面变成几千字符的文本，控件带编号；默认不需要图片。
- **快。** 页面重构在 1 万个 DOM 节点量级上约 1 到 10 ms，耗时主要在页面加载。
- **通用。** 依据页面结构（角色、输入类型、布局），没有针对某个网站的规则。
- **关键处交给人。** 登录、二次验证、人机验证会转到可见窗口由用户完成。AI 不输入凭据，也不破解验证码。
- **视觉可选。** 设置 `AIB_VISION=1` 后才提供截图和按坐标点击；不设置时没有这些工具，也没有任何提到截图的提示。

## 安装

需要：

- Rust（edition 2024，较新的 stable）
- 已安装的 Chrome 或 Edge；找不到时用 `AIB_CHROME` 指向可执行文件
- 主要在 Windows 11 上开发和测试。Linux、macOS 的浏览器路径已包含但测得较少；孤儿浏览器进程的清理用到 Windows 作业对象，仅限 Windows

```powershell
cargo build --release
```

产物是 `target/release/aib`（Windows 上是 `aib.exe`）。`.cargo/config.toml` 把 cargo 限制为 4 个并行任务。

直接用 CLI 即可操作页面，无需注册 MCP。

```powershell
.\target\release\aib.exe --session demo open https://example.com
.\target\release\aib.exe --session demo read
.\target\release\aib.exe --session demo stop
```

## 作为 MCP 服务使用

在 MCP 客户端里添加（路径换成你自己的）。Claude Code 的项目级 `.mcp.json`：

```json
{
  "mcpServers": {
    "aib": {
      "command": "C:\\path\\to\\aib.exe",
      "args": ["mcp"],
      "env": { "AIB_VISION": "1" }
    }
  }
}
```

`env` 一行只在你的模型能看图时才加；纯文本模型去掉它即可。改完配置要重新加载 MCP 才生效。

## 工具

| 工具 | 作用 |
|---|---|
| `open` | 打开 URL，返回重构后页面的第 1 页 |
| `read` | 读文档的其他页，或 `outline` 里的某一节 |
| `outline` | 列出标题和大小，配合 `read section=N` 只取一部分 |
| `find` | 在页面（含折叠区域）里搜索，只返回匹配的行 |
| `expand` | 展开折叠区域（导航、侧栏、页脚默认折叠） |
| `extract` | 把一个 `<table>`（`read`/`open`/`find` 标出的 `table` 元素）按行列读出来，而不是混在正文里；长表格自己翻页，列数比表头少的行会标注，不悄悄错位（`colspan`/`rowspan` 不展开） |
| `scroll` | 像用户一样滚动，让懒加载内容出现 |
| `click` | 按编号点击 |
| `type` | 替换输入框、文本域或富文本编辑器的内容，可选回车 |
| `select` | 选择 `<select>` 的选项 |
| `fill` | 一次填多个字段：文本、下拉、自定义下拉、复选框、单选、开关、文件 |
| `upload` | 给文件输入或上传、拖放区域提供文件 |
| `media` | 列出页面的图片、视频、音频（编号、尺寸、alt、地址）；`save_to` 存成文件（带页面自己的 cookie），只在用户要求时存 |
| `tab` | 列出、切换、关闭标签页（新开的标签页会被自动跟随） |
| `handoff` | 把当前页面交给用户，在可见窗口里完成登录、二次验证、验证码、支付确认 |
| `resume` | 用户做完后回到自动化，保留登录态 |
| `clear_site` | 清除一个站点的 cookie 和存储数据（仅在用户要求时） |
| `remember` | 站点记忆：把一个元素怎么找（和/或一句经验笔记）记在当前站点（host）名下，同名再记会覆盖这次给的那部分，保留另一部分 |
| `recall` | 读回站点记忆：带名字就把定位器在当前页面重新解析成元素编号，连同笔记一起返回；不带名字列出这个站点记住的全部。定位器连续几次解析失败会自动被忘掉 |
| `forget` | 删掉一条站点记忆 |
| `forget_site` | 清空当前站点记住的全部；只删一条用 `forget` |
| `screenshot` | 仅 `AIB_VISION=1`。见下 |
| `click_at` | 仅 `AIB_VISION=1`。见下 |
| `console` | 仅 `AIB_DEV=1`。页面打印和抛出的内容：控制台消息和未捕获错误，附文件和行号。可按 `level`、`contains` 过滤，`new` 只看上次之后的 |
| `check` | 仅 `AIB_DEV=1`。不看图的断言：对元素（`id`）查 `text`、`value`、`checked`、`visible`、`enabled`、`focused`、`valid`，对页面查 `url`、`title`、`has_text`、`no_text`。每条返回 PASS 或 FAIL，FAIL 带实际值 |
| `inspect` | 仅 `AIB_DEV=1`。为什么点不了：元素的盒子、是否在视口内、`pointer-events` 等样式、是否被禁用、被哪个元素盖住，最后给结论 |
| `wait_for` | 仅 `AIB_DEV=1`。等页面进入预期状态再继续：`has_text`、`no_text`、`url`、`title`、`target` + `until`、`quiet_ms`（文字这么久没变，流式回复结束了）、`network_idle`。多个条件须同时成立；返回 PASS 和用时，超时列出哪些没满足 |
| `steps` | 仅 `AIB_DEV=1`。一次提交一串调用（每步 `{tool, …该工具的参数}`），按顺序执行，遇到失败（报错、`check` 的 FAIL、`wait_for` 的 TIMEOUT）就停，并说明在第几步、当时页面是什么样。最后一步给完整回复，前面每步只有一行。执行前先检查整个列表；最多 30 步、180 秒 |
| `evaluate` | 仅 `AIB_DEV=1`，且只在自己的主机上（`localhost`、回环、`*.localhost`、`*.test`、私有网段、`AIB_DEV_HOSTS`），其他站点拒绝。在页面里跑一段脚本并返回值，用来读界面上看不到的应用状态（store、全局变量、localStorage）。支持顶层 `await`，返回的 promise 会等；字符串原样返回，其余是 JSON（DOM 节点、函数、Map、Set、循环引用都有描述，不会失败）；抛错或 reject 返回错误信息和位置；`timeout` 默认 10 秒，最多 25 秒 |
| `emulate` | 仅 `AIB_DEV=1`。改变页面看到的环境：`viewport`（mobile / tablet / laptop / desktop，或 `width`+`height`）、`color_scheme`、`reduced_motion`、`network`（offline / slow-3g / fast-3g / 4g，或 `latency_ms`+`download_kbps`）、`cpu_slowdown`、`geolocation`、`timezone`、`locale`。没提到的保持原样，`reset` 全部清除；对后续页面和新标签页一直有效。回复里写明页面实际看到了什么（尺寸、配色、时区…）。不改 User-Agent |
| `export_test` | 仅 `AIB_DEV=1`。把本次会话里成功的操作导出成 Playwright 脚本（`name`、`from`=`start`/`last_open`、`base_url`、`clear`；`save_to` 直接写到当前目录内的 `*.spec.ts` / `*.test.ts`，已存在时拒绝，`overwrite=true` 才替换）。定位器优先 test id，其次角色+名称、placeholder、id，最后才是 CSS（标为不稳）；`check` / `wait_for` / `visual_diff` 只有通过的才写入；密码一律写成 `process.env.TEST_PASSWORD`，值不会进脚本 |
| `storage` | 仅 `AIB_DEV=1`，且只在自己的主机上。cookie（含 flags）、localStorage、sessionStorage、IndexedDB（库、仓库、记录数、前几个 key）、Cache Storage 和 service worker（`kind=indexeddb` / `caches`）；名字像 token / secret / password / session 的值默认隐藏，`reveal=true` 才显示；可按 `kind`、`contains` 过滤 |
| `perf` | 仅 `AIB_DEV=1`。TTFB、FCP、LCP、CLS（标 good / needs improvement / poor）、按类型的请求数和字节、DOM 节点数、JS 堆 |
| `a11y` | 仅 `AIB_DEV=1`。静态无障碍检查（图片 alt、控件名称、语言、标题、层级、重复 id、tabindex、目标尺寸、对比度），按影响程度排序；不是完整审计 |
| `visual_diff` | 仅 `AIB_VISION=1` 且 `AIB_DEV=1`。与基线图比对，只报告变了的百分比和区域（CSS px），不返回图片；`action=save` 存基线（默认 `./aib-baselines`，可用 `AIB_BASELINE_DIR`），`full_page`、`threshold`、`max_diff_percent`；变化处标红写到 `<name>.diff.png` |
| `network` | 仅 `AIB_DEV=1`。页面发出的请求：方法、地址、状态、耗时、大小，失败的标 `!!`。带 `id` 看单个请求的完整头部（密钥已隐藏）和响应体（仅限自己的主机） |

操作时以最近一次返回的页面和变化行为准。控件隐藏后，原编号暂时不可用。

## 开发模式（`AIB_DEV=1`）

给开发者的 AI 测自己写的网页用，目的是不靠"截图再点击"就能知道页面有没有出问题：

- **每次回复都带一段 `[dev]`**：自上一条回复以来，页面抛了什么错、哪些请求失败了（方法、路径、状态码、耗时）；一切正常时只有一行 `no new errors`。
- **`console` 和 `network`** 看细节，包括单个请求的响应体。
- **按"是什么"定位**：`click`、`type`、`select`、`upload`、`inspect`、`check`（`fill` 每个字段）可以用 `target` 代替 `id`：`{"testid": "submit"}`、`{"text": "Sign in", "kind": "button"}`、`{"css": "li:last-child button"}`、`{"role": "button", "text": "Delete", "within": "#card-b"}`（`role` 是 ARIA 角色，`within` 是只在其中查找的 CSS 选择器；`wait_for` 的 `target` 也支持），重名时加 `nth`。每次对当前页面重新解析，重渲染后编号变了也找得到；多个匹配又没给 `nth` 时报错并列出候选。
- **异步页面用 `wait_for`**：等加载提示消失、列表出现，或用 `quiet_ms` 等流式回复结束，不用固定睡眠。
- **一串操作用 `steps`**：`[{open}, {click}, {check}, …]` 一次提交一次返回，前面的步骤每步一行（落在哪、页面有没有报错），失败就停在那一步，并附上当时的页面，不用再追问"现在什么样"。
- **读应用状态用 `evaluate`**（仅自己的主机）：`evaluate expression="localStorage.getItem('token') !== null"`、`await fetch('/api/me').then(r => r.json())`。它能读页面能读的一切，所以只对你自己的开发服务开放，别人的网站一律拒绝。
- **测响应式和弱网用 `emulate`**：`emulate viewport=mobile color_scheme=dark network=slow-3g`，设置一直有效直到改掉。回复里写"页面看到的是 375x812、深色、…"；页面缺少 `<meta name="viewport">` 时会提示，因为手机会按 980 px 宽排版再缩小，移动端样式不会出现。
- **留下回归测试用 `export_test`**：探索完调用一次，得到可直接放进 Playwright 项目的脚本。
- **审计用 `storage`、`perf`、`a11y`**：看存储（密钥类的值默认隐藏）、性能指标和无障碍问题；`visual_diff` 用基线图查布局回归，只报告变化的区域。
- **点不了会说原因**：每次 `click` 之后，如果元素被禁用、被遮挡、`pointer-events:none`、隐藏或在视口外，回复里会说明是哪一种、遮挡的是谁。`inspect` 看细节。
- **`check`** 把"看起来对不对"变成确定的判断：`check id=5 value="a@b.com"` 不对时直接回 `actual "a@b.c"`，不用截图。
- 自己主机上的 fetch / XHR / 文档请求，响应体在请求完成时就保存了（最近 60 条），页面跳转之后 `network id=N` 仍能看。
- 响应体只对"自己的主机"开放：`localhost`、回环地址、`*.localhost`、`*.test`、私有网段，以及 `AIB_DEV_HOSTS`（逗号分隔）里列出的。`Authorization`、`Cookie` 等头一律隐藏。
- 默认关闭：不记录任何东西，也没有这两个工具。设置它会在每个标签页上启用 `Runtime` 和 `Log` 事件，部分网站能察觉，所以只在测自己的页面时开。

### 页面格式

- 可操作元素以 `[编号 类型: 标签]` 内联出现，例如 `[12 click: Sign in]`、`[3 input text name="q"]`、`[7 toggle checkbox: Remember me checked]`。
- 自定义控件按结构识别：隐藏 input 的复选框和单选成为 `toggle`，可搜索下拉和级联选择成为 `combobox`，上传和拖放区成为 `upload` / `dropzone`。
- 长页面按字符预算分页（`budget`，默认 8000，或 `AIB_BUDGET`）。
- 操作之后，回复还会列出因此出现在页面上的新内容。
- 同页中仍在 DOM 里的元素通常沿用原编号。隐藏的控件不可操作，AIB 最多为 512 个暂时隐藏的节点保留编号。页面重建一整组同类型、同标签的控件时，AIB 按文档顺序分配原编号。如果只替换其中一部分，新节点使用新编号。同名行重排后请核对行内容，切换标签页或重新打开页面后请重新读取编号。
- 在识别出的搜索框或联想输入框中，`type` 会监听结果区域的变化，最长监听 600 毫秒，之后仍有常规页面稳定等待。`result area changed` 只表示观察到变化，结果可能还在加载。`no result update observed` 表示未观察到更新，必要时再用 `read` 核对。带提交的输入跳过此监听，批量 `fill` 仅对最后一项文本输入尝试监听。
- 点击复选框、单选框或开关后，回复会报告原控件的当前状态。若原节点已被移除，可能显示 `state unavailable`，此时应先核对页面再决定是否重试。
- 点击、输入、选择、填表、上传之后，如果页面没有跳转，回复只含有变化的行（没变的行连同编号都与之前一致），页面没变则只有一行说明；页面很小、变化过半、行的顺序变了或发生跳转时，仍给整页。`read` 随时给整页。`AIB_ACTION_DIFF=off` 关闭，一律给整页。只有查询串变了（筛选、`?compare=`）也算同一页：编号保持，只给变化的行。变化发生在折叠区里会提示 `expand N`；弹窗（`dialog`、`aria-modal`）不折叠，页面文字里以 `-- modal dialog ... --` 开头，关掉时回复一行 `[modal dialog ... closed]`。点击被弹层挡住时，回复末尾说明挡在上面的是什么（不需要开发模式）。

## 视觉模式（`AIB_VISION=1`）

是否开启是部署事实，不是模型自己声明的：由运行这个 MCP 的人设置环境变量。关闭时没有 `screenshot` / `click_at` 工具，无头浏览器也不加载图片以求更快。开启后：

- **页面里会标出只有图片才看得见的东西。** `[3 canvas 400x200: not available as text; look at it with screenshot id=3]`、`[5 image 300x150: no description]`、`[7 click: icon only (share)]`。图标按钮会尽量用页面自己的标记（图标名、类名）说出它大概是什么。
- **`screenshot`。** 不带 `id`：整个视口，所有元素的编号画在各自位置上（蓝色链接、红色按钮、橙色图片和画布、绿色其他），看到的和能点的一一对应。带 `id`：只截这一个元素，页面事后会滚回原位。`grid: true` 叠加坐标网格，数字就是 `click_at` 要用的坐标；`marks: false` 去掉编号。
- **图片从不单独出现。** 每张图都带上下文：页面标题和地址、所在小节、前后几行文字、页面标记里关于它的信息（id、类名、图标名、所在链接）。自绘控件和没有 alt 的图片不会让模型一头雾水。
- **`click_at`。** 给没有编号的东西用（画布、地图、自绘控件）：`x`、`y` 为视口像素，传 `id` 时则是相对该元素左上角。发送真实鼠标事件，然后返回一张在落点画了红十字的图，模型能自己核对有没有点中。超出范围的坐标会被拒绝并告知实际尺寸。能用编号点的，仍然优先用 `click`。

## 浏览器模式与登录

- **无头**（默认），最快。
- **后台**：已知会拦截无头浏览器的站点，自动改用一个放在屏幕外的真实窗口。名单记在 `%LOCALAPPDATA%\aib\headed-sites.txt`。
- **可见**：`handoff` 使用，让人完成一步。

aib 使用**持久的浏览器配置目录**（`%LOCALAPPDATA%\aib\profile`），登录态可以跨次保留。登录由你自己完成：通过 `handoff`，或提前运行：

```powershell
aib login https://example.com/
```

如果另一个 aib 进程已占用这个配置目录，会改用临时目录，并在回复里说明。`aib clear <site>` 清除一个站点，`aib clear` 清空整个配置目录。

## 操作后回读

连续填表时，用 `aib type 12 示例 --after-read` 在一次请求中执行操作、等待页面稳定、重新取快照并返回第 1 页。下一步从这份回复定位控件。适用于 `click`、`click-at`、`type`、`press`、`select`、`fill` 和 `upload`。MCP 对应 `after_read: true`。不加参数沿用原差异输出。

回复仍受 `--budget`、分页和折叠限制。目标没出现时先检查是否折叠或分页。等待异步结果、人工接管后或提交前用 `aib read --fresh`（MCP 的 `fresh: true`）强制取新快照。校验结果不明时不要重放上一步。远程使用时需同时更新客户端、服务端和会话进程。

## 截图加速

Windows MSVC 版在有窗口且有可用硬件显卡时优先用 Windows Graphics Capture（WGC）截取网页视口。无头模式、无可用硬件的云电脑、窗口最小化、视口模拟或捕获失败时自动走 CDP。元素截图和视觉对比仍走 CDP。首次启动捕获有开销，连续截图可复用会话。

在启动会话前设置 `AIB_CAPTURE=cdp` 可强制使用 CDP，`AIB_CAPTURE_TRACE=1` 可在会话守护进程日志中查看截图后端和耗时（微秒）。Windows MSVC 构建需 C++17 和带 C++/WinRT 的 Windows SDK（已测 10.0.19041）。

## 留痕

- **回看证据。** `aib evidence list` 按启动时间倒序返回最近 40 个有记录的任务（一次浏览器运行对应一个任务，可能包含多条指令）。`aib evidence list <任务ID>` 按步骤列出有图的记录，跳过未截图的步骤，超大日志只读最近 2000 行。两层均返回 JSON，不含图片、网址或输入参数。用 `aib evidence get <图片ID>` 将单张 JPEG 保存到本机 daemon/shots，追加 `--json` 可获取 base64。ID 原样使用，例如 `1797483978-4688:0003-click`。支持 `--remote NAME`，无需启动浏览器。范围按证据目录划分，`--session` 不隔离历史。只在获得授权后查看。
- **证据记录。** 每次改变页面的操作之后，aib 把截图和一行日志存到 `%USERPROFILE%\.aib\evidence\<启动时间>-<pid>\`（`AIB_HOME` 可改根目录）。默认不会自动向 AI 发送截图。输入参数中的文本只记长度，截图可能包含敏感内容。超过 14 天的目录在启动时清理。默认开启，启动时 `AIB_EVIDENCE=off` 关闭；运行中可以随时切换：`aib evidence off` / `aib evidence on` / `aib evidence`（看状态和文件夹），MCP 里是 `evidence` 工具。
- **页面冻结后自动恢复。** 页面死循环、浏览器崩溃或被关掉时，这一步会报错，浏览器被关闭；下一条命令自动起一个新浏览器，回到冻结前的那一页，cookie、已输入的字段、选择、滚动位置都放回去，回复开头说明做了什么。点击、输入这类按编号操作的命令不会在新页面上执行（编号是新的），回复里是新页面的内容，从中重新选。
- **动画走完再动。** 页面自己的有限动画和过渡（菜单滑入、对话框淡入）还在播放时，操作后的等待会等它们结束（最多 0.7 秒），避免在半路点击、取页面。无限动画（转圈）不等。
- **站点记忆。** `remember`/`recall`/`forget`/`forget_site` 存在 `<AIB_HOME>/memory/<host>.json`，按站点的 host 分文件；本机、私有网段这类开发主机按 `host:port` 分（不同端口通常是不相关的项目），公网站点不分端口。单站点最多记 50 条，超了按最久没用到的自动挤掉；一条定位器连续解析失败几次会自动遗忘，不用靠手动清理。

## 控制另一台电脑的浏览器（`aib serve` / `--remote`）

在要被控制的电脑上装一个小服务端，本机用同样的命令去控制它的浏览器。

**被控制的电脑**（需要装有 Chrome 或 Edge，和 `aib.exe`）：

```
aib serve --install      # 开机自启（登录后在后台跑），同时给出防火墙提示
aib serve                # 现在就前台启动，窗口里会打印令牌和连接命令
aib serve --show         # 只看令牌和连接命令，不启动
```

也可以把 `aib.exe` 和 [`scripts/install-aib-server.ps1`](scripts/install-aib-server.ps1) 放在一起，在那台电脑上运行这个脚本：复制到 `~\.aib\bin`、设为开机自启并立刻启动，不需要管理员权限。默认监听 `0.0.0.0:7799`，必须带令牌，只接受内网地址（`--allow private`：10.x、172.16-31.x、192.168.x、本机、Tailscale 的 100.64.x）；`--allow 192.168.1.0/24,203.0.113.7` 限定得更窄，`--allow any` 不限（不建议）。`--listen`、`--token` 可改；`--regen-token` 换一个新令牌。

**控制它的电脑**：

```
aib remote discover                              # 列出同一局域网内通告服务的 AIB 设备
aib remote add pc2 192.168.1.20:7799 <令牌>     # 服务端启动时会打印这一行
aib --remote pc2 open https://example.com        # 之后和本机一样用，浏览器在 pc2 上
aib --remote pc2 status | aib --remote pc2 stop --all
aib mcp --remote pc2                              # MCP 也一样：Claude 控制的是 pc2 的浏览器
aib remote list | remove pc2 | ping pc2
```

发现通过 mDNS 工作。IPv4 局域网监听启动成功后会通告服务；仅监听回环时不通告。每次查询约 3 秒，按服务端 AIB 数据目录保存的设备 ID 合并多网卡和重复通告，同名设备分别列出。发现只列出地址，配对仍使用服务端提供的令牌。

Windows 被控端已有受信任的 SSH 连接时，启动器支持「一键配对」。在控制端 AIB 数据目录的 `trusted-ssh.json` 中，以设备 ID 为键配置 SSH 的 `config`（绝对路径）与 `alias`。连接需支持密钥登录并已验证主机密钥。扫描只列出设备；点击配对后通过 SSH 核对 ID、读取凭据与服务地址。后续浏览器控制仍走原有的 AIB 连接。

说明：
- 服务端只是一道带令牌的门：它把请求交给那台电脑自己的会话（没有就启动一个），别的什么都碰不到。开发模式、截图模式取决于服务端启动时的环境变量（`AIB_DEV`、`AIB_VISION`）；写文件的命令（`media --save-to`、`export-test`）写在**那台电脑**上。
- **普通 TCP 直连没有加密**：令牌和页面文字在局域网里能被抓包看到。可信的内网问题不大；要更稳就走 SSH 隧道或 Tailscale，`aib remote add` 指向隧道的地址即可。
- 拿到令牌的人可以控制那台电脑上浏览器会话里的一切（包括保存的登录），所以只在你要用的时候开，令牌不要外传，用不到时 `aib serve --uninstall` 并关掉进程。
- 证据记录在被控制的那台电脑上。

### SSH 只读代理（Windows 执行端）

云电脑已有配对客户端时，只需在本机运行启动器。进入「远程 → 添加 SSH 只读代理」，填入本机设备名、可信 SSH 配置绝对路径、SSH 别名、云端设备名、云端 CLI 和客户端数据目录。也可执行以下命令（路径为示例）。

```powershell
aib remote proxy cloud "$HOME\.ssh\cloud.conf" cloud-host paired-pc 'C:\AIB\aib.exe' 'C:\AIB\Client'
aib remote ping cloud
aib --remote cloud status
```

先验证 SSH 主机指纹和非交互登录。云端 CLI 须支持 `remote __read`。在「远程 → 查看证据」选择运行记录和步骤，截图按需缓存在本机 `AIB_HOME/remote-cache`。仅在获准查看远端会话、记忆和证据的电脑上使用。删除设备不会清除已下载图片。只读限制作用于 AIB 代理，不改变 SSH 账号权限。该连接无需 TCP 转发或将云端 AIB 令牌复制到本机，不能通过它操作浏览器、停止会话或切换证据。删除后可用新的设备名重新配置。

### 托管 OpenSSH 连接

在控制端使用系统 OpenSSH，远端保持原有的 `aib serve`。先配对设备，再在启动器「远程 → 连接设置」填写局域网和公网的 SSH 配置文件绝对路径、主机别名及远端 AIB 端口。两条线路都经 SSH，公网入口可使用已有的 FRP 映射。请先分别核实两个别名指向同一台电脑并固定主机公钥，只使用自己管理的配置，避免额外的端口转发和本地命令。密钥由 OpenSSH 管理，登录需支持非交互认证。

也可以在控制端运行以下命令。两个别名可写在同一份文件里。

```powershell
$cfg = "$HOME/.ssh/config"
aib remote tunnel pc2 $cfg pc2-lan $cfg pc2-public 7799
aib remote ping pc2
aib --remote pc2 status
aib remote tunnel pc2 status
```

- 启用后首次连接或重启后的第一次请求会启动后台管理进程。关闭启动器不影响连接。局域网不可达时改走公网，公网工作期间约每 15 秒尝试切回局域网。两条线路均不可达时按退避间隔重试，最长 30 秒。身份校验失败会暂停尝试，核实指纹或令牌后再重连。
- `aib remote tunnel pc2 pause` 暂停连接，`resume` 恢复，`reconnect` 主动重建。暂停、重连、删除前请结束正在执行的任务。`off` 移除托管并恢复原始地址，原地址为手动转发端口时仍需自行维护转发。仅在确认原地址可信后使用。
- 只恢复传输连接。若操作发出后丢失应答，先回读业务状态，避免重复提交。浏览器会话仍遵循远端自己的空闲超时。

## 启动器（`aib-launcher.exe`）

不想敲命令时用的窗口：双击 `aib-launcher.exe`（和 `aib.exe` 放在同一个文件夹里，或在“接入”页填 aib 的路径）。它是 `aib` 命令行的图形外壳，通过共享配置和 `aib` 命令管理浏览器。

- **插件**：按插件展示当前版本、权限与验证记录。展开版本历史可比较、切换或回滚。参见 [插件开发指南](docs/plugins.md)。
- **会话**：列出正在运行的会话（独立浏览器），一键关闭、新建；每个会话可以切换它的证据记录。
- **远程**：列出你添加的别的电脑（在线与否、上面的会话，可以关会话、起新会话），添加和删除电脑；另一块把这台电脑变成被控制端：看服务是否在运行、令牌和给对方的连接命令、启动服务、设为开机自启、换新令牌。
- **记忆**：AI 用 `remember`/`recall` 在各个站点下记住的定位器和经验笔记，本机的直接读文件，别的电脑的通过它的服务取，分开显示、按电脑标注，不会混在一起；只读，看一眼而已。
- **选项 → 网页访问 → 域名白名单** 默认关闭。开启且为空时无法启动浏览器，已有会话也无法继续访问网页。粘贴网址只保存域名，同域的所有路径和端口都可访问。关闭后恢复自由访问并保留名单。
- 例如添加 `retail-wecom-uat.shell.com.cn` 只允许该主机。`*.example.com` 允许各级子域名，不含 `example.com` 本身。跨域登录、重定向和嵌入页面需要单独放行对应域名。
- 规则由执行电脑读取，对新版会话的下一次操作或文档请求生效，不关闭已经打开的窗口。只管网页导航和 AIB 页面操作，不限制图片、脚本或 API 请求，也不限制允许网站内的提交等操作。部署时需另行限制配置文件写权限。
- **选项 → 操作速度** 控制执行电脑上共用同一 AIB 数据目录的会话。点击切换四档，保守每秒 5 次、标准每秒 10 次（默认）、快速每秒 20 次、极速不限速。升级前已保存的自定义上限会保留到下次选档。从下一次操作或下一批起生效，无需重启。CLI 和插件不能通过命令参数提速。
- 点击、按键、滚动、上传、选择和整段输入按动作计，填表逐字段计，插件批量选择逐项计。限速是上限，实际速度还取决于页面响应。读取、截图和导航不计，开发模式下自行执行的脚本不受此机制约束。远程操作需在执行电脑上设置。
- **其他选项**：可见窗口、开发模式、截图模式、临时配置（不保存登录）、证据记录、空闲关闭时间。改动对之后新建的会话生效，保存在 `%APPDATA%\aib-launcher\config.json`。
- **接入**：按选项生成 Claude Code 的 `claude mcp add` 命令和 Claude Desktop 的 MCP 配置，一键复制；把 `aib-cli`、`aib-mcp` 两个 skill 装进 `~/.claude/skills`（路径换成这台电脑上的 `aib.exe`；已有且不同的文件要点“更新”才会覆盖）。
- **证据**：每次运行的步骤列表和每一步的截图。**日志**：各会话后台进程的日志。

构建：`cd launcher && cargo build --release`（独立的 crate，窗口库较重，不影响主程序的编译）。启动器要的两个 skill 的原文在 [`skills/`](skills)，修改 skill 时这里的副本要一起改。`AIB_LAUNCHER_SHOT=文件.png`（可加 `AIB_LAUNCHER_TAB=0..8`）让启动器把自己的窗口存成图片后退出，用来检查界面。

## 命令行

```
aib <url> [--json]      打印重构后的页面和耗时（一次性，不保留浏览器）
aib mcp                 运行 MCP 服务
aib login [url]         用保存的配置目录开一个窗口登录
aib clear [site] [-y]   清除一个站点，或整个配置目录
```

### 页面命令（与 MCP 并存）

不想让工具定义占上下文，或想用管道过滤输出时，可以直接在命令行里操作页面。回复的文本、编号、变化行都与 MCP 完全相同，因为两者共用同一套实现；MCP 照常可用，两种方式可以同时存在。

```
aib open <url>                  打开页面
aib read [--page N] [--section N]
aib find <文字>                 只给包含它的行
aib outline                     标题列表
aib expand <region>             展开折叠区
aib extract <id> [--page N]     把 [N table: ...] 标记的表格按行列读出来，不混在正文里（id 来自 read/open/find）
aib click <id>
aib type <id> <文字> [--submit] 替换输入框的值（文字写 - 则从标准输入读）
aib select <id> <选项>
aib fill <id>=<文字> ...        一次填多个；true/false/列表写成 <id>:=<json>，如 5:=true
aib upload <id> <文件> ...      相对路径按当前目录解析
aib press <键> [--id N]         按键（Enter、Escape、Tab、方向键、Control+a ...），给自绘下拉、滑块、菜单用
aib scroll [down|up|top|bottom] [屏数] [--id N]   --id：滚动该元素所在的带滚动条的盒子（条款文本、列表、表格）
aib tab list | switch <n> | close <n>
aib remember <name> [--id N] [--note 文字]   记住一个元素怎么找，和/或一句经验笔记，归在当前站点名下
aib recall [<name>]             读回来（不带名字就列出这个站点记住的全部）
aib forget <name> | aib forget-site           删掉一条，或清空这个站点记住的全部
aib handoff | resume            把页面交给用户（登录、验证），再收回
aib qr-handoff                  验证当前登录二维码后，输出可自动换码的限时查看链接
aib screenshot [id] [--grid] [--no-marks]   存成文件并打印路径（需要 AIB_VISION=1）
aib screenshot <id> --viewport-only       从当前视口裁剪完全可见的元素，采集期间不滚动
aib screenshot <id> --image-stdout        通过本机 CLI 输出 JPEG 字节，不写图片文件
aib media --kind image --contains <精确标签> --image-stdout   输出唯一可见的同名 PNG 或 JPEG
aib click-at <x> <y> [--id N]               按坐标点击（需要 AIB_VISION=1）
aib media [--kind image|video|audio|track] [--contains 文字] [--limit N]    列出页面的图片、视频、音频（编号、尺寸、时长、alt、地址）
aib media --save-to <文件夹> [--pick 1,3-5] [--max-mb N]                     把它们存成文件（用户要文件时才存）
aib status | aib stop [--all]   查看正在运行的会话；关闭会话的浏览器
```

`aib help` 列出全部命令；`aib <命令> --help`（或 `aib help <命令>`）只给这一条命令的用法和选项。

选项：`--session 名字`（或 `AIB_SESSION`）选会话，每个会话有自己的浏览器和标签页，默认 `default`；`--budget N` 同 MCP 的 `budget`。出错时回复写到 stderr，退出码为 1。

- **后台进程。** 第一条命令会自动拉起 `aib daemon` 保持浏览器，之后的命令发给它，所以编号和页面状态在命令之间延续。它只监听 `127.0.0.1` 的随机端口，端口和令牌存在 `%USERPROFILE%\.aib\daemon\<会话>.json`，没有令牌的请求会被拒绝；日志在同目录的 `<会话>.log`。放在用户目录而不是 `%LOCALAPPDATA%`，是因为以打包应用方式安装的程序（Claude Desktop 就是）对 `%LOCALAPPDATA%` 的写入会被重定向到它自己的包目录，桌面上的窗口和 AI 用的 aib 会各看各的，互相看不到会话。已保存的浏览器配置目录仍在 `%LOCALAPPDATA%\aib\profile`（只有 aib 自己读它）。
- **自动退出。** 超过 `AIB_DAEMON_IDLE` 秒（默认 1800）没有命令，后台进程会关掉浏览器并退出；`aib stop` 随时关闭。
- **环境变量只在拉起时生效。** `AIB_VISION`、`AIB_HEADED` 等由第一条命令的环境决定；要改就 `aib stop` 后重来。
- **配置目录是独占的。** MCP 服务、`aib login`、命令行后台进程谁先占用，其余的会改用临时目录（回复里会说明）。要登录时先 `aib stop`。

### 很大的页面

aib 每次整页取一份 DOM，耗时和大小跟节点数成正比（表单页 2 毫秒，约 3 万节点 200 毫秒，约 12 万节点 0.6 到 0.9 秒）。为了大页面不崩、不无限变慢：

- **约 6 000 个元素以上：** 取快照时不要元素的偏移和滚动尺寸（占约 40% 的时间）。损失：不再标出“页面里带滚动条的盒子”（`scrollbox`），其余不变。
- **约 2 万个节点以上的页面，操作之后：** 如果页面没有任何变化（地址、DOM 改动计数、滚动、窗口大小都没变），只有输入框里的值变了，就不再整页重取，回复里写明；`read` 会取新的并显示字段值。点击会改页面的操作（链接、展开、提交）照常重取。
- **超过 15 万个元素：** 不拆解页面，只给它的文字（最多 40 万字符，第一行说明原因），没有元素编号；`read`、`find`、滚动照常，要操作什么请打开更小的页面（分页、筛选、详情页）。
- 与 CDP 的连接不再限制消息大小，以前一份快照超过 16 MB（约 15 万节点）连接就会被断开，那次调用失败。

### 图片、视频、音频（`media`）

文本视图里图片只有 alt，播放器只显示 `[video 320x180: media lists its address]`。要它们的地址或文件，用 `media`（MCP 里是同名工具，不需要开发模式，也不需要 `AIB_VISION`）：

- **列出：** 懒加载图片（`data-src`、`srcset`）、`<picture>`、视频和音频的各个来源、视频封面、字幕轨、指向媒体文件的链接、较大的 CSS 背景图、页面的分享图（`og:image`）。1 到 3 像素的追踪图不列出。每项带编号，`--kind`、`--contains` 过滤。
- **保存：** `--save-to 文件夹`（相对当前目录，不能向上、不能是隐藏目录）。文件由浏览器取，带这个页面自己的 cookie，所以需要登录才能看的图也取得到。`--pick` 按编号选（编号对应用相同的 `--kind`、`--contains` 列出的那份清单），`--max-mb` 限大小（默认 25，最大 500）。`data:` 地址也能存。
- **缩略图和大图：** 页面能看出大图时，列表在缩略图下面多一行 `large: 地址`：来源是 `data-zoom-image`、`data-large`、`data-full` 这类属性、缩略图外面那个指向图片文件的链接、`srcset` 里最大的一项。保存默认存大图（取不到大图时退回缩略图并说明），`--size shown` 存列出来的那张。页面没写大图地址、但缩略图的地址里带着尺寸时（`_200x200.jpg`、`-150x150.png`、淘宝的 `.jpg_220x220q90.jpg_.webp`、亚马逊的 `._AC_UL320_.jpg`、京东的 `/n7/s200x200_jfs/`、Cloudinary 的 `/w_200,h_200/`、`?w=200`、`x-oss-process` 这类参数），保存时会试几个去掉尺寸的地址，只在取回来的图确实更大（先比宽高，比不了再比字节数）时才用，结果里写明 `bigger version of the listed address (40x40 -> 800x800)`；取不到或没变大就保持原样。没有尺寸的地址不会多发请求，也不会瞎猜。只有点开后由脚本才加载的大图（灯箱），页面里还没有它的地址：先点开缩略图，再 `media` 一次，大图就在清单里了。
- **取不到的：** `blob:` 流（页面自己拼出来的）和 `.m3u8` / `.mpd` 播放列表（由很多小片段组成）。这些会列出来并标明，保存时跳过。
- **限制：** 不带页面的 Referer，限制外链的图片站可能返回 403；不识别图里的字。

### 开发模式命令

后台进程用 `AIB_DEV=1` 拉起时（`AIB_DEV=1 aib open <url>`），开发工具也作为命令提供，回复与 MCP 相同。没开开发模式就用它们，会告诉你怎么开（要 `aib stop` 后重新拉起）。

```
aib console [--level error|warn|…] [--contains 文字] [--new] [--limit N]
aib network [<n>] [--status failed|4xx|…] [--contains 文字] [--method M] [--type T] [--new] [--limit N]
aib check [目标] [--shows 文字] [--exact] [--value V] [--checked|--visible|--enabled|--focused|--valid true|false]
          [--url 片段] [--title 片段] [--has-text 文字] [--no-text 文字]
aib wait-for [目标] [--until visible|…] [--has-text …] [--no-text …] [--url …] [--title …] [--network-idle] [--quiet-ms N] [--timeout MS]
aib steps '<JSON 数组>'          一批操作一次提交；写 - 则从标准输入读。元素写成 {"target":{"css":"#ok"}}
aib evaluate <表达式>            在页面里求值；写 - 则从标准输入读
aib emulate [--viewport mobile|tablet|desktop] [--color-scheme …] [--network …] [--geolocation 纬度,经度|off] [--reset] …
aib storage [--kind …] [--contains …] [--reveal]
aib perf | aib a11y
aib inspect [目标]               为什么点不到 / 点到了什么
aib visual-diff <名字> [--save] [--full-page] [--threshold N] [--max-diff-percent N]    （还需要 AIB_VISION=1）
aib export-test [--name …] [--save-to 路径] [--base-url …] [--overwrite] [--clear]
```

- **按"是什么"点名元素。** `click`、`type`、`select`、`upload`、`inspect`、`check`、`wait-for` 可以不写编号，改用 `--testid`、`--css`、`--text`、`--role`、`--kind`、`--nth`、`--within`（只在开发模式下可用）。
- **相对路径按你输入命令的目录算。** `export-test --save-to` 和 `visual-diff` 的基线目录都是这样，不是后台进程启动时的目录。

## 配置

| 变量 | 含义 |
|---|---|
| `AIB_CHROME` | Chrome / Edge 可执行文件路径 |
| `AIB_VISION=1` | 模型能看图：提供 `screenshot`、`click_at`，无头模式加载图片，并标出只有图片才看得见的东西。默认关闭 |
| `AIB_DEV=1` | 开发模式：记录控制台和网络，每次回复附 `[dev]` 段，提供 `console`、`network`。默认关闭 |
| `AIB_DEV_HOSTS` | 开发模式下，除本机和私有网段外还视为"自己的主机"的名单（逗号分隔，精确主机名或 `.后缀`），响应体对它们开放 |
| `AIB_PROFILE` | `temp` 用临时配置目录，或指定一个目录代替默认值 |
| `AIB_HEADED=1` | 一开始就用可见窗口，而不是无头 |
| `AIB_HEADED_SITES` | 需要窗口的站点名单文件，或 `off` |
| `AIB_AUTO_HANDOFF=off` | 遇到验证页只报告，不弹窗（无人值守时） |
| `AIB_BUDGET` | 每页输出的默认字符数 |
| `AIB_ACTION_DIFF=off` | 操作后一律返回整页，不只返回变化的行（遇到怀疑差异时的保险） |
| `AIB_QUIET_MS` | DOM 静止多久才取快照（默认 150） |
| `AIB_SESSION` | 命令行的会话名（默认 `default`），等同 `--session` |
| `AIB_DAEMON_IDLE` | 命令行后台进程空闲多少秒后退出（默认 1800） |
| `AIB_REMOTE` | 默认控制哪台电脑（`aib remote add` 起的名字），等于每条命令加 `--remote` |
| `AIB_HOME` | aib 存会话（端口、日志）和证据的根目录，默认 `%USERPROFILE%\.aib` |
| `AIB_EVIDENCE` | `off`，或证据记录的目录 |

## 插件命令

选择插件支持沿用预览 ID。由执行机操作员核对后运行 `aib plugin grant ID --preview-id PREVIEW`，控制端在原命令上将 `--preview` 换成 `--apply --preview-id PREVIEW`。授权范围和时限不变，见[插件指南](docs/plugins.md)。

每个插件 ID 绑定一个 HTTP(S) 站点。旧插件需在启动器「插件 → 未绑定」选择绑定，或执行 `aib plugin bind ID --site https://example.com`。绑定跨版本保留，换站请使用独立 ID。`aib --session NAME plugin list` 和 `discover` 只显示当前标签页站点的已启用插件，`plugin list --all` 供本机管理。远程使用时两端须绑定相同站点并启用同一版本摘要。

`aib plugin run --match --task TEXT --component KIND` 可按需匹配，另需目标和输入文件。`plugin release` 晋级，`plugin regression` 隔离退化版本。`aib plugin observe` 上报开发信号，`work` 查询状态，`draft` 导出草稿，`submit` 提交验证。`aib plugin help` 列出管理命令，`aib plugin capabilities` 查询选择与只读文本筛选能力。用 `plugin discover --task TEXT` 查找已启用的插件，`plugin run ID --target N --file PATH --preview` 预览。执行端必须配置 `plugins/policy.json`，写入前用 `plugin grant` 授权预览。权限扩大时，直接启用、回滚与 SSH 同步均要求在执行端另行审核。详见 [插件开发与授权](docs/plugins.md)。

## 代码结构

主程序在 [src/](src)，CLI 和 MCP 共用 [Runner](src/mcp/mod.rs)。桌面启动器 [launcher/](launcher) 是独立的 Rust crate。完整目录树、调用链、启动配置查找规则和按问题定位的回归套件见 [架构与维护索引](docs/architecture.md)。

## 测试

```powershell
cargo test --locked --release -j 2
cargo build --locked --release -j 2
python tests/run_all.py target/release/aib.exe             # 全部回归
python tests/run_all.py target/release/aib.exe fold_test   # 指定套件
```

审计回归需要支持 `ssh-keygen -Y` 的 OpenSSH，使用一次性测试密钥。[回归入口](tests/run_all.py) 使用本地页面和真实 Chrome 或 Edge，临时隔离会话、浏览器配置及证据。套件必须正常退出、输出 `ALL PASS` 且没有失败行。若正在使用标准 release 目录中的程序，按 [独立构建与验证流程](docs/architecture.md#验证与清理) 测试。

## 安全原则

- AI 不输入凭据，也不通过验证；这些交给用户。
- 发布、发送、购买、删除需要用户明确同意。
- 证据数据只留在本机。
- 视觉能力默认关闭，打开后截图也只返回给调用方，不上传到任何第三方。

## 许可证

尚未选择许可证；在添加之前保留所有权利。
### 扫码接管

`aib --session NAME qr-handoff` 在当前登录会话中查找并解码二维码，成功后返回限时查看链接。换码时自动显示最新图像，由用户在手机上扫码和确认。跨机访问使用 SSH 本地端口转发，地址仅监听回环接口。运行方法和识别范围见[扫码接管](docs/qr-handoff.md)。
