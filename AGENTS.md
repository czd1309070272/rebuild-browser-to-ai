# AIB 维护约定

先读 [架构与目录](docs/architecture.md)，用 `git status --short` 确认已有改动。只同步本次影响的文件。

| 改动 | 同步检查 |
|---|---|
| 命令、参数、返回值 | `src/cli/args.rs`、`src/mcp/tools.rs`、`README.md`、`skills/aib-*/SKILL.md` |
| 模块、目录、调用链、数据位置 | `docs/architecture.md`，入口变化同步 README |
| 启动、配置、远程协议 | `config/`、`launcher/`、`scripts/`、README 和对应回归 |
| 新增需限速的操作 | 在执行端复用 `src/pace.rs` 的 `acquire()`，按逻辑动作计数，批量逐项计数。沿用启动器四档，补限速回归 |
| 修复或新增行为 | 补单测或回归。新增套件登记 `tests/run_all.py`，在 `.gitignore` 放行脚本和夹具 |

- CLI 与 MCP 共用 Runner。业务逻辑放对应模块，勿复制两份。插件改动同步 docs/plugins.md，区分实现与草案。
- 按 [验证流程](docs/architecture.md#验证与清理) 测试，Cargo 限 `-j 2`。变更内嵌技能时重建启动器。
- 不覆盖在用版本，不提交凭据、二维码、会话、证据和构建产物。清理前确认路径及用途。
- 提交前检查 `git diff --cached --check` 和暂存清单，说明测试结果及未验证项。
