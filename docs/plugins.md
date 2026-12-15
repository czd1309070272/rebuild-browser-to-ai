# 选择插件开发指南

[设计与验收目标](plugin-architecture.md) · [系统架构](architecture.md)

## 开发环境

使用开发版 `aib.exe`，从仓库根目录执行。也可在空目录里用 `aib plugin init my-selector` 创建独立副本。版本号为三段十进制整数，提交不同内容时递增版本。

```powershell
$bin = ".\target-dev\release\aib.exe"
$report = & $bin plugin test plugins/batch-select --reason "initial" | ConvertFrom-Json
if ($LASTEXITCODE) { throw "verification failed" }
& $bin plugin install plugins/batch-select --digest $report.digest
& $bin plugin enable batch-select@0.1.0
& $bin plugin discover --task 批量选择 --component cascader
& $bin plugin history batch-select
```

`test` 运行内置的 200 行与异常样本，校验唯一匹配、同名、重复、禁用与已选项。`--parent 0.1.0` 指定父版本，默认用当前活动版本。请勿在 `--reason` 中写入名单、凭据或其他敏感信息。`report ID@VERSION` 查询测试结果。`diff ID V1 V2` 输出两份快照供比较。`pin ID` 固定当前版本，`unpin ID` 解锁。`rollback ID --to VERSION` 只切换已安装且通过测试的版本。`disable ID` 后可 `remove ID@VERSION`，保留历史。

## 插件接口与边界

- 当前只支持 `selection.v1`。清单和单文件 JS 见 [batch-select](../plugins/batch-select)。函数 `plan({input, options})` 接收字符串数组和带 path、disabled 的选项，按每条输入返回零基下标或 null。宿主独立核对匹配关系。插件没有浏览器、网络、模块加载或文件接口。
- 只有执行和测试才启动 QuickJS 子进程。脚本堆上限 32 MiB、脚本时限 2 秒、进程等待上限 5 秒。该实现面向受信任的本地开发者。工作进程沿用调用者系统身份，未提供独立 OS 沙箱或受保护安装，不运行未知来源的包。
- `AIB_HOME/plugins` 下的 SQLite 记录版本、活动指针和串联摘要事件。`objects/` 以 SHA-256 保存清单和源码。摘要校验能发现意外修改。同身份可写入数据库时仍能重写历史，尚无外部签名检查点和身份认证。审计按本机保存。
- 管理命令为 CLI 功能。MCP 会话不自动授予插件管理权限。运行器与开发目录分离，编辑草稿不会改变已安装版本。

## 绑定页面控件

先在目标会话执行 read 确认最新编号。输入文件使用 UTF-8 纯文本，每行一项，最多 1000 项、256 KiB。默认只预览。

```powershell
aib plugin run batch-select --session demo --target 1 --file members.txt --preview
aib plugin run batch-select --session demo --target 1 --file members.txt --apply --task-id trial-01
aib plugin audit batch-select --task trial-01
```

原生多选框按 20 项一批处理。Element Plus 级联框需先聚焦搜索框并输入过滤词，使用搜索结果中的完整路径。每批重新核对目标和原选项，变化或回读失败时停止。关注 skipped 中的行号与原因。若遇到 run.review，先查看实际页面，再以新任务 ID 重做预览。重复执行会跳过已选项。页面自身的选择事件可能触发保存，实际应用需有相应授权。

## 远端执行

两端先分别验证、安装、启用同一包。控制端读取名单，发送结构化行和本地启用版本摘要，远端仅调用已启用且摘要一致的插件。沿用 AIB 原连接，建议在受信网络或 SSH 隧道内使用。远端服务不接收插件源码或管理命令。

```text
aib --remote pc2 --session demo plugin run batch-select --target 18 --file members.txt --preview
aib --remote pc2 --session demo plugin run batch-select --target 18 --file members.txt --apply --task-id trial-02
aib --remote pc2 plugin status batch-select --task-id trial-02
aib --remote pc2 plugin cancel batch-select --task-id trial-02
```

任务 ID 在执行端按插件去重。断线先查状态，取消在下一批开始前生效，已发生的页面变更保留。控制端 audit 可查看回执是否核对成功。级联搜索结果必须覆盖折叠标签中的全部已选项，否则停止并提示检查。UAT 单次测得 200 个完整路径追加 20.638 秒，重复执行新增 0。计时来自执行端，不含登录和预先筛选。
