# DSH MCP Proxy

[English](README.md)

Tauri 本地应用将用户配置的 MCP 接入已认证的 DSH Web，独立 DSH 插件负责远端准入、
路由和回调。应用运行时使用 Rust，不携带 Node 或本地 DSH。外部 MCP 自身需要的解释器仍由用户提供。

```mermaid
flowchart LR
  Web[已认证 DSH Web] -->|URI| App[Tauri 窗口与托盘]
  App --> Host[原生监督进程]
  Host --> Service[原生后台服务]
  Service <-->|HTTPS 和 WSS| Plugin[DSH 插件]
  Service --> MCP[用户配置的本地 MCP]
```

项目交付[桌面应用](packages/mcp-proxy/README_CN.md)和 [DSH 插件](packages/dsh-plugin/README.md)。插件打包[内部协议库](packages/mcp-proxy-protocol/README.md)，原生应用用 Rust 实现同一协议。旧 Node 实现仅用于测试。

功能范围见[需求](docs/origin/requirement.md)，部署参数见[配置](docs/origin/proposal.md#本地应用)，各平台的实测范围见[验收记录](docs/origin/proposal.md#验证与证据)。

## 开发

以下命令均从仓库根目录执行。需要 Node **22.x 且 >=22.19** 和 pnpm **>=11**。桌面开发还需要 Rust 和对应平台的 [Tauri 前置依赖](https://v2.tauri.app/start/prerequisites/)。Windows 使用 WebView2。

```sh
pnpm install --frozen-lockfile
pnpm build:protocol
```

| 开发对象 | 首次准备 | 启动 |
| --- | --- | --- |
| 桌面应用 | `pnpm -F jshow-mcp-proxy init:local dev` | `pnpm dev:app` |
| DSH 插件 | `pnpm -F @jshow/dsh-plugin-mcp-proxy init:local dev` | `pnpm dev:plugin` |

Tauri 使用已准备的私有环境并启动 Vite。插件同时监听服务端和客户端构建，两端均产出 ESM 和 CommonJS 后才启动 `https://localhost:3444` 的 DSH。已有插件产物和开发环境时，可用 `pnpm dev:plugin:dsh` 单独启动宿主。修改协议库后需显式重建。

根目录的 `pnpm init:local` 先初始化插件的 dev、build 环境，再准备桌面开发环境。仅准备插件 build 环境时使用 `pnpm -F @jshow/dsh-plugin-mcp-proxy init:local build`。清理或构建前先退出开发进程。`pnpm clean` 依次执行各包的清理命令，核对工具进程归属并保留私有身份和配置。

## 构建与验证

执行 `pnpm build:protocol` 后，运行 `pnpm build:app` 即可打包当前宿主目标。它转发到桌面包的 `build`，由打包脚本准备资源，并将安装包和回执写入 `packages/mcp-proxy/release/<target>/`。根目录 `pnpm build` 会清理工作区、构建协议库，再顺序运行 `build:plugin` 和 `build:app`。指定平台或架构时使用下表命令。

| 交付物 | 仓库根目录命令 | 目标 |
| --- | --- | --- |
| Windows NSIS | `pnpm build:app:win`、`pnpm build:app:win:32`、`pnpm build:app:win:64` | x86 和／或 x64 |
| macOS DMG | `pnpm build:app:mac`、`pnpm build:app:mac:intel`、`pnpm build:app:mac:arm` | Intel 和／或 ARM |
| Linux DEB | `pnpm build:app:linux` | amd64 |
| DSH 插件 | `pnpm build:plugin` | 归档、安装工具和发布元数据 |

桌面平台打包在对应操作系统上执行，每次只编译一次前端。安装包和回执位于 `packages/mcp-proxy/release/<target>/`，插件交付物位于 `packages/dsh-plugin/release/`。安装插件前先停止 DSH，再按 `install.mjs` 同目录的 README 操作。

- **核心验证。** 执行 `pnpm build:protocol` 后运行 `pnpm verify`，会检查前置条件、准备桌面开发环境、构建插件与前端，并执行质量检查和测试。`pnpm verify --plan` 可预览步骤，执行报告保存在 `logs/verify/`。
- **单独检查。** `pnpm check` 运行 TypeScript、Oxlint 和 Oxfmt，`pnpm check:fix` 修复 lint 和格式问题。`pnpm test` 顺序运行三个工作区的测试，应用包先跑 Vitest 再跑 Cargo。新检出仓库单独跑测试时，先构建协议库，再执行 `pnpm -F @jshow/dsh-plugin-mcp-proxy build` 和 `pnpm -F jshow-mcp-proxy build:ui`。应用 Vitest 的筛选条件传给 `pnpm -F jshow-mcp-proxy test:ui`。
- **DSH 验收。** 插件打包后，运行 `pnpm -F @jshow/dsh-plugin-mcp-proxy test:installer` 验证首次和重复安装。插件编译后，运行 `pnpm -F @jshow/dsh-plugin-mcp-proxy test:startup` 验证隔离环境中的认证启动。
- **原生验收。** 平台打包后，运行 `pnpm -F jshow-mcp-proxy test:product --target win-64` 和 `pnpm -F jshow-mcp-proxy exec node scripts/acceptance/installer.mjs --target win-64`，将示例目标替换为实际构建目标。Windows 执行当前用户的 NSIS 安装与卸载，macOS 挂载 DMG，Linux 解包 DEB。
- **浏览器验收。** 两个交付包打包后，在交互式 Windows 桌面运行 `pnpm -F jshow-mcp-proxy test:browser --target win-64 --plugin-release ../dsh-plugin/release/release.json`。发布元数据路径相对于应用包解析。夹具复制元数据指定的归档并校验哈希。`--preflight` 检查环境，`--startup-only` 验证 Chrome、Edge 和 DSH 冷启动。

`pnpm verify --release` 会打包插件，并把发布元数据传给 Windows 浏览器验收。用 `pnpm verify --release --plan` 可预览当前宿主的步骤。本地验证 Intel 时，发布计划和上述两条原生验收命令均传入 `--target mac-intel`。

```text
master 推送         -> Verify -> 跨平台打包与验收
其他分支推送或 PR   -> Check  -> Ubuntu 上运行 pnpm check + pnpm test
手动 Release        -> Verify -> 验收通过后发布
```

Check 会先准备测试所需的协议库、插件和前端输出。PR 创建、更新提交或重新打开时运行 Check。Verify 覆盖两种 Mac DMG，手动运行时可用 `mac_intel_runner` 覆盖 Intel runner。

## GitHub 发布

在根目录、桌面应用和插件的 `package.json` 提交相同的 `major.minor.patch` 版本号。在默认分支选择 **Actions → Release → Run workflow**。构建和验收通过后，流程发布 `v<版本>`，按类别汇总自上一正式发布以来的更新，并附完整对比链接。首次发布从本次发行提交的完整历史生成摘要。

工作区测试通过 `release:notes` 命令验证 Git 历史中的发布区间。

发布附件包含 Intel Mac 的 `mac-proxy_<version>_intel.dmg`、Apple 芯片 Mac 的 `mac-proxy_<version>_arm.dmg`、Windows x64/x86 NSIS、Linux amd64 DEB、完整 DSH 插件安装归档和 `SHA256SUMS.txt`。将插件归档解压到同一目录，按其中的 README 安装。每个版本只能发布一次。

项目采用 MIT 许可证，交付物保留项目许可证和依赖声明。
