# AIB 插件开发指南

[设计与验收目标](plugin-architecture.md) · [M10 验收记录](plugin-acceptance.md) · [系统架构](architecture.md)

## 站点归属

一个 ID 对应一个精确的 HTTP(S) 源，例如 `https://example.com`。路径和查询参数不参与匹配。协议、子域名或非默认端口不同就会隔离。绑定时只填源，国际化域名用浏览器的 ASCII 表示，不支持通配符。

- 启动器按站点切换库存。旧版和离线导入的插件在「未绑定」里等待归属，启用后仍须先绑定。也可用 `aib plugin bind ID --site https://example.com`。同一绑定可重复执行，换站须使用新 ID。升级、回滚、卸载再安装保留原绑定和审计链。
- 并行任务先用 `aib --session demo --lane a open URL`。在 list、discover、在线 observe、run 时保持 `--lane a`。设备策略中 session 必须精确写 `demo@a`，主页面的 `demo` 不授权命名任务。不同任务使用不同 task-id，重新预览和授权，禁止跨任务复用 grant。
- `aib --session demo plugin list`、`discover`、`run --match` 和指定 ID 执行均以当前标签页为准。无会话时本机列表为空。管理命令 `plugin list --all`、历史和审计保留本机管理视图，不能授予页面权限。绑定不替代策略或写入授权。
- 新 RSI 任务用 `aib --session demo plugin observe ...` 自动记录站点，远程会话加 `--remote NAME`，工作记录留在控制端。离线开发可用 `observe ID --site https://example.com ...`。已有包先明确绑定。首次观察和绑定同一事务提交，跨站信号不会合并到原工作记录。

## 启动器中的插件

每个插件 ID 只显示一张卡片。优先展示已启用版本，未启用时优先展示最近登记的已安装版本。安装只保存版本，启用才选定运行版本。锁定表示阻止切换，执行仍需满足设备策略和任务授权。

“权限与用途”列出适用任务、组件和申请的权限。“验证报告”和“运行审计”默认展示所选版本最近 10 条记录，展开“技术详情”可查看完整 JSON。展开“版本历史”可查看备用版本、比较差异、切换版本或回滚到父版本。回滚只改变后续执行版本，无法撤销已经发生的页面操作。

## 开发环境

使用开发版 `aib.exe`，从仓库根目录执行。也可在空目录里用 `aib plugin init my-selector` 创建独立副本。版本号为三段十进制整数，提交不同内容时递增版本。

```powershell
$bin = ".\target-dev\release\aib.exe"
$report = & $bin plugin test plugins/batch-select --reason "initial" | ConvertFrom-Json
if ($LASTEXITCODE) { throw "verification failed" }
& $bin plugin install plugins/batch-select --digest $report.digest
# 替换为实际目标站点，再在当前会话打开该站点
& $bin plugin bind batch-select --site https://example.com
& $bin plugin enable batch-select@0.1.1
& $bin plugin discover --task 批量选择 --component cascader
& $bin plugin history batch-select
```

`test` 运行内置的 200 行与异常样本，校验唯一匹配、同名、重复、禁用与已选项。`--parent 0.1.0` 指定父版本，默认用当前活动版本。请勿在 `--reason` 中写入名单、凭据或其他敏感信息。`report ID@VERSION` 查询测试结果。`diff ID V1 V2` 显示清单和逐行源码差异。`pin ID` 固定当前版本，`unpin ID` 解锁。`rollback ID --to VERSION` 只切换已安装且通过测试的版本。`disable ID` 后可 `remove ID@VERSION`，保留历史。

## M7 独立验证

`plugin test` 由宿主的 `offline-2` 验证器计算预期值。候选只在独立 QuickJS 工作进程中计算下标，不能提供自己的通过报告。测试使用编译进宿主的合成及脱敏重排样例，全程不连接浏览器。浏览器回归另用临时 AIB_HOME、测试站点和专用会话，测试策略不能跨到其他源或会话。验证器与管理命令共享宿主信任边界，仍须保护程序和注册库的写权限。

测试事件绑定包摘要、验证器、回放结果和当前基准。升级旧安装后，对旧报告对应的原始包重新执行 `plugin test` 才可运行或重新启用。旧版仍可禁用。源码有变化且存在同类活动基准时，交替运行新旧规划器，各预热 2 次、记录 20 次，含进程启动时间。P95 增幅超过 10% 且超过 20 毫秒时复测，连续两轮退化拒绝晋级。该阈值用于离线进程测试，真实浏览器性能另行测量。记录类通用用例只验证下标和通配符契约，具体业务结果仍需独立样例。

## 权限变更

首次 enable 建立该 ID 的权限基线。后续 enable、rollback、promote 和 SSH 同步统一经过激活检查。禁用或移除不清空历史权限基线。权限收窄后切回旧版也算扩权。遇到拒绝时先在执行机用 `plugin inspect ID@VERSION` 及 `plugin diff ID V1 V2` 核对清单与源码。用户明确批准该摘要后，才可在执行机运行 `aib plugin enable ID@VERSION --approve-digest HASH`。SSH 同步脚本不自动批准。摘要确认用于指定审查对象，同身份调用者仍需依靠系统权限隔离。

## 插件接口与边界

运行 `aib plugin capabilities` 查询本机 API 版本、原语及权限。API 1 每包声明一项 `requires`，未登记的能力或版本会被拒绝。所有插件通过执行机的统一入口核对清单、实际会话、源和设备策略。追加操作另需预览授权，每批复查版本、取消状态、授权时效和目标。插件只能在已有原语范围内扩展策略。

- `records.v1` 是只读文本筛选接口。参考 [filter-lines](../plugins/filter-lines)，声明 `records.read`。对指定可见非编辑元素的 innerText 分行、去空白，最多 65536 字符、1000 行，策略 maxRows 同时限制输入与记录数。用 `plan({input, records})` 返回不重复的零基下标，输入 `*` 时按原序返回全部。运行时仅用预览，结果 records 由宿主从原行提取，不写入插件审计摘要。只在允许读取目标文字的站点开放此权限。
- `selection.v1` 支持选择追加。清单和单文件 JS 见 [batch-select](../plugins/batch-select)。函数 `plan({input, options})` 接收字符串数组和带 path、disabled 的选项，按每条输入返回零基下标或 null。宿主独立核对匹配关系。插件没有浏览器、网络、模块加载或文件接口。
- 只有执行和测试才启动 QuickJS 子进程。脚本堆上限 32 MiB、脚本时限 2 秒、进程等待上限 5 秒。该实现面向受信任的本地开发者。Windows 工作进程在接收源码前降为低完整性级别，使用 Job Object 限制为单进程、128 MiB 和 10 秒用户 CPU。其他平台目前只有引擎及超时限制。低完整性无法代替独立账户与目录权限隔离，不运行未知来源的包。
- `AIB_HOME/plugins` 下的 SQLite 记录版本、活动指针和串联摘要事件。`objects/` 以 SHA-256 保存清单和源码。摘要校验能发现意外修改。同身份可写入数据库时仍能重写历史，需借助独立签名检查点核验历史。当前不认证 Agent 自报名称。审计按本机保存。
- 管理命令为 CLI 功能。MCP 会话不自动授予插件管理权限。运行器与开发目录分离，编辑草稿不会改变已安装版本。

## 绑定页面控件

先在目标会话执行 read 确认最新编号。输入文件使用 UTF-8 纯文本，每行一项，最多 1000 项、256 KiB。默认只预览。执行机需在 AIB_HOME/plugins/policy.json 写入本机策略，缺失或不匹配时拒绝。单条规则须同时满足插件、实际会话名、HTTP(S) 源、行数和所需权限，不跨规则合并。示例

```json
[{"plugin":"batch-select","session":"demo","origin":"https://example.org","maxRows":200,"permissions":["selection.read","selection.append"]}]
```

预览只需读取权限。核对预览后，在执行机本地用 grant 绑定五分钟内的成功预览及新任务 ID，写入授权有效五分钟且只用于一次执行。作用域包含插件摘要、会话、页面实例、目标控件、名单、选项、原有选择和计划。改变任一项需重新预览。grant 是本机操作声明，同一系统账户下能执行 CLI 或改写策略的程序也可授权。需要独立人工审批时，应由操作系统隔离管理账户和目录。

```powershell
aib plugin run batch-select --session demo --target 1 --file members.txt --preview --task-id preview-01
aib plugin grant batch-select --preview-id preview-01 --task-id trial-01
aib plugin run batch-select --session demo --target 1 --file members.txt --apply --task-id trial-01
aib plugin audit batch-select --task trial-01
```

执行机启动器「选项 → 操作速度」默认限制为每秒 10 次。限速时每次只追加一项，等待后重新检查授权和取消状态，每项回读并审计。预览不限速。若仅等待间隔就需要 120 秒或更久，任务会在写入前拒绝，请拆分名单并分别预览和授权。执行中若因调速或竞争耗尽预算，先核对页面与审计记录，已完成的选择会保留。

极速档下，原生多选框按 20 项一批处理。级联选择器从单项起步，状态及时更新时逐步扩大到每批最多 8 项。每批前后通过宿主权限检查，批内逐项核对路径与已选集合。遇到延迟先停止追加，由宿主回读实际尝试的前缀，校验不通过则进入复核，不重复点击。取消和策略变更在批次边界生效。批内只缓存路径文本的规范化结果，每次点击前仍检查候选项及禁用状态。浏览器在批内经过约 60 毫秒后停止追加并交还宿主，耗时较长的页面操作可能超出这个预算。Element Plus 级联框需先聚焦搜索框并输入过滤词，使用搜索结果中的完整路径。折叠标签要求可见结果覆盖全部选中项，重复或歧义路径会停止操作。回读可在失焦后完成，继续追加需原控件恢复焦点。每批重新核对目标和原选项，变化或回读失败时停止。关注 skipped 中的行号与原因。若遇到 run.review，先查看实际页面，再以新任务 ID 重做预览。重复执行会跳过已选项。页面自身的选择事件可能触发保存，实际应用需有相应授权。

## 远端执行

两端先分别验证、安装、绑定同一站点并启用同一包。SSH 同步脚本会携带绑定，在远端已有不同归属时停止。两端和现有会话须使用支持站点目录查询的新版。控制端读取名单，发送结构化行和本地启用版本摘要，远端仅调用已启用且摘要一致的插件。沿用 AIB 原连接，建议在受信网络或 SSH 隧道内使用。远端服务不接收插件源码或管理命令。

```text
aib --remote pc2 --session demo plugin run batch-select --target 18 --file members.txt --preview --task-id preview-02
# 以下 grant 在 pc2 本机运行，其余在控制端运行
aib plugin grant batch-select --preview-id preview-02 --task-id trial-02
aib --remote pc2 --session demo plugin run batch-select --target 18 --file members.txt --apply --task-id trial-02
aib --remote pc2 plugin status batch-select --task-id trial-02
aib --remote pc2 plugin cancel batch-select --task-id trial-02
```

任务 ID 在执行端按插件去重。断线先查状态，取消在下一批开始前生效，已发生的页面变更保留。控制端 audit 可查看回执是否核对成功。级联搜索结果必须覆盖折叠标签中的全部已选项，否则停止并提示检查。UAT 单次测得 200 个完整路径追加 20.638 秒，重复执行新增 0。计时来自执行端，不含登录和预先筛选。

## M8 开发任务协议

调用方 Agent 负责观察和编写代码，CLI 负责去重、预算、草稿和状态迁移。每条命令都可由新进程执行。下例使用不含业务数据的任务 ID，输出目录必须不存在。

```text
aib --session demo plugin observe order-lines --task-id t01 --signal missing --component table --capability records.v1
aib plugin work order-lines
aib plugin draft order-lines ./try1
# Agent 在 try1 内实现 plan 并复查清单
aib plugin submit order-lines ./try1 --task-id t01 --tokens 850
aib plugin report order-lines
```

- `missing`、`recurring`、`slow` 由 Agent 确认后上报。`repeat --count 11` 超过十次进入评估。连续两个不同任务的同类 `fault` 才启动修复。`login`、`offline`、`denied` 和 `success` 中断故障计数。无法确定原因用 `uncertain`，人机验证用 `challenge` 或 `suspected-block`，立即暂停并转人工，禁止尝试绕过。人工确认后由本机操作员运行 `plugin review ID --ack TASK` 关闭此次记录，再重新评估。
- 每个插件 ID 只允许一个开发任务。可传 `--benefit-ms` 和 `--cost-ms` 比较预估收益和开发成本。默认时间窗 1800 秒、上报 Token 上限 12000，可用 `--seconds` 和 `--max-tokens` 调整。按 Agent 声明累计，不读取模型账单。首次尝试后最多修复两轮。
- `draft` 和 `repair` 可导出新目录。修复沿用上一候选源码，默认递增补丁号。每次 submit 重新验证。仅 `ready` 可进入晋级。在验证中断超过 120 秒后用 `plugin recover ID` 转回修复或耗尽，不自动重放业务操作。任务状态和失败摘要见 history。没有后台模型进程。

## M9 按需复用与回退

`plugin run --match --task "filter lines" --component button --target 3 --file terms.txt` 从控制端已启用清单按任务关键词、组件筛选。零匹配或多匹配时暂停。唯一匹配仍走执行端的摘要和授权检查，不自动放宽设备策略。不同 Agent 可复用同一注册库。

本机操作员审核后可用 `plugin release ID --approve-digest HASH` 晋级 ready 候选。需要自动晋级时，独立管理身份在执行机 AIB_HOME/plugins/releases.json 预配规则，再由调用者给 submit 加 `--auto`。示例仅授权初装，升级用准确的活动摘要替换空 base。未隔离开发身份时使用人工审核。规则匹配不会批准扩大既有权限，也不授予业务写入权。

```json
[{"plugin":"order-lines","base":"","capability":"records.v1","component":"table","permissions":["records.read"]}]
```

确认正确性退化后由调用方执行 `plugin regression ID --digest HASH`。宿主核对当前摘要，隔离该版本并尝试回滚到上一次激活前的已安装版本。无合规旧版、版本固定、权限扩大或报告无效时保留隔离。隔离按摘要生效，后续需发布新摘要。网页上的既有操作须单独核对。

## Agent 迭代与版本晋级

手动管理仍可用以下命令。整体设计见[自主进化方案](plugin-architecture.md#61-自主进化流程)。

1. 先用 `plugin discover` 查找匹配能力。存在已启用版本时，读取 `plugin list`，记录当前摘要，在工作区编辑候选源码并递增版本。保留作用域与权限。
2. 运行 `aib plugin promote DIR --base ACTIVE_DIGEST --reason "修复唯一匹配"`。宿主校验版本递增、独立样本、权限不扩大、基线未变和锁定状态。通过后安装并切换。旧任务的记录仍绑定原摘要。
3. 失败时读取 `report` 和 `history`，用新版本号修复，最多自动重试两次。必要时用 `test --parent VERSION` 指向失败候选。不得替换标准测试、自动解除用户锁定或绕过授权。只有 Agent 负责编写修复，宿主不调用外部模型。
4. 开发版未强制执行性能晋级门槛。变更匹配策略时请另做同条件性能对照。桌面“插件”页通过同一 CLI 查看、验证和切换本机版本。

## 受控分发

[同步脚本](../scripts/sync-aib-plugin.ps1) 需要独立授权的 Windows SSH 连接、已固定的主机密钥，以及远端用户目录下已安装的 .aib/bin/aib.exe。脚本只复制已在本机安装的清单和 JS，远端重新验证，摘要相同才安装。省略 -Enable 时不切换活动版本。

```powershell
./scripts/sync-aib-plugin.ps1 -Aib $bin -Folder ./plugins/batch-select -SshConfig "$HOME/.ssh/config" -Peer test-pc -Enable
```

## 当前限制

开发身份仍可写源码和用户目录。正式受保护安装需单独配置受限身份、只读内核和独立审计存储。日常操作按索引查找测试记录、激活和任务凭据，只复核本机已校验链头之后的事件。更新、删除或替换旧记录会使缓存失效。`history` 和独立验签始终全链检查。缓存依赖本机 SQLite 和触发器完好，无法防止有数据库管理权的人伪造历史。内置本地哈希链，外部签名需由独立审计方配置。版本切换或取消在批次边界停止旧任务，恢复需先回读再发起新任务。级联组件只处理现有筛选结果，不自动遍历虚拟列表或跨站点授予权限。

## 外部签名检查点

使用 [独立审计工具](../scripts/plugin-audit.py) 在受信任审计机上对一致的 SQLite 备份做检查。审计私钥、可信签名人清单和最新检查点由审计方单独保管，勿放在 Agent 可写目录。签名工具会拒绝与数据库同目录的密钥、签名人清单或检查点。每台设备固定使用同一个受保护的检查点目录，保留并备份其中的 `.latest`。首次用 `--initial`，续签强制验证最新检查点签名和历史连续性。更换目录或删除状态会失去防重复初始化保护。异常中断后，先核对签名和最新状态、确认无签名进程，再清理遗留 `.lock` 目录。用设备的稳定标识，避免跨设备误验。

```text
python scripts/plugin-audit.py exports/registry.sqlite --device test-pc --checkpoint day1.json sign --initial --key audit-key --signers allowed_signers --identity auditor
python scripts/plugin-audit.py exports/registry.sqlite --device test-pc --checkpoint day2.json sign --previous-checkpoint day1.json --key audit-key --signers allowed_signers --identity auditor
python scripts/plugin-audit.py exports/registry.sqlite --device test-pc --checkpoint day1.json verify --signers allowed_signers --identity auditor
```

可信签名人文件每行由身份名（如 auditor）、空格和 OpenSSH 公钥组成。首次签名建立信任起点。验签时同时校验 .sig、设备、序号、内容摘要、前向关联和已签名位置。signed_through 是签名覆盖的最后一条，之后的事件仅核对链内一致性。部署方决定签名频率，保护最新签名文件免于替换。工具不会在运行机生成生产密钥或自动上传记录。
