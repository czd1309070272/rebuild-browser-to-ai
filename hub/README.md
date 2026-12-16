# AIB Hub · H3 单实例管理台

部署单元在同一开发分支的独立 Cargo 工作区。Hub 使用 PostgreSQL，浏览器管理页与 API 同源。仅向管理员开放接入、成员授权和审计，Agent 仅能查看当前获授权设备。H3 仅负责目录和状态。

## 部署

在 hub 目录为 AIB_DB_PASSWORD 和 AIB_HUB_ADMINS 提供机密环境变量。前者使用独立随机十六进制值，后者是工作区名映射到管理员随机凭证的 JSON 对象。工作区名用英数字、下划线或短横线，凭证至少 32 个字符，建议独立的 32 字节随机数转十六进制。启动时按当前配置事务替换管理员列表。不要将真实值写进仓库。

```powershell
docker compose config --quiet
docker compose up -d --build
```

默认只发布本机 127.0.0.1:7810。局域网和公网客户端使用已有反向代理提供的 HTTPS 域名，转发 /api/link 的 WebSocket 升级并关闭请求体和授权头日志。网关只允许 HTTPS，明文例外仅为 http://127.0.0.1。数据库使用隔离的内部连接，不对外发布。单实例运行，暂不支持多副本。停止用 docker compose down，保留数据库卷。

## 加入与授权

1. 管理员在网页输入工作区凭证，点「接入网关」，取一次性注册码，10 分钟有效。管理凭证仅在页面内存中使用。
2. 在 AIB「设备与网关 → 加入 AIB Hub」输入站点根地址、显示名称和注册码。CLI 可用 `aib gateway join <origin> <name>` 从标准输入读一行注册码，避免把注册码放进进程参数。加入会启动后台连接，关闭窗口后仍有效。
3. 在启动器逐台共享，也可用 `aib gateway share-host` 或 `aib gateway share <id>`。默认不共享本机或节点。取消使用 unshare-host 或 unshare。网关每约 5 秒上报已共享列表，空闲断线后自动重连。服务端缺少心跳或断开后标记不可达。
4. 网页「授权」创建 Agent，凭证有效 24 小时。到「设备」按设备授予一小时的内置测试页访问权限。可随时从授权列表撤销。停止共享后，下一次上报移除该设备授权。授权与配对相互独立。
5. `aib gateway stop` 只停止本机网关后台连接和地址更新，start 恢复。leave 清除本机成员凭据并取消本机共享。管理员还须在 Hub 端注销旧网关以撤销服务端身份，再注册同 ID。注销后设备不可见，保留历史审计和网关记录。不要同步或提交 AIB_HOME/gateway/membership.json 和 identity.json。

## 源码验证

在仓库根目录运行。需要 Node、PostgreSQL 17 命令行、Python requests 和 websockets 16。设置 AIB_HUB_SCREEN 为临时 PNG 路径可额外使用 Python Playwright 和系统 Edge 做渲染检查。

```powershell
npm.cmd ci --prefix hub/web
npm.cmd run build --prefix hub/web
cargo build --locked --release -j 2 --target-dir target-dev
cargo build --locked --release -j 2 --manifest-path hub/Cargo.toml --target-dir target-dev
python hub/tests/acceptance.py target-dev/release/aib-hub.exe target-dev/release/aib.exe
```

测试只启动回环临时数据库和独立 AIB_HOME。手工运行后端时从 hub 目录启动并设置 DATABASE_URL 和 AIB_HUB_ADMINS。不要用现有业务数据库做测试。H3 已验证两个模拟网关、三个设备、两个工作区和一个实际 AIB 网关，网页经 Edge 检查。Docker 引擎未启动，仅静态检查了 Compose。
