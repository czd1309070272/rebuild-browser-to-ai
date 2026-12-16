---
name: wecom-uat-draft
description: 使用正式安装的 AIB及 batch-select 插件重填壳牌企微 UAT 客户群发草稿，核对员工、客户条件、图片与定时。仅用于获准覆盖当前测试草稿的演练，禁止生产、创建任务或发送。
---

# 企微 UAT 草稿演练

执行端需要支持 `--after-read` 和 `read --fresh`。每次操作都从返回的新页面定位控件，异步筛选后、缺项重查和最终核验单独强制回读。

从本技能目录运行。需要本机 Python 3、SSH 已配置信任的 Windows 测试机、已登录且停在新建客户群发的AIB 会话（可见或无头）。默认使用远端 `%USERPROFILE%\.aib\bin\aib.exe`，旧配置请移除 `home`。仅使用用户提供的本地 JSON 配置，不将名单或连接配置写入仓库。

1. 运行 `python -B scripts/run.py "<配置文件>"` 检查参数，默认不操作页面。
2. 用户已授权重填该 UAT 测试草稿并按名单选择员工时，运行 `python -B scripts/run.py "<配置文件>" --replace-uat-draft` 一次。为命令留出 120 秒，若 Shell 返回会话 ID 则等待该进程结束。此操作刷新表单、调用插件预览、绑定一次任务并追加名单，选取素材库图片，核对预览。停在创建前，保留会话。
3. 仅当退出码为 0 且看到 `VERIFIED_NO_SUBMIT` 时报告通过。分别报告插件耗时、全流程 verified、主机往返、人数和客户估数。估数为 0 时明确说明。
4. 出现登录、验证、权限缺失、页面结构变化或回读不一致时停止，保留现场并报告失败环节。不要改写策略、改脚本、盲目重跑或手动补填。禁止点击创建或发送。

配置字段包括 SSH 配置文件名 `sshConfig`、主机别名 `host`、计算机名 `computer`、会话 `session` 和插件 `digest`。业务字段为 `employees`（1–5 个完整路径）、`filter`、`title`、`body`、`tag`、`asset`、`start`、`end`、`sendAt`、`endAt`、`submit=false`。日期用 YYYY-MM-DD，时间另加 HH:mm:ss。日期范围限当前日历面板同月，标签和图片须在默认列表可见。执行机已有策略须允许该会话在 UAT 使用 selection.read 和 selection.append。