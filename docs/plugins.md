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
