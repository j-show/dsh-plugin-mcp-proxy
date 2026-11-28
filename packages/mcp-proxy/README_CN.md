# jshow-mcp-proxy

[English](README.md)

私有 Tauri 应用，监督进程、后台服务、MCP 客户端、DSH 连接、受保护存储和 URI 生命周期均由 Rust 实现。
不携带 Node、DSH CLI、node_modules 或 JS sidecar；WebView 使用打包的前端 JS。
外部 MCP 需要的解释器仍由用户提供。

## 开发

先在仓库根目录运行 `pnpm build:protocol`。以下命令从 `packages/mcp-proxy` 执行。

```sh
pnpm init:local dev
pnpm dev
```

`pnpm init:local` 与 `pnpm init:local dev` 均生成 `.local/dev/package-dev.json`。`pnpm dev` 使用它启动 Tauri 和 Vite。开发资源、许可证、预设或开发目标发生变化后，重新初始化开发环境。

新开发环境使用 `.local/dev`，已有且归属当前仓库的 `.local/dev/tauri` 环境原位复用。初始化保留私有配置和身份，将开发资源写入开发环境的 `prepared/<target>/distribution/resources`。调试 GUI 启动时校验目录归属和服务位。DSH 联调可使用插件开发宿主或已部署的 DSH，并配置匹配的来源和 CA 预设。

清理或构建前先退出 Tauri。`pnpm clean` 清理前端产物和受管工具记录，保留私有环境、资源与原生缓存。

## 应用与数据

调用已派发后若触及本地时限，代理报告结果未知。下游工具可能已写入文件，代理不会重放调用。

GUI 管理全部 DSH 共用的 MCP 列表，并可单独断开某个 DSH。已保存的 MCP 在启动时离线，仍可在 GUI 查看和删除。健康服务继续提供工具，离线服务恢复后自动更新目录。每条 DSH 连接确认某个目录版本后，才可使用该版本调用工具。关闭窗口仅隐藏，托盘退出等待原始
自有服务及 MCP 进程结束。保留 `--config`、`--start`、`--stop`、`--associate`、
`--install`、`--uninstall`、`--help`；配置路径相对启动目录，URI 操作拒绝接管未知所有者。

| 数据    | 位置                                              |
| ------- | ------------------------------------------------- |
| Windows | `%LOCALAPPDATA%/McpProxy/data`                    |
| macOS   | `~/Library/Application Support/McpProxy/data`     |
| Linux   | `${XDG_DATA_HOME:-~/.local/share}/mcp-proxy/data` |

保留配置和身份格式；仅在写锁内迁移明确识别的平铺凭据，保留原值，拒绝歧义或损坏输入。
显式 `DSH_HOME` 仅用于旧 URI 回执位置和 `.env` 兼容读取，不启动 DSH profile；
如安装时设置过，卸载时使用相同值。Windows v1 回执沿用历史 `node` 字段名，桌面安装中的值是原生程序路径。

## 打包与验证

在应用包运行 `pnpm build`，或在根目录运行 `pnpm build:app`，可直接生成当前宿主的安装包。包内的 `build:win`、`build:mac`、`build:linux` 在匹配的宿主系统上执行，Windows 和 macOS 也可指定单个架构。每次平台打包只编译一次前端，各目标嵌入 `dist`，回执记录原生程序、安装包和资源库存。v2 资源库存记录目标对应的 URI helper、公开预设、项目与依赖许可证，原生构建绑定目标、资源摘要与源码标识。打包资源位于 `.local/build/<target>`，与手动 Tauri 资源分开保存。本包的 `release/<target>/` 存放发布用安装包和回执。最新构建回执位于 `release/product-build.json`。发布文件替换失败时，打包工具会一起回滚安装包和回执。

`pnpm test` 先运行 `test:ui`（Vitest），再运行 `test:rust`（启用默认特性的 Cargo 测试）。`pnpm test:rust:core` 验证不启用桌面特性的核心库，`pnpm test:rust:interop` 验证协议、凭据、存储、TLS、MCP 和 DSH 互通，`pnpm test:rust:host` 使用空运行时 PATH 验证原生程序。旧 TS 后端仅在 `tests/reference` 中提供测试依据。工作区类型、lint 和格式检查使用 `pnpm -w check`。

验收命令复用 `.local/acceptance/` 下的固定目录。每项产品用例使用独立的 `test-product-*` 目录，重跑时保留尚未确认清理的配置。Windows 用例在写入测试文件前为该目录设置私有 ACL。产品、安装器、浏览器和原生宿主验收成功后清理私有文件，失败时保留现场。原生宿主成功报告位于 `.local/reports/native-host.json`。同项重跑前可先复制需要的诊断。安装器遗留的安装或挂载须先解除，再重试验收。浏览器验收若留下 `cleanup-required`，请先核对进程、证书和 URI 清理记录，再移除标记。CI 从 `.local/reports/` 收集脱敏报告。

平台打包后，在本包运行 `pnpm test:product --target win-64` 和 `node scripts/acceptance/installer.mjs --target win-64`，替换为实际构建目标。Windows URI 启动器声明 `mcp-proxy` 为浏览器确认提示使用的程序显示名称。完整浏览器验收校验原生 URI 回执，并使用同一打包应用的 `--uninstall` 清除本轮注册。浏览器验收传入 `--plugin-release ../dsh-plugin/release/release.json`，省略时使用 `.local/browser-plugin.tgz`。插件打包命令和 Windows 桌面条件见[根目录构建与验证说明](../../README_CN.md#构建与验证)。

部署参数与各场景的实测范围见[配置](../../docs/origin/proposal.md#本地应用)和[验收记录](../../docs/origin/proposal.md#验证与证据)。
