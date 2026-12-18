# AIB 当前架构与维护索引

[使用说明](../README.md) · [改动检查表](../AGENTS.md) · [插件设计草案](plugin-architecture.md) · [开发模式历史规划](dev-mcp-priorities.md) · [Hub 与轻量节点实施计划（草案）](hub-plan.md)

AIB 用 Rust 控制已安装的 Chrome 或 Edge，将页面快照转换成带编号的文本和可操作元素表。根 crate 构建 `aib`，`launcher/` 独立构建桌面启动器。两者各有一份 Cargo.toml 和 Cargo.lock。[插件开发指南](plugins.md) 记录当前可用接口和安全限制。

## 扫码接管

`cli/qr_handoff.rs` 在本机 CLI 守护进程内观察当前登录会话，复用 Runner 的页面读取和内存取图。二维码经过本地解码后交给只绑定回环接口的短时查看服务。守护进程关闭时收回链接，跨机访问走 SSH 本地转发。[扫码接管](qr-handoff.md) 记录运行方法和识别范围。

## 插件站点隔离

`plugin/store.rs` 在原 registry.sqlite 的 `plugin_sites` 表按插件 ID 保存唯一的站点归属。绑定写入审计，独立于版本摘要。启动器通过本机管理命令 `list --all` 分站点显示库存。运行时由 `cli/plugin.rs` 向会话请求 `plugin_catalog`，`session/selection.rs` 读取当前顶层 CDP 帧的实际安全源并核对 URL，`plugin/site.rs` 取两端同源、同摘要、已启用且未隔离的交集。执行时 `plugin/run.rs` 再查当前顶层源，`plugin/sdk.rs` 校验目标控件所属源和设备授权。新增原语必须沿用这条执行路径。非 HTTP(S) 页面没有可用插件，远端 RPC 不能修改归属。

## 执行端域名白名单

启动器 `launcher/src/allowlist.rs` 与内核通过 `src/domains.rs` 共用规则，原子替换 `AIB_HOME/domain-allowlist.json`。文件缺失默认关闭，损坏拒绝访问。启用时仅允许 HTTP(S)，按标准化主机名匹配，通配符只匹配完整子域。开启且为空时在启动 Chrome 之前拒绝。

`src/cdp/access.rs` 在执行端读取规则。浏览器级 Fetch 拦截 Document 请求（含跳转和新窗口），在 CDP 接收循环直接答复，避免广播丢事件。关闭时也保留钩子以支持已有会话热切换。Runner、快照、截图和插件另查当前页面。配置变更不撤回已发请求，不终止已有窗口，也不隔离子资源、API 或可改写配置的同权限进程。回归见 `tests/domains_test.py`。

## 执行端限速

启动器 `launcher/src/speed.rs` 与内核共用 `src/pace_config.rs`。启动器原子替换 `AIB_HOME/speed.json`，默认目录为用户目录下的 `.aib`。缺省每秒 10 次，0 为极速，配置损坏会拒绝受控操作，可从启动器重新选档。不同数据目录独立。限速不构成针对同权限文件修改者或任意脚本的安全边界。

`src/pace.rs` 在 `speed.clock` 上使用跨进程独占锁，记录上次操作时间。等待期间释放锁并重读设置，不积累突发额度。`session/input.rs` 的输入、`session/nav.rs` 的滚动和 `plugin/sdk.rs` 的追加均在执行端调用 `crate::pace::acquire()`。新操作需要限速时，复用这个入口和启动器四档，不单独设置速率。批量操作在限速时逐项获取许可，极速可沿用批处理。一次逻辑操作的底层事件共用一次许可，避免嵌套获取。极速档已发出的批次不会中断。

## 批量选择的执行边界

`plugin/run.rs` 负责动态批次、回读与审计，`plugin/sdk.rs` 在执行机复查授权并限制批量大小。`session/selection.js` 在当前控件上核对状态并返回已尝试的数量，`session/selection.rs` 等待浏览器返回。插件只提供匹配计划，执行成功以宿主回读的完整名单为准。`plugin/store.rs` 写入事件时先获取 SQLite 写事务，再读取审计链头，避免并发查询更新校验游标时发生锁升级冲突。

## 一次页面操作经过哪里

```text
启动器 → CLI 参数解析 → 本机 daemon ─────┐
                      ↘ 远端 serve → 远端 daemon
本地 MCP stdio ─────────────────────────┤
                                        ↓
                              Runner（执行所在机器）
                                        ↓
                           Session ↔ CDP ↔ Chrome / Edge
                                        ↓
                          DOMSnapshot → reform → 元素表
                                        ↓
                          文本 / 差分 / 分页 → 调用方
```

1. [main.rs](../src/main.rs) 分流一次性 URL、登录、清理、CLI 和 MCP。`aib <url>` 单独启动一次浏览器。`aib open` 等页面命令通过 [cli/mod.rs](../src/cli/mod.rs) 复用命名会话。
2. [args.rs](../src/cli/args.rs) 解析参数并生成工具调用。显式 `--remote` 优先于 `AIB_REMOTE`。远程 CLI 与远程 MCP 由 [remote.rs](../src/cli/remote.rs) 将请求交给对端服务，再由对端的会话执行。开发和视觉开关以执行端进程为准。
3. [Runner](../src/mcp/mod.rs) 统一处理工具执行、错误和恢复。CLI 也依赖此模块，使用 CLI 无需注册 MCP。新增操作时同时检查两套入口的工具清单、参数校验及模式限制。
4. [Session](../src/session/mod.rs) 持有标签页、页面状态和编号映射。交互后等待页面稳定，按需取快照。[reform](../src/reform/mod.rs) 按结构识别控件并生成文本行、折叠区域和元素表。渲染结果见 [render.rs](../src/mcp/render.rs)。
5. 页面重绘可能改变编号。测试应检查操作后实际选中项、文本值或页面状态，避免把旧编号当作跨页面标识。差分有疑问时使用 `aib read` 复核。

## 目录树

按维护职责列出主要文件。以下目录均相对仓库根，省略生成文件及部分同类模块。

```text
.
├── AGENTS.md / README.md           改动约定与使用入口
├── Cargo.toml / Cargo.lock         主程序依赖
├── build.rs                        Windows MSVC 构建 WGC 桥接代码
├── .cargo/config.toml              默认构建并行度
├── .github/workflows/ci.yml        Windows 单元测试、浏览器回归、启动器构建
├── config/chrome-launch.json       浏览器启动配置及编译内置默认值来源
├── src/
│   ├── plugin/                     evolution 开发任务、release 晋级与隔离、sdk 原语注册与授权入口、package 清单、planner 计算与复核、verifier 离线验收、policy 设备与任务授权、run 执行、store 版本与审计
│   ├── main.rs                     程序入口
│   ├── cli/
│   │   ├── args.rs / mod.rs        命令帮助、解析、守护进程、会话路由
│   │   ├── remote.rs               注册表、配对、服务与请求转发
│   │   ├── remote/discovery.rs     mDNS 发现和设备标识
│   │   └── remote/tunnel.rs        OpenSSH 线路选择、健康检查与重连
│   ├── mcp/
│   │   ├── mod.rs / tools.rs       Runner、stdio 服务和工具定义
│   │   ├── flow.rs / render.rs     动作流程和输出
│   │   └── register.rs / steps.rs  会话登记与开发模式批处理
│   ├── cdp/                        browser 启动、client 通信、profile 配置目录
│   ├── session/
│   │   ├── launch.rs / tabs.rs / nav.rs       生命周期、标签页、导航
│   │   ├── input.rs / js.rs / locator.rs      控件交互与定位
│   │   ├── wait.rs / waitfor.rs / check.rs    稳定等待、条件和断言
│   │   ├── wgc.rs / wgc.cpp                   截图线程、窗口定位、硬件捕获及 JPEG 编码
│   │   └── shot.rs / media.rs / memory.rs     截图、媒体、站点记忆
│   ├── reform/
│   │   ├── snapshot.rs / tree.rs / walk.rs    快照解析和遍历
│   │   ├── widgets.rs / choices.rs / labels.rs 控件、候选项和标签
│   │   └── lines.rs / fold.rs / tabulate.rs   文本行、折叠和表格
│   ├── home.rs / audit.rs / evidence.rs       数据根目录、审计和留痕
│   └── dev.rs / vision.rs / sites.rs          功能开关和有头站点
├── launcher/src/                   app 页面、plugins 插件面板、run 命令、files 文件与技能、kit/theme UI
├── scripts/                        install-aib-server 安装服务、check-aib-access 权限探针、sync-aib-plugin 同步插件、plugin-audit 独立验签
├── skills/{aib-cli,aib-mcp}/       启动器编译时嵌入的技能原文
├── skills/wecom-uat-draft/         独立的企微 UAT 演练技能，外置配置，配合 batch-select，停在创建前
├── plugins/                       可独立更新的插件样例
├── docs/                           当前架构和设计提案
└── tests/                          run_all.py、回归脚本和本地页面夹具
```

## 按问题定位

| 现象 | 先查看 | 优先回归 |
|---|---|---|
| 文本缺行、控件未识别、表格错误 | reform 的 walk、widgets、fold、tabulate | generic_test、fold_test、extract_test |
| 选择器、输入、编号或动作差分异常 | session 的 input、wait，reform 的 choices，mcp 的 render | forms_test、actiondiff_test、gaps_test |
| 会话、切换标签或冻结恢复 | cli/mod、session 的 launch 和 tabs、mcp/flow | cli_test、tabs_test、recover_test、mcp_session_test |
| Windows SSH 只读代理 | src/cli/remote/proxy.rs 通过固定 PowerShell 命令调用远端已配对 CLI，启动器通过 files.rs 和 app.rs 异步读取证据 | proxy_limits、remote_test、实机截图回读 |
| 远程连接、目标选择 | cli/remote、discovery、launcher 的 run 和 app | remote_test，真实 mDNS 需另测 |
| 启动器安装的说明过期 | skills 原文和 launcher/src/files.rs 的 include_str! | 重新构建启动器，核对安装副本 |

## 配置与数据边界

- [browser.rs](../src/cdp/browser.rs) 查找可执行文件旁的 `config/chrome-launch.json`。标准仓库 `target/release` 或 `target/debug` 布局会定位到仓库根。使用 `target-dev/release` 时检查该目录旁的 config，缺文件则用编译内置默认值。外部值受内置列表校验，修改后在下次启动浏览器时读取。
- `AIB_HOME` 默认指向用户目录下的 `.aib`，含会话登记、远端配置和默认留痕。`AIB_PROFILE` 控制浏览器配置，`AIB_EVIDENCE` 可单独指定证据路径。清理仓库时保留用户数据及登录配置。
- `remote discover` 发现设备，配对和真正的控制请求走不同路径。内网发现不会授予控制权。远端文件路径按远端解释。连接和令牌注意事项见 [README](../README.md)。

### 控制端 SSH 托管

配对记录 `remotes.json` 可选 `tunnel` 字段保存局域网和公网的配置路径、别名、远端端口、暂停标志与配置版本。CLI、插件、MCP 和启动器的证据与记忆读取均经 `remote::call`。每次发请求前重读配对，未托管设备沿用原连接。控制端并发写审计和轮转 audit.jsonl 时共用 audit.lock。管理命令只在本机提供，不对远端或 MCP 工具开放。

`AIB_HOME/tunnels/<设备名的十六进制编码>/` 下的 owner.lock 保证每台设备只有一个管理进程。state.json 用原子替换发布本机回环端口、握手值和线路状态，不写 SSH 私钥或远端令牌。管理进程用系统 OpenSSH 转发到远端回环地址，以 AIB hello 检查可用性。新请求跟随线路切换，已接入的请求持有原连接直至结束。切换时不重发业务数据。暂停、删除或配置变更会结束原进程。Windows 用 Job Object 回收子进程。

实机验证时使用独立 AIB_HOME 和 SSH 配置副本，先确认局域网，再只对副本模拟局域网不可用，结束该测试隧道的 SSH 子进程。核对公网接管、原会话回读、公网断线重连、局域网回切及暂停后停止连接。

### 操作后回读

`src/cli/args.rs` 的 `--after-read` 和 MCP 的 `after_read` 共用 Runner。沿用动作等待、限速和回执，操作后改用一次 `snapshot()`，跳过差异计算及大页面仅字段变化时的快照复用。仍按 read 的预算分页。独立的 `read --fresh` 绕过未变化快照复用。两种模式都不缓存旧回复供后续命令使用。验证见 `actiondiff_test` 和 `remote_test`。

### 视口截图

`shot.rs` 在 Windows MSVC 有窗口模式下检查页面可见性和视口。WGC 工作线程按 Chrome 子进程 PID 定位唯一窗口，核对渲染区尺寸，只返回网页区域。DXGI 排除软件、远程和常见虚拟适配器，再尝试创建硬件 D3D11 设备。初始化失败则该进程后续直接用 CDP。单次窗口不匹配、黑帧或超时仅回退当次。捕获会话空闲 750 ms 后释放，连续请求丢弃请求前的帧。CDP 普通视口截图超时为 5 秒，截图超时单独报错，保留会话。

### 证据回看

`src/cli/history.rs` 在启动 daemon 前处理 evidence list/get。本机复用 remote::evidence_op，远程沿用 evidence_runs、evidence_steps、evidence_shot。任务 ID 为启动秒数-PID，图片 ID 由任务 ID、冒号和 JPEG 文件主名组成。目录层仅输出摘要，步骤层过滤掉原始参数和 URL。命令与启动器读取同一目录，保留期与 evidence.rs 一致。MCP 的 evidence 仍只管理记录开关。回归见 history 单测与 remote_test。

## 验证与清理

`capture_test` 覆盖无头、Windows 自动选择及强制 CDP。在带硬件显卡的交互桌面设置 `AIB_EXPECT_WGC=1` 可严格检查 WGC 命中。

插件运行策略位于 `AIB_HOME/plugins/policy.json`。`store/audit.rs` 为 `plugins/registry.sqlite` 创建查询索引和已验证链头缓存。全套回归包含 3 项 CLI 基线冒烟测试。插件 M0 的独立基线可用 `python -B tests/plugin_baseline.py target-dev/release/aib.exe 200` 复测。合成多选框保留一个原选项，逐条调用 CLI，检查总数和零提交。开发机首轮 40.75 秒，仅供同条件对照。用 [权限探针](../scripts/check-aib-access.ps1) 的 `-ProtectedFiles` 指定待保护文件。当前仓库对开发身份可写，探针按预期拒绝认定为受保护安装。正式部署需另设受限身份，再验证父目录和服务配置。

从仓库根目录运行。需要 Rust stable、Python 3.9+、支持 ssh-keygen -Y 的 OpenSSH、Chrome 或 Edge。下面的 PowerShell 命令使用独立输出目录，避免覆盖当前安装的版本。

```powershell
cargo test --locked --release -j 2 --target-dir target-dev
cargo build --locked --release -j 2 --target-dir target-dev
python tests/run_all.py target-dev/release/aib.exe forms_test remote_test
python tests/run_all.py target-dev/release/aib.exe
cargo build --locked --release -j 2 --manifest-path launcher/Cargo.toml --target-dir target-dev
```

- 以 [run_all.py](../tests/run_all.py) 中的 `SUITES` 为准。测试使用回环 HTTP 服务，远端套件也在本机模拟。新增用例需确认脚本和依赖夹具可由 Git 检出，`tests/*` 默认忽略。
- 运行器隔离 `AIB_HOME`、临时浏览器配置和证据目录，移除继承的 `AIB_REMOTE`，退出时关闭测试服务、停止测试会话并清理临时目录。启动器构建只证明能编译，窗口交互需单独验证。
- 旧版 `tests/_evidence/` 和 `tests/__pycache__/` 是生成物。`tests/golden/`、本地探针、基准和未跟踪页面可能仍有用途。先用 `git status --ignored --short` 核对，避免按忽略列表批量删除。构建目录可能含正在使用的可执行文件或安装备份。
- [CI](../.github/workflows/ci.yml) 在推送 main 或创建、更新拉取请求时，用标准 release 目录运行主程序测试、构建和浏览器回归，另行构建启动器。
