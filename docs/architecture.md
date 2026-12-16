# AIB 当前架构与维护索引

[使用说明](../README.md) · [改动检查表](../AGENTS.md) · [插件设计草案](plugin-architecture.md) · [开发模式历史规划](dev-mcp-priorities.md) · [Hub 计划](hub-plan.md) · [协议与验收](hub-h0.md) · [网关与节点](hub-h2.md) · [Hub 管理台](../hub/README.md) · [隔离表单](hub-h5.md)

AIB 用 Rust 控制已安装的 Chrome 或 Edge，将页面快照转换成带编号的文本和可操作元素表。根 Cargo 工作区构建 `aib` 和 [轻量节点](hub-h1.md)，共用 Cargo.lock。桌面启动器 launcher/ 保持独立工作区。[插件开发指南](plugins.md) 记录当前可用接口和安全限制。

## 插件站点隔离

`plugin/store.rs` 在原 registry.sqlite 的 `plugin_sites` 表按插件 ID 保存唯一的站点归属。绑定写入审计，独立于版本摘要。启动器通过本机管理命令 `list --all` 分站点显示库存。运行时由 `cli/plugin.rs` 向会话请求 `plugin_catalog`，`session/selection.rs` 读取当前顶层 CDP 帧的实际安全源并核对 URL，`plugin/site.rs` 取两端同源、同摘要、已启用且未隔离的交集。执行时 `plugin/run.rs` 再查当前顶层源，`plugin/sdk.rs` 校验目标控件所属源和设备授权。新增原语必须沿用这条执行路径。非 HTTP(S) 页面没有可用插件，远端 RPC 不能修改归属。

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
├── Cargo.toml / Cargo.lock         工作区依赖
├── hub/src/actions.rs             设备租约、请求状态和授权派发
├── hub/                            独立服务端、schema.sql、Vue 管理台与 Compose
├── src/gateway_hub.rs              一次性注册、共享清单、出站心跳和受限操作转发
├── protocol/                       Hub 消息与授权检查
├── runtime/Cargo.toml              共享运行库，入口 src/runtime.rs
├── node/                           管道、局域网服务、固定离线表单与执行端限速
├── link/                           设备身份、TLS、mDNS、帧传输
├── src/gateway*.rs                 网关注册表、节点动作与后台地址更新
├── .cargo/config.toml              默认构建并行度
├── .github/workflows/ci.yml        Windows 单元测试、浏览器回归、启动器构建
├── config/chrome-launch.json       浏览器启动配置及编译内置默认值来源
├── src/
│   ├── plugin/                     evolution 开发任务、release 晋级与隔离、sdk 原语注册与授权入口、package 清单、planner 计算与复核、verifier 离线验收、policy 设备与任务授权、run 执行、store 版本与审计
│   ├── main.rs                     程序入口
│   ├── cli/
│   │   ├── args.rs / mod.rs        命令帮助、解析、守护进程、会话路由
│   │   ├── remote.rs               注册表、配对、服务与请求转发
│   │   └── remote/discovery.rs     mDNS 发现和设备标识
│   ├── mcp/
│   │   ├── mod.rs / tools.rs       Runner、stdio 服务和工具定义
│   │   ├── flow.rs / render.rs     动作流程和输出
│   │   └── register.rs / steps.rs  会话登记与开发模式批处理
│   ├── cdp/                        browser 启动、client 通信、profile 配置目录
│   ├── session/
│   │   ├── launch.rs / tabs.rs / nav.rs       生命周期、标签页、导航
│   │   ├── input.rs / js.rs / locator.rs      控件交互与定位
│   │   ├── wait.rs / waitfor.rs / check.rs    稳定等待、条件和断言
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
| 远程连接、目标选择 | cli/remote、discovery、launcher 的 run 和 app | remote_test，真实 mDNS 需另测 |
| 启动器安装的说明过期 | skills 原文和 launcher/src/files.rs 的 include_str! | 重新构建启动器，核对安装副本 |

## 配置与数据边界

- [browser.rs](../src/cdp/browser.rs) 查找可执行文件旁的 `config/chrome-launch.json`。标准仓库 `target/release` 或 `target/debug` 布局会定位到仓库根。使用 `target-dev/release` 时检查该目录旁的 config，缺文件则用编译内置默认值。外部值受内置列表校验，修改后在下次启动浏览器时读取。
- `AIB_HOME` 默认指向用户目录下的 `.aib`，含会话登记、远端配置和默认留痕。`AIB_PROFILE` 控制浏览器配置，`AIB_EVIDENCE` 可单独指定证据路径。清理仓库时保留用户数据及登录配置。
- `remote discover` 发现设备，配对和真正的控制请求走不同路径。内网发现不会授予控制权。远端文件路径按远端解释。连接和令牌注意事项见 [README](../README.md)。

## 验证与清理

插件运行策略位于 `AIB_HOME/plugins/policy.json`。`store/audit.rs` 为 `plugins/registry.sqlite` 创建查询索引和已验证链头缓存。全套回归包含 3 项 CLI 基线冒烟测试。插件 M0 的独立基线可用 `python -B tests/plugin_baseline.py target-dev/release/aib.exe 200` 复测。合成多选框保留一个原选项，逐条调用 CLI，检查总数和零提交。开发机首轮 40.75 秒，仅供同条件对照。用 [权限探针](../scripts/check-aib-access.ps1) 的 `-ProtectedFiles` 指定待保护文件。当前仓库对开发身份可写，探针按预期拒绝认定为受保护安装。正式部署需另设受限身份，再验证父目录和服务配置。

从仓库根目录运行。需要 Rust stable、Python 3.9+、支持 ssh-keygen -Y 的 OpenSSH、Chrome 或 Edge。下面的 PowerShell 命令使用独立输出目录，避免覆盖当前安装的版本。

```powershell
cargo test --locked --release -j 2 --target-dir target-dev
cargo build --locked --release -j 2 --target-dir target-dev
python tests/run_all.py target-dev/release/aib.exe forms_test remote_test
python tests/run_all.py target-dev/release/aib.exe
cargo build --locked --release -j 2 --manifest-path launcher/Cargo.toml --target-dir target-dev
```

- 常规测试见 [run_all.py](../tests/run_all.py) 中的 `SUITES`。独立 Hub 测试由 `HUB_SUITES` 登记，显式运行 hub_acceptance 和 hub_routing。测试使用回环 HTTP 服务，远端套件也在本机模拟。新增用例需确认脚本和依赖夹具可由 Git 检出，`tests/*` 默认忽略。
- 运行器隔离 `AIB_HOME`、临时浏览器配置和证据目录，移除继承的 `AIB_REMOTE`，退出时关闭测试服务、停止测试会话并清理临时目录。启动器构建只证明能编译，窗口交互需单独验证。
- 旧版 `tests/_evidence/` 和 `tests/__pycache__/` 是生成物。`tests/golden/`、本地探针、基准和未跟踪页面可能仍有用途。先用 `git status --ignored --short` 核对，避免按忽略列表批量删除。构建目录可能含正在使用的可执行文件或安装备份。
- [CI](../.github/workflows/ci.yml) 在推送 main 或创建、更新拉取请求时，用标准 release 目录运行主程序测试、构建和浏览器回归，另行构建启动器。
