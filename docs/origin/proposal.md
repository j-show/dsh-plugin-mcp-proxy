# DSH 本地 MCP 接入技术方案

本方案描述当前仓库的两项交付、协议和运行边界。需求及完整产品判据见[需求](requirement.md)。下文源码位置相对于仓库根目录，命令默认在根目录运行。

## 部署与模块

仓库包含应用、DSH 插件和独立协议共享库三个 workspace，其中仅前两个是交付产物。协议由 `@jshow/mcp-proxy-protocol` 提供，插件以内联 JS 实现消费，原生应用使用公开类型及合成向量验证 Rust 协议实现；DSH 插件通过相对路径直接组合 host/agent/browser/ui。客户端元数据仅登记在插件父包，子组件使用父作用域拥有的 Cordis fiber，保留启动、释放和失败回滚顺序。

```mermaid
flowchart TB
  subgraph Remote[每个独立 DSH 部署]
    Web[既有 Web 与鉴权] --> Browser[browser 关联及提交适配]
    Browser --> Host[host 设备及目录登记]
    Agent[agent 轮次绑定与回调] <--> Host
    Agent --> Log[DSH Session 事件与附件]
    UI[ui 连接状态及人工回答] <--> Browser
  end
  subgraph Desktop[一个本机连通应用]
    GUI[Tauri 窗口与托盘] -->|窄 IPC| Supervisor[同一 Rust 程序的监督角色]
    Supervisor --> Runtime[原生后台服务]
    URI[原生 URI 入口] -->|私有控制通道| Runtime
    Runtime --> Channels[按 DSH 地址独立通道]
    Channels --> Routes[不可变调用归属]
    Routes --> Pool[共享本地 MCP 池]
    Pool --> MCP[stdio 或 HTTP/SSE MCP]
  end
  Web -->|操作系统 URI 激活| URI
  Channels <-->|经过 TLS 校验的 HTTPS 和 WSS| Host
```

| 实现位置                                   | 所有权                                                     |
| ------------------------------------------ | ---------------------------------------------------------- |
| `packages/mcp-proxy/src`                   | WebView 前端与脱敏管理契约                                 |
| `packages/mcp-proxy/src-tauri`             | Rust 窗口/托盘、单实例、IPC 来源限制、资源完整性与原生打包 |
| `packages/mcp-proxy-protocol`              | ID、帧校验、身份挑战、目录、关联、调用及回调结算           |
| `packages/mcp-proxy/src-tauri/src/runtime` | 原生 MCP／远端通道、共享池、配置凭据、配对、控制与生命周期 |
| `packages/mcp-proxy/tests/reference`       | 仅用于兼容性向量和独立回归的旧 TS 实现，不构建或交付       |
| `packages/dsh-plugin/src`                  | 一个公开 Cordis 组合入口，拥有子插件的挂载与释放           |
| `packages/dsh-plugin/src/host`             | 接入、设备公钥登记、目录缓存、关联事务、调用与人工等待     |
| `packages/dsh-plugin/src/agent`            | 输入/轮次绑定、工具注册、sampling、elicitation 事件        |
| `packages/dsh-plugin/src/browser`          | 既有已认证 Connection 请求上的关联及 prompt 适配           |
| `packages/dsh-plugin/src/ui`               | 浏览器连接状态、设置入口和 elicitation UI                  |

插件的父 Loader 条目先激活 host，再激活 agent、browser，验证 UI 配置后激活 ui；每一步等待子 fiber 进入 ACTIVE。任一步失败会等待所有已创建的 fiber 释放后再报告失败，正常卸载使用同一个释放过程。[插件入口](../../packages/dsh-plugin/src/index.ts)

## 桌面进程、运行时与单实例

Tauri 程序、监督角色、后台服务及维护／恢复命令均由同一 Rust 可执行文件承担，不携带 Node、DSH CLI 或 node_modules。Windows 可补装 WebView2。
启动前按编译时绑定的摘要校验 v2 Rust 库存、目标及全部资源；开发模式和原生产物验收不能混淆，验收不修复损坏产物。
配置、身份、日志和工作文件在独立用户目录保存；Windows 保留原有数据位置。
前端目录相对 `src-tauri` 配置并嵌入程序。Tauri 的 URL/目录配置判别可能把 Windows 绝对盘符解析为 URL；GUI 启动因此要求 Directory，导航来源限制不允许以 `file:` 绕过。

桌面通过私有 stdio 与原生监督角色通信；服务、管理和恢复通过校验 OS 进程身份的私有通道协作。前端不执行 MCP。
原生服务直接拥有 MCP 池、HTTPS/WSS、身份和受保护存储，不初始化客户端 DSH profile。Windows 背景服务不继承维护命令的管道句柄。
Windows Job 约束后代进程，x86/x64 使用匹配的结构尺寸；HTTP/SSE 外部服务不由应用停止。
Rust 在首个启动 RPC 前建立 Windows Job／Unix 私有 session。Unix 的 MCP 保持独立进程组但继承该 session；退出保留未回收的原始 leader，清理同一 session 内的自有组后才回收，未知检查禁止后续 Drop 信号。恢复仅处理已验证的进程创建身份、镜像和配置；控制通道消失不代表清理结束。
内核归属范围内的残留进程可在宽限后清理；采用的外部既有服务仍须验证原身份，失败不放行退出。普通 NSIS 卸载在删除运行时前移除记录归属的 URI，验证失败便中止。

GUI 的 Tauri 单实例机制复用窗口。后台服务通过固定机器命名管道 `\\.\pipe\dsh-mcp-proxy` 的首实例所有权排他；不以 PID 超时抢占，也不监听固定本地 TCP 端口。B3 要求跨工作目录、profile 和操作系统登录会话成立；跨 Windows 用户的排他性及管道权限仍需专门产品验收，不能把同用户测试当作已完成证明。

窗口关闭隐藏到托盘，菜单显示连接状态与退出，退出不二次确认。WebView 没有 Node API，
Rust 只接受本地 main 窗口来源的固定管理命令；前端不能派发 native activation 或任意 shell。
保留 CSP、导航限制、配置校验和管理回复脱敏。托盘交互另按平台原生环境验收。

## Web 激活、配对及本机关联

```mermaid
sequenceDiagram
  participant W as 已登录的 DSH Web
  participant H as DSH 插件
  participant O as 操作系统 URI 入口
  participant L as 本地服务
  W->>H: begin 创建浏览器绑定的一次性票据
  H-->>W: 带版本 地址 票据的 URI
  W->>O: 用户点击连接并由系统唤起
  O->>L: 私有 IPC 转发激活
  L->>H: TLS HTTPS 兑换票据及设备持有证明
  H->>H: 原子消费票据和登记设备公钥
  L->>H: WSS 新挑战 身份证明 发布目录
  H-->>L: 接入及目录确认
  L->>H: association 帧携带 requestId
  H->>H: 核验本通道设备已兑换对应票据并确认关联
  W->>H: 原浏览器调用 finish 领取关联
  H-->>W: 浏览器专属 HttpOnly 关联 cookie
  W->>H: 正常 prompt 请求携带 cookie
```

设备登记不需要 sessionId，可以早于会话创建。Web 不扫描局域网或本机端口；它通过操作系统 URI 把一次性事务送给这台电脑的唯一服务，服务器只有验证该设备和原浏览器事务后才建立关联。新建会话、重开会话都使用该浏览器的有效关联提交输入。

新 GUI 地址使用 device 模式：每个规范 HTTPS origin 独立持久 Ed25519 身份，配对请求证明覆盖来源、票据及公钥；重连使用新挑战，不以声明 endpointId 代替认证。首地址激活自动连接，不增加应用内允许/拒绝对话框。仍遵守浏览器/操作系统自身提示及 DSH 既有鉴权。

URI v2 包含 `mcp-proxy://associate/<一次性票据>?v=2&origin=<编码的HTTPS来源>`，其中票据是 43 个 base64url 字符，按一次性敏感值处理；不得携带可复用凭据、MCP 命令、文件路径或工具参数。激活只授权本地连接该来源，不证明是哪一个网站触发了操作系统唤起。部署者必须理解自动连接的信任选择；TLS 不关闭，激活不能携带 CA。

配对成功才发布服务器条目。手动断开持久保存 `enabled:false` 并隔离更早的未完成激活；只有后续新激活可以重新启用。其他服务器和共享 MCP 池继续运行。旧式无查询参数的 URI 只含 requestId。原生服务要求配置中恰有一个 legacy 来源才接受这种激活；来源不明确时拒绝。device 模式使用含 HTTPS origin 的 v2 URI。

Web 在已认证的 Connection 扩展点登记 POST /api/mcp-proxy/begin、finish、status、revoke、elicitation/pending 和 elicitation/respond。begin 生成绑定浏览器的一次性票据；device 模式下，host 仅在该通道已有目录且该 endpoint 确实兑换过对应票据时接受 association。finish 将 requestId 与原浏览器标识一起核验后返回 bound；status 另行检查当前连接，可能返回 unbound、unavailable 或 connected。关联 cookie 带 Secure、HttpOnly、SameSite=Strict 和过期时间。revoke 解除浏览器关联，GUI 的 disconnect 则改变该 DSH 连接的持久意图。普通 /api/session/prompt 沿用既有登录及拒绝策略；服务端从可信请求上下文绑定输入，不接受客户端自报的设备身份。

## 输入与轮次绑定

browser 子插件仅在已认证的正常 prompt 提交中解析关联，在请求生命周期内登记 admission。agent 从实际 `agent/inbox/inserted` 取得消息 ID 记录输入绑定；不改核心请求结构、消息来源类型或 agent-loop。

`turn/start` 观察下一输入；`agent/inbox/claimed` 在模型组装前同步选择已经就绪的 endpoint、连接 generation 和不可变 catalog revision，追加轮次事件并注册工具。这里不发网络请求。明确选择但设备不可用时失败；无关联的普通输入不获得本地工具。排队消息保留自己的绑定，另一电脑打开页面不改变已执行轮次。

后续轮次可以使用另一电脑及其目录。同一轮次内引导继续使用原设备，不能用当前浏览器覆盖原调用。工具执行器再次检查 live Agent、固定状态、代际、目录和服务 incarnation；模型可见过滤不能代替执行校验。已删除服务即使使用相同别名重新添加，也不能承接旧轮次的调用。

## 多 DSH 及共享 MCP 路由

每个 DSH 条目拥有独立来源、socket、认证代际及确认目录，不存在“当前 DSH”全局执行目标。远端调用按 DSH 连接、代际、远端调用 ID 共同索引，并分配唯一的本地 invocationId。sampling/elicitation、取消、迟到结果均沿不可变原归属返回，不能仅按远端 ID 分发。

同一 MCP 服务跨所有 DSH 串行执行，确保下游回调可归属；不同服务相互独立。取消需要隔离下游客户端时，先淘汰/清理该实例再恢复，排队调用等待，已派发调用不重放。此策略可能影响共享该客户端的其他已接收操作，必须按未知结果如实结算，而不是承诺所有取消对其他 DSH 都完全无感。

新增 MCP 先校验和协商，失败不保存。冷启动时已保存的 MCP 独立协商，离线项保留在 GUI，仍可删除。后台重新协商并发布目录后将其标为就绪。单项恢复超出目录预算时保持离线，同轮继续恢复其他服务。通道先订阅，再通过同一个接收器读取初始目录，以保留首次发送期间的更新。删除先阻止新调用，持久化移除并取消受影响操作，等待自有客户端退出。变更发布完整不可变目录，各通道确认后才能将其用于新轮次。旧轮次保留日志中的定义；定义、实例或目录已不可用时明确拒绝。下游自发目录变更的透明通知不属于已交付保证。

## 聚合协议与失败语义

WSS 上的 JSON 聚合协议当前为 `v:1`；URI 的 `v=2` 是另一项版本，二者不能混用。帧定义以 [protocol.ts](../../packages/mcp-proxy-protocol/src/protocol.ts) 为准，解析先校验字节上限、版本和字段，再修改状态。

| 帧类别                                                    | 含义                                                                                                                                 |
| --------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| challenge/register/ready                                  | 新代际身份挑战和准入                                                                                                                 |
| catalog/catalog-accepted/catalog-rejected                 | 带 revision 的完整目录及确认                                                                                                         |
| invoke/result/failure/cancel                              | invoke 携带 generation、revision、id、service、name、args 及相对时长 timeoutMs；result/failure/cancel 以 id 和 generation 关联原调用 |
| callback/callback-result/callback-failure/callback-cancel | 父调用、回调 ID、代际、sampling/elicitation 及响应                                                                                   |
| association/ping/pong                                     | 已准入通道按 requestId 确认浏览器关联（device 和 legacy）；ping/pong 探测存活                                                        |

| 情况                  | 必须保留的行为                                                                                                   |
| --------------------- | ---------------------------------------------------------------------------------------------------------------- |
| 派发前不可用          | 拒绝，不换设备                                                                                                   |
| 可能已派发后断线/超时 | 结果未知；不自动重发，不保证副作用未发生                                                                         |
| 同代际重复调用 ID     | 相同调用仍在执行时不再派发；如已结算，返回缓存回复。同 ID 请求内容冲突则终止该通道。迟到结果不能改写已结算的终态 |
| MCP `isError`         | 保留协议错误，不当作成功                                                                                         |
| 页面关闭              | 移除观察者，不取消已接收的服务端任务                                                                             |
| 手动断开/删除/退出    | 取消受影响调用和回调，清理拥有资源，不停止外部 HTTP 服务                                                         |

聚合结果保留原始允许 JSON。模型原生投影复用公共 DSH MCP helper，并受其内容/附件及模型模态约束；不以聚合层数据保留推断所有元数据都传给模型。

## 客户端回调

sampling 直接调用 DSH LLM 服务，采用当前会话 provider/model 和受限 token 参数，不创建递归 agent 轮次、不附加全部会话历史、不按下游偏好切换凭据。记录请求、模型流及终态，父调用取消同时取消 sampling。支持的消息模态见[能力表](requirement.md#能力范围)。

elicitation 的 live 等待由 host 的内存 `ElicitationStore` 拥有，Session 记录其请求及结果。页面关闭后存活等待继续，重开页面可按会话查询并回答；表单校验及单次结算防止多个标签页重复回答。URL 模式只向当前已认证页面提供 live URL，Session 历史移除其 URL 认证材料。**目前没有单独的历史待回答归约器或可恢复的持久 continuation 数据库**；重启后的历史展示、终态标记和完整回放仍需核验，不能声称重启后继续原等待。

roots 在本地初始化阶段即可回答，不要求已有会话。每服务固定目录转为 file URI；不选择服务端路径，不作为权限沙箱。支持任务式执行和现代 input-required 的具体协商由 Rust 客户端完成，并与锁定版本 SDK 对照验证，不通用转发所有 MCP 方法。

## 持久化与恢复

插件声明四个必须读取的 Session 事件：`mcp-proxy/input`、`mcp-proxy/turn`、`mcp-proxy/sampling`、`mcp-proxy/elicitation`。工具调用/结果、模型上下文与附件复用 DSH 既有事件。cookie、可复用连接凭据和私钥不写入这些事件。

恢复历史不恢复活连接权限。agent 读取绑定事件重建状态，但新调用必须再次满足当前存活连接、代际和目录检查；缺少绑定时不猜测设备。重启不制造旧外部操作，不重新调用模型或打开 URL。连接端设备公钥存储独立于 Session，浏览器关联的内存状态在服务端重启后需要重新建立。

公共 DSH `0.1.6-alpha.2` 的已知事件集合不认识上述四项，故采用用户已批准的最小补丁，只增加四个名字。开发安装由本项目 pnpm patch 应用；发布安装器检查**目标 DSH 安装实际解析的 session 包**，必要时在其包管理根目录应用补丁，再用公开 `dsh plugin add` 安装。需要应用补丁时，遇到覆盖该 session 包的已有补丁会拒绝继续。该白名单修复不等于两个 SDK 的完整序列化、历史 UI 或版本升级验收已经完成。

## 原生协议与受保护存储

设备使用 Ed25519，持久化 PKCS8，公开 SPKI DER 的 SHA-256 确定 endpointId。配对挑战绑定 origin、pairing 代际和票据 nonce；配对 POST 不带部署凭据或浏览器 cookie。公开 CA 预设只为指定 origin 建立信任。WSS 准入使用新挑战，device 发送 `Authorization: Device <endpointId>`，legacy 使用所配置的 Bearer 凭据。每条通道独立维护调用结果、心跳和目录确认；相同请求重复到达按原归属结算。

现代下游使用 2026-07-28 的 server/discover 和每请求 \_meta；tools/list 分页，input_required 使用 inputResponses/requestState 续接。HTTP 根据固定工具定义生成 Mcp-Param-\*，无效声明使整组镜像失效，头不匹配不重发工具。现代输出 schema 在发送调用前编译。旧版协商支持 2025-11-25、2025-06-18、2025-03-26、2024-11-05、2024-10-07；initialize 后等待 initialized 通知送达。任务工具只提交一次，轮询并取最终结果，取消时尝试 tasks/cancel。SSE 按 Last-Event-ID 通过 GET 续读，不能重发 POST。Rust 与 TS 对照验证 UTF-16 字符串、JSON 数值与属性顺序、目录指纹和注册签名。

配置采用同目录私有临时文件及原子替换；共享写锁为 `<filename>.lock`，有限等待，不凭锁龄或 PID 抢占。迁移受支持的旧 settings 前，先独占创建 `<配置文件名>.v1.bak` 保存原字节；已有备份只能在内容完全一致时复用，冲突则中止。身份文件采用 version: 1、refs、records；仅在写锁内迁移已识别平铺文档，保留其他引用和注释。损坏身份拒绝启动对应操作。Windows 新文件为当前用户/SYSTEM 私有 ACL，兼容旧管理员权限；Unix 使用 0600 文件、0700 目录。保护元数据拒绝链接，工作目录允许系统 Documents 重定向。环境变量优先于托管引用，再查启动目录和自有兼容 home 的 .env；外部 MCP 仅继承允许的环境，显式配置的 env 属于用户授权。

## 本地控制与系统集成

GUI 内部命令限于可信 main 窗口。私有监督通道支持 start/manage/activate/register/shutdown 及状态、归属、显示、退出事件。管理快照 version=2，仅返回 pid、directory、settingsFile、服务别名/传输/可用性及 DSH id/origin/状态。服务验证请求类型，长操作由服务跟踪，停止等待任务和子进程实际退出。Windows IPC 用固定命名管道及生命周期互斥量，Unix 用 /tmp/dsh-mcp-proxy/service.sock、私有目录及 flock；核对 OS 用户、进程创建身份、镜像、配置和构建标识。Windows 在恢复 stdio 进程前放入 Job。

Windows 注册使用 HKCU 的 mcp-proxy 协议和 v1 launcher.json，回执按 profile 归属和 helper 内容命名，升级保留前任以便失败重试；移除前校验所有者。历史 node 字段在桌面回执中表示原生 EXE，新回执以 desktopBuild 校验实际服务；已派发的 URI 失败不重放。Mac 使用归属回执和 LaunchServices 应用，Linux 使用归属回执及 xdg-mime desktop entry；遇未知处理器或改动的自有文件拒绝覆盖。Windows 卸载必须先成功清理所属 URI。

[原生服务](../../packages/mcp-proxy/src-tauri/src/runtime/service) · [本地控制](../../packages/mcp-proxy/src-tauri/src/runtime/control) · [URI 安装](../../packages/mcp-proxy/src-tauri/src/runtime/uri)

## 本地应用

安装后打开应用即创建缺失的空配置、启动服务并注册 `mcp-proxy://`，不要求用户执行注册表、证书或安装脚本。空服务器列表和空 MCP 列表是正常初始状态。通过 GUI 添加 MCP，再到已登录的 DSH Web“设置 → 本机连接”点击“连接这台电脑”；应用内不再要求允许，浏览器/操作系统自身提示仍可能出现。

连接以各 DSH 地址分别展示。GUI 可断开其中一个；该地址持久禁用，直到它的 Web 再次发起新激活。关闭窗口只隐藏到托盘；单击托盘显示 GUI，右键列出状态并可直接退出。退出停止自有服务和 MCP 子进程，不删除用户文件或停止外部 HTTP 服务。

| 默认位置                                        | 内容                                                                                                              |
| ----------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| `%LOCALAPPDATA%/McpProxy/data/settings.json`    | 版本化本地配置                                                                                                    |
| `%LOCALAPPDATA%/McpProxy/data/identity.yaml`    | 原生凭据存储管理的私钥材料，不应展示或提交                                                                        |
| `%LOCALAPPDATA%/McpProxy/data/dsh/`             | 兼容旧 home 的回执与原生 URI helper                                                                               |
| 安装目录中的 `resources/`                       | 公开连接预设、目标 URI helper（Windows）、项目和依赖许可证、不可变 v2 Rust 清单，不存放用户配置，也不在验收时修复 |
| `%LOCALAPPDATA%/McpProxy/bootstrap/desktop.log` | 桌面/监督进程阶段诊断，不记录激活票据                                                                             |
| 系统解析的 Documents 下 `mcp-proxy-workspace`   | 新配置的默认工作目录；可能随系统文档目录重定向而变化                                                              |

`--config <file>` 可选择已有配置，`DSH_HOME` 可覆盖既有 URI 回执与 .env 的兼容 home。显式配置中的目录和身份路径保留，应用不会把旧配置自动搬到新路径。修改 JSON 前先退出应用并备份；当前 GUI 支持 MCP 增删，没有服务编辑、服务器手工输入或全局工作目录编辑表单。外部修改不承诺自动热加载，重启后生效。

macOS 数据基目录为 `~/Library/Application Support/McpProxy`，Linux 为 `${XDG_DATA_HOME:-~/.local/share}/mcp-proxy`；
两者的配置/身份位于 `data/`，诊断位于 `bootstrap/desktop.log`。

### 本地 JSON 示例

以下为可解析的 v2 字段示例，不包含可运行的真实 MCP；替换命令、文件路径和地址后再使用。服务器列表保持空，由 Web 配对后自动写入。工作目录应事先准备，身份文件由运行时管理，不填写私钥到 JSON。示例要求 `node` 可通过 PATH 找到；脚本 `../tools/my-mcp/server.mjs` 相对于服务 cwd（此处为配置文件旁的 workspace）解析，即配置文件旁的 tools/my-mcp/server.mjs。

```json
{
  "version": 2,
  "directory": "./workspace",
  "identityFile": "./identity.yaml",
  "services": [
    {
      "service": "files",
      "transport": "stdio",
      "command": "node",
      "args": ["../tools/my-mcp/server.mjs"],
      "cwd": ".",
      "roots": ["."],
      "env": {}
    },
    {
      "service": "http_tools",
      "transport": "streamable-http",
      "url": "http://127.0.0.1:9000/mcp",
      "headers": {}
    },
    {
      "service": "legacy_tools",
      "transport": "sse",
      "url": "http://127.0.0.1:9001/sse",
      "headers": {}
    }
  ],
  "servers": []
}
```

| 字段                    | 规则                                                                                                         |
| ----------------------- | ------------------------------------------------------------------------------------------------------------ |
| version                 | 当前为 `2`，顶层拒绝未知字段                                                                                 |
| directory、identityFile | 必填；相对路径相对于 settings.json 所在目录解析                                                              |
| services                | 共享于全部 DSH；`service` 唯一，匹配 `[A-Za-z0-9_-]{1,32}`                                                   |
| transport               | `stdio`、`streamable-http` 或 `sse`                                                                          |
| command、args、env      | stdio 专用；command 非空；args 是字符串数组，不是 shell 命令行；env 为字符串字典                             |
| url、headers            | HTTP/SSE 专用；仅 http/https，不接受 URL 用户名密码；headers 为字符串字典                                    |
| cwd、roots              | 相对于顶层 directory；省略 cwd 使用 directory，省略 roots 使用 cwd，显式 `[]` 返回空 roots；均不构成访问沙箱 |
| servers                 | 默认自动管理，不复制其他电脑的身份引用；同 origin 或同 id 重复会拒绝配置                                     |

每个自动登记 server 包含 `id`、规范 `origin`、`enabled`、`mode:"device"`、`identityRef`，可有本地 `caFile` 和 `upgradePath`。origin 必须是没有路径及尾随 `/` 的规范 HTTPS origin；密钥存于 identityFile，JSON 只保存引用。legacy 条目还要求 `credentialRef`，只供旧配置迁移使用。不要手工构造配对密钥来替代 Web 激活。

GUI 参数按行填写；环境变量/请求头输入 JSON 对象，roots 按行填写目录。GUI 保存后的列表不回显秘密，但 stdio env 和 HTTP headers 在本地配置中仍是明文，需按用户敏感文件保护。DSH 凭据引用从隐式继承环境中排除；显式下游 env 是用户授权配置，不应填写 DSH 私钥或部署秘密。

### 管理命令与移除

普通启动打开配置 GUI。发布版单独传 `--start` 以隐藏窗口启动桌面应用；显式传 `--config <文件> --start` 则以维护命令启动或接入同配置的后台服务。支持 `--help`、`--associate <URI>` 和以下维护命令。相对配置文件从调用目录解析，安装与卸载使用相同的 `DSH_HOME`。

```bat
.\mcp-proxy.exe --config ".\settings.json" --stop
.\mcp-proxy.exe --config ".\settings.json" --install
.\mcp-proxy.exe --config ".\settings.json" --uninstall
```

macOS/Linux 使用对应安装中的 `mcp-proxy` 程序，参数相同；`--config ./settings.json` 相对于启动命令所在目录解析。

Windows 普通卸载会在删除程序和随包资源前执行自有 URI 移除；归属冲突或清理失败会中止卸载，不能绕过检查删除未知注册。
若仅在启动终端里临时指定了 `DSH_HOME`，先在相同环境执行 `--uninstall`，再运行系统卸载；卸载程序无法从另一个终端推断该私有 home。

`--install/--uninstall` 操作该 profile 拥有的 URI 入口；不覆盖或删除无关所有者。`--uninstall` 不是删除所有用户数据或撤销所有服务器设备。移除前退出 GUI，再移除所属 URI；确认无运行进程后才可删除自己的 EXE/缓存。配置、身份和工作文件是否保留由用户决定，不要把删除整个数据目录作为故障修复步骤。已有自动登记设备的撤销管理尚无完整产品 UI。

## 服务端安装和启动

DSH 本身须已安装且能通过既有账户系统正常运行，具备 Web、LLM、凭据、Session、工具、附件等所需服务。插件不选择模型，也不包含部署密钥。停止目标 DSH，备份其包管理配置和 profile 配置后，在插件发布目录中运行以下命令。

```sh
node install.mjs --dsh-root <目标DSH包管理安装根目录>
```

`--dsh-root` 需要存在 package.json 并能解析实际 DSH CLI，**不是** `$DSH_HOME/profiles/web`。`--profile <name>` 默认 web；源码式 DSH 安装可用 `--dsh-cli <相对根目录的CLI入口>`。自定义 profile home 使用 DSH 的 `DSH_HOME`。安装依赖需要 Node、pnpm、网络及目标安装写权限。

安装器验证目标 DSH CLI 与该 CLI 实际解析的 session 包版本，探测四类必需事件。四项均可读时调用 `dsh plugin --profile web add <归档>`。缺任一事件时，安装器先检查补丁冲突、备份已有工作区配置、安装固定版本补丁并重新探测，再安装插件。

补丁包名、适用版本和补丁文件名取自发行元数据。安装器保留目标工作区已有设置与其他补丁，并备份原 YAML；遇到已有 session 补丁须显式合并。重新安装后会再次探测目标事件集合，通过才执行插件安装。[安装器](../../packages/dsh-plugin/scripts/install/index.mjs) · [固定兼容配置](../../packages/dsh-plugin/scripts/install/config.json)

启动环境设置 `MCP_PROXY_ORIGIN` 为外部可访问的规范 HTTPS origin，再用目标安装的 `dsh --profile web` 启动。DSH 原有登录、模型、端口、TLS 终止及其他启动配置由部署者已有配置提供，本指南不改为另一模型或另造启动服务。

```sh
MCP_PROXY_ORIGIN=https://agent.example.com dsh --profile web
```

Windows 命令提示符：

```bat
set "MCP_PROXY_ORIGIN=https://agent.example.com"
dsh --profile web
```

示例域名需要替换并部署有效证书。反向代理需要转发 HTTPS API 和 WebSocket Upgrade，保留 Host、Origin 及鉴权所需头/cookie。默认通道 `/mcp-proxy/connect`；配对接口 `POST /mcp-proxy/pair` 及 Web `/api/mcp-proxy/*` 需可达。UI 入口可与内部 TLS 通道不同，但公开 origin、证书、反向代理和设备证明必须一致，不能照搬测试端口。

### 服务端覆盖配置

发布 bundle 的[默认 patch](../../packages/dsh-plugin/cordis.patch.yml)插入 `mcp-proxy-server`，默认 device 准入，设备登记文件在目标 profile 下。父插件配置字段为 host、agent、browser、ui。以下是目标 profile 的 Cordis 覆盖示例，保持同一 id 修改已插入条目，不重复 insert：

```yaml
- id: mcp-proxy-server
  config:
    host:
      publicOrigin: https://agent.example.com
      admission: device
      deviceRegistryFile: /var/lib/dsh/mcp-proxy-devices.json
      callTimeoutMs: 60000
      elicitationLifetimeMs: 600000
    agent:
      maxInstructionBytes: 32768
      maxSamplingTokens: 4096
    browser:
      maxRequestBytes: 4096
      browserLifetimeMs: 86400000
    ui:
      pollIntervalMs: 500
      statusIntervalMs: 15000
```

登记文件需位于服务进程可写的持久目录。Windows 使用对应绝对路径。不要在多台独立 DSH 之间共享设备登记文件或会话状态来替代各自来源认证。legacy/both 模式还需配置 `credentialRef` 及既有凭据提供方，不用于默认自动配对流程。

### 预算与默认值

以下来自当前 Config；大小单位为字节、时间为毫秒。正整数预算须满足源码 schema 上限及跨字段校验，不能通过调高预算规避无效协议。人工等待同时受父调用、下游及回调的较短截止时间约束；只调高 elicitationLifetimeMs 不会让 60 秒工具调用无限等待。

| host 字段                                                                       | 默认值                                                                          |
| ------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| publicOrigin、deviceRegistryFile                                                | 前者必填；device 模式需要后者                                                   |
| admission、credentialRef                                                        | 直接 schema 默认 legacy；发布 patch 明确 device；legacy/both 需要 credentialRef |
| maxDevices、maxDeviceRegistryBytes、deviceRegistryLockTimeoutMs                 | 4096、4194304、5000                                                             |
| maxPairingRequests、maxPairingRequestBytes、pairingRequestTimeoutMs             | 16、8192、10000                                                                 |
| upgradePath、maxConnections                                                     | `/mcp-proxy/connect`、64                                                        |
| maxFrameBytes、handshakeTimeoutMs、callTimeoutMs                                | 1048576、10000、60000                                                           |
| maxInvocations、maxPending、maxCatalogRevisions、maxCatalogHistory              | 4096、32、64、4096                                                              |
| associationCapacity、associationChallengeLifetimeMs、associationGrantLifetimeMs | 4096、30000、600000                                                             |
| heartbeatIntervalMs、heartbeatTimeoutMs                                         | 15000、10000                                                                    |
| maxPendingElicitations、elicitationLifetimeMs、maxElicitationBytes              | 64、600000、32768                                                               |

| 组      | 字段及默认值                                                                                                                               |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| agent   | maxInstructionBytes=32768，maxSamplingTokens=4096                                                                                          |
| browser | maxRequestBytes=4096，maxCookieBytes=8192，maxCookieEntries=64，browserLifetimeMs=86400000，maxPromptBytes=314572800，maxPromptRequests=32 |
| ui      | pollIntervalMs=500，statusIntervalMs=15000，associationTimeoutMs=30000，requestTimeoutMs=10000，maxResponseBytes=65536                     |

本地原生 MCP 的默认界限为单帧 1 MiB、64 页发现、32 个回调和 4096 条记录，启动、调用与取消预算分别为 10 秒、60 秒和 5 秒。工具调用进入下游传输队列后，等待结果或回调时遇到本地截止时间，通道返回 `unknown`。这些预算是原生实现参数；settings.json 接受的字段以上表为准。[Rust 客户端](../../packages/mcp-proxy/src-tauri/src/runtime/mcp/client.rs)

### 禁用与卸载插件

停止 DSH 后，在目标 profile 的 `cordis.patch.yml` 添加 `- id: mcp-proxy-server`、`disabled: true` 的同一条覆盖（YAML 两字段同级），重启验证本地连接入口、路由及工具消失。重新启用时移除此禁用覆盖。不要单独卸载某个内部模块。

彻底移除时先备份并清理自己添加的该条配置，再运行 `dsh plugin --profile web remove @jshow/dsh-plugin-mcp-proxy`。保留原 Session 和设备历史，不自动回退四事件补丁：含插件必需事件的旧会话仍需要兼容读者。需要回退目标安装的包管理补丁时，先确认不会读取这些会话并人工合并其他配置，不可自动恢复整份旧工作区备份。禁用/卸载后的真实产品回归见[产品验收边界](requirement.md#产品验收边界)。

## TLS 与故障定位

默认使用系统受信任 HTTPS。私有 CA 部署可使用经过校验的部署专用构建预设 `--connection-presets <json>`，格式为 `[{"origin":"https://agent.example.com","certificate":"PEM公开CA证书"}]`；实际 certificate 必须是完整有效的 PEM 公开证书，不打包私钥。预设在激活前保持禁用。没有预设时，首次自签名部署不能假定普通 EXE 会自动信任；当前没有通用 GUI 导入 CA 向导。不要关闭 TLS 校验或通过激活 URI 注入信任材料。

| 现象                  | 检查方向                                                                                               |
| --------------------- | ------------------------------------------------------------------------------------------------------ |
| 本机服务启动失败      | 应用状态诊断、已有机器服务所有者、无效旧配置、下游命令及依赖、磁盘空间；保留原配置，不删身份重配       |
| 协议未注册            | 应用是否实际运行、GUI URI 注册错误/重试、无关协议所有者冲突；不能只根据是否有浏览器弹窗判断            |
| 连接未完成            | 登录 cookie、票据是否过期、目标 HTTPS 可达、证书信任、WSS Upgrade、服务端插件是否完整启用              |
| 已连接但工具不可用    | MCP 是否可用、目录是否已确认、当前轮次是否固定旧实例；新建下一轮，不把旧调用迁到新实例                 |
| 写入或读取异常        | 先看实际下游工具名、参数、cwd/roots 和权限；代理没有自带文件工具，不改写路径                           |
| sampling/人工回答失败 | 会话模型、支持模态、表单字段范围、父调用是否仍存活、各层截止时间；不要重新提交有副作用工具来恢复旧续接 |

报告问题只提供脱敏阶段、版本、时间及错误码，不贴激活票据、cookie、身份文件、真实请求头或模型 API key。

## 开发与打包

新 checkout 使用 Node 22.x（至少 22.19）、pnpm ≥11 和仓库固定的 Rust 工具链。Windows 需要 MSVC、Windows SDK、WebView2；Mac 需要 Xcode 命令行工具；Ubuntu 原生依赖按下面命令安装。外部 DSH 与测试 MCP 的解释器由开发者准备。工作区 pnpm 设置在 pnpm-workspace.yaml，包内不得跨目录导入兄弟或根脚本，内部 protocol 仅通过声明的公开 exports 消费。

```sh
sudo apt-get install -y libwebkit2gtk-4.1-dev build-essential pkg-config libssl-dev libxdo-dev libayatana-appindicator3-dev librsvg2-dev patchelf xvfb
```

在仓库根执行：

```sh
pnpm install --frozen-lockfile
pnpm build:protocol
pnpm -F jshow-mcp-proxy init:local dev
pnpm dev:app
```

应用包的 `pnpm init:local` 和 `pnpm init:local dev` 都只准备桌面开发环境。初始化保留已有配置和身份，新环境使用 `.local/dev`，已有受管 `.local/dev/tauri` profile 原位复用。`.local/dev/package-dev.json` 引用开发环境中 `prepared/<目标>/distribution/resources` 的资源。资源、许可证、预设或开发目标变化时重新初始化。`pnpm dev` 使用该配置启动 Tauri，调试 GUI 校验开发目录归属和服务位。根目录 `pnpm init:local` 仍依次运行插件和应用的初始化，插件可单独用 `pnpm -F @jshow/dsh-plugin-mcp-proxy init:local build` 准备其 build 环境。

协议库显式 vite build，无 dev/watch。插件 dev 脚本调用 build:server 与 build:client，并发运行 vite build watcher；两者首次完成各自 ESM/CJS 输出后才启动 dev:dsh。后者使用本包 .local/dev/dsh-plugin 的独立 web profile，入口 https://localhost:3444，代理至 127.0.0.1:3082。配置模板仅初始化缺失文件。协议输出须事先手工构建，改变配置或依赖后重启。插件包的 `pnpm build` 只编译服务端和客户端到 `dist/`。根目录 `pnpm build:plugin` 调用插件包的 `build:package`，将归档、安装器及发布元数据直接写入 `packages/dsh-plugin/release/`。库的 dist 包含 .mjs/.cjs 和 .d.mts/.d.cts，插件浏览器保留 client.browser.js 适配入口；协议包导出 `.` 和 `./activation`，插件包导出 `.` 和 `./client`，后者的字符串 default 指向 `./dist/client.browser.js`。

应用包先执行 `pnpm init:local dev` 准备并校验开发环境，再执行 `pnpm dev`（根目录为 `pnpm dev:app`）。Tauri 通过 `dev:ui` 启动 Vite。DSH 联调使用插件宿主或部署的 DSH，并显式配置来源和 CA。验证计划直接调用应用的 `scripts/build/preflight.mjs`，原生阶段传入 `--packaging`。开发环境回归由常规测试覆盖。浏览器验收使用独立的 DSH、TLS 和进程退出处理。

桌面平台命令和产物路径见[根目录构建与验证说明](../../README_CN.md#构建与验证)。根 `pnpm build:app` 调用应用包的 `build`，按宿主选择平台，构建时生成临时 Tauri 配置并准备目标资源。根 `pnpm build` 先清理并构建协议库，再构建插件和当前宿主安装包。Windows 发布验证将插件发布元数据 `release.json` 传给浏览器夹具，CI 分别收集两个包的交付目录。

平台聚合重新绑定当次源码，Windows 按目标和构建模式编译 URI helper；macOS/Linux 的 URI 安装由桌面原生代码完成。库存 mcp-runtime.json v2 声明 Rust 后端、目标、文件大小和 SHA-256。Cargo 验证目标与资源摘要；应用校验库存和实际资源。交付物保留相同的 MIT LICENSE 和前端／Cargo 依赖声明。以桌面包为根，目标安装包和回执写入 `release/<target>/`，最新回执写入 `release/product-build.json`。发布者在同一把锁下替换安装包和两份回执；替换失败时恢复已改写的文件，恢复失败则保留包内 `.local/release-publication/` 备份。三份文件均提交后，释放发布锁失败会报告锁路径并保留这次构建。临时目录在各包 `.local/`。product-build.json 将安装包原件、分发程序和库存绑定到同一成功构建，不通过“最近文件”猜测。

`master` 推送触发跨平台 Verify。其他分支推送及 PR 的创建、提交更新和重开触发 Ubuntu Check，先编译测试依赖，再执行 `pnpm check` 和 `pnpm test`。Verify 保留手动入口，并提供给 Release 调用。

GitHub Release 由默认分支的 `workflow_dispatch` 手动触发。根、桌面和插件清单使用同一正式版本号。复用跨平台验证，从本次运行的原生归档读取五个安装包，检查提交和安装包回执，再将 Linux 作业产出的插件归档、安装脚本、兼容补丁和许可证打包。两份通过回执校验的 DMG 以 `mac-proxy_<version>_intel.dmg` 和 `mac-proxy_<version>_arm.dmg` 复制到发布目录，`SHA256SUMS.txt` 记录发布文件名。发布作业为验收的提交创建 `v<版本>` 标签，并附更新摘要及本次验收链接。摘要选取本次提交历史中最近发布的正式版本作为起点，按不兼容变更、新功能、修复和打包维护分组，保留完整对比链接。首次发布从完整历史取摘要。已有发布页或指向其他提交的同名标签会阻止发布。

[v0.1.0 发布](https://github.com/j-show/dsh-plugin-mcp-proxy/releases/tag/v0.1.0) 的首版摘要覆盖原生桌面、DSH 插件、交付平台与验收结果。补写说明后复核了标签提交和 7 个附件的标识及校验和。[首版发布验收](https://github.com/j-show/dsh-plugin-mcp-proxy/actions/runs/46336661925)

用提交 `22591b1` 的原生 CI 归档复验发布附件组装。七份附件齐全，两份 DMG 使用新的发布文件名，所有安装包的 SHA-256 均与构建回执一致。篡改 Intel DMG 后，组装在复制该文件前失败。[原生 CI 归档来源](https://github.com/j-show/dsh-plugin-mcp-proxy/actions/runs/46163850578)

## JS/TS 代码规范

各包保留 Vite、Vitest 和 TypeScript 项目配置。仓库根目录统一维护所有质量检查脚本、Oxlint/Oxfmt 依赖和配置，覆盖 scripts/ 与 packages/ 下的 JS/TS 文件，并排除各包的私有目录和生成产物。check:types 逐包执行 tsc --noEmit，再检查共享脚本项目。从包目录运行 pnpm -w check。根 pnpm check 依次执行 check:types、check:lint、check:fmt；check:fix 依次执行 check:lint:fix、check:fmt:fix。检查不生成 JS 或声明，lint 拒绝未使用的禁用指令；两空格、单引号、无分号、LF。根 pnpm test 顺序运行 protocol、dsh-plugin 和桌面应用包，失败即止；包级筛选用各自入口。应用运行时、前端和开发脚本有不同的构建边界，旧 TS 参考只在 tests/reference。

安装器根据 YAML 节点位置插入必要的 patchedDependencies 条目，保留原有注释、引号、缩进、换行和无关补丁；新增条目之前保存原文件的完整备份。已有 session 补丁冲突时仍要求显式合并。

## 验证与证据

2026-11-30 在不含生成文件的 macOS 检出中用 pnpm 11 验证 Check 的依赖准备、`pnpm check` 和完整 `pnpm test`。修正 Release 摘要测试的跨包路径后，包边界检查通过。另用 actionlint 检查工作流并核对触发规则。[修复前的 GitHub 验证](https://github.com/j-show/dsh-plugin-mcp-proxy/actions/runs/46352703887)

2026-11-27 全仓复审按用户确认统一当前宿主打包入口为应用包的 `build`，根 `build:app` 转发到该入口。Rust 核心 82 项通过，覆盖删除回滚后的排队调用、派发后的本地超时和目录发布受限时继续恢复其他服务。浏览器夹具回归验证了排除欢迎页及拒绝多个空白启动页。 最终常规套件通过 667 项 Vitest（另 9 项跳过）和 102 项默认 Rust 测试。Windows x64 安装、卸载及 5 项产品用例通过。发布计划的一项文件占用错误重跑后通过；真实 Chrome 冷启动时 DSH 接口返回 200，但页面持续报告 hidden，未通过可见前台检查，Chrome/Edge 完整矩阵仍待验收。

2026-11-27 实跑根目录 `pnpm build:plugin`，插件归档、安装器和 `release.json` 直接生成于 `packages/dsh-plugin/release/`。新建隔离 DSH 环境验证首次安装、两次重复安装和认证 HTTPS 启动均通过。浏览器夹具按发布计划读取新位置的归档，副本 SHA-256 与源文件一致。

2026-11-27 删除桌面包独立的 Tauri `build` 入口。移除旧构建配置后，实跑根目录 `pnpm build:app` 经 `build:host` 生成 win-64 NSIS 安装包，最新回执与目标回执一致，5 项产品测试和实际安装／卸载验收通过。随后运行应用包的无参数 `init:local`，仅生成开发配置，资源摘要匹配，抽查的 8 个开发配置和 TLS 文件哈希保持一致。

2026-11-27 将已验收的 win-64 安装包迁至应用包的 `release/win-64/`。迁移前后安装包 SHA-256 一致；最新回执和目标回执均通过文件哈希校验，使用新路径运行的 5 项 Windows 原生产品用例全部通过。

2026-11-27 全仓审查回归在 Windows 上验证了已保存 MCP 离线时的启动、管理删除、恢复后发布目录，以及首次目录发送期间的变更通知。Rust 核心测试 79 项通过。通过插件包的打包 API 生成真实归档和安装工具，浏览器夹具按发布元数据复制归档，源与副本 SHA-256 一致。

同轮 Windows x64 发布计划前 17 步成功。NSIS 实际安装、CLI、URI 注册及卸载恢复通过，5 项原生产品用例全部通过。第 18 步在 Edge 冷启动等待引导页时超时，此时 Chrome 已完成 9 次冷启动，Edge 完成 7 次。第二次完整运行在应用 Vitest 进程异常退出时停止，该套件随后以单工作进程重跑，270 项通过、9 项跳过。同一安装包与插件的两次独立浏览器复验分别在临时 CA 添加和 Chrome 首次导航处超时。完整 Chrome/Edge 生命周期未验收，真实模型本轮未运行。

2026-11-27 精简应用开发脚本。移除 5 个开发命令和手动原生启动代码，原 `scripts/dev/` 中仍有调用方的 4 个模块归入 `init/` 和 `browser/`。普通及 Windows 原生打包依赖检查均实跑通过，核心与 win-64 原生验证计划均可生成。Vite 开发服务已启动并转换首页，隔离测试验证了开发配置绑定的目录与初始化返回的 profile 一致。8 个相关测试文件共 53 项，51 项通过，2 项分别在连接回环 TCP（EACCES）和创建 Windows 目录联接（EPERM）时失败。根目录 `pnpm check` 通过。本次全量应用 Vitest 运行记录为 221 项通过、47 项失败、9 项跳过，其中包含回环连接、目录联接和 Windows 原生集成用例。此次未进行桌面 GUI、安装包或交互式浏览器验收。

2026-11-27 在 Windows 使用 Node 22.23.5 验证根目录 `pnpm check` 通过。三个包各自按 `tsconfig.json` 检查，根目录默认 TypeScript 项目与显式指定 `scripts/tsconfig.json` 的输入文件列表一致。协议包和桌面应用的 4 项相关工具测试通过。临时工作区验证了 lint 和格式修复的目录范围、生成产物排除和多余禁用注释的失败行为。锁文件只移除了三个包的六条 Oxlint/Oxfmt 直接依赖记录。离线环境无法向 npm registry 核验依赖发布时间，冻结安装验证待联网执行。

2026-11-27 在 Windows 从根目录执行无参数 `pnpm init:local`，依次完成插件 dev、插件 build、应用 dev、应用 build，退出码为 0。两份 Tauri 配置的资源摘要均与实际库存匹配。应用包 `check` 及 5 项初始化测试通过，其中包含 dev 资源生成失败时停止的回归用例。[本次运行日志](../../logs/root-init-local-default-20261127.log)

2026-11-26 移除共享构建和缓存回执后，根目录 `pnpm check` 通过。首次 `pnpm test` 有 7 项 Rust stdio 相关失败，单独复跑发现协议测试通过；以 `RUST_TEST_THREADS=2` 重跑完整命令，659 项 JS 和 96 项 Rust 测试通过，9 项跳过。实测 `pnpm build:win` 仅执行一次前端生产构建，两个实际 Tauri 配置均嵌入 `../dist`，入口文件哈希一致。win-32 和 win-64 均生成 NSIS 安装包并通过原生产品回执校验，各自通过 5 项产品测试和真实安装／卸载验收。[本轮构建与验收汇总](../../logs/verify/platform-dist-20261126/summary.json)

2026-11-26 平台打包入口拆分为应用包的 `scripts/build/win.mjs`、`mac.mjs` 和 `linux.mjs`。`build:host` 按宿主选择实现，各平台复用 `package.mjs` 的 Tauri 编译、资源库存和回执发布流程。Intel Mac 使用 `build:mac:intel` 打包目标 `mac-intel`。根目录 `pnpm check` 及 14 项相关测试通过。Windows 实际执行 `pnpm build:win`，x86、x64 各通过 5 项产品测试和 NSIS 安装／卸载验收。macOS 和 Linux 验证了目标映射、产物命名及宿主限制，原生打包待对应宿主验证。

2026-11-26 在 Windows 合并应用开发初始化。`pnpm init:local:app dev` 同时准备私有 profile 和 Tauri 资源。重复初始化及 win-64 打包使用固定目标位置，打包后复核 dev/build 配置中的资源摘要、win-64 新回执和 win-32 旧回执均通过。已验证相同 LICENSE 文件使用硬链接，手动资源与打包产物的清单可以独立更新。根目录 `pnpm check` 和 `pnpm test` 通过，JS 658 项、Rust 96 项通过，9 项跳过。win-64 产品 5 项及真实 NSIS 安装/卸载验收通过。审计的 27 个历史随机目录中，20 个无引用构建目录已移至回收站（1,138,253,083 字节），其余 5 个有引用，2 个库存不完整，均予保留。[本轮汇总](../../logs/verify/unified-local-20261126/result.json)

2026-11-24 移除应用与根目录 dev:build、dev:server 入口及对应 CLI 分支。普通 build 编译原生应用，而旧 dev:build 只执行开发共享编译；Vite dev:ui 服务应用前端，而旧 dev:server 托管 DSH。两对功能不同，移除依据为开发入口精简。保留浏览器验收所用的 DSH 解析和代理工具。根目录 pnpm check、pnpm test 通过，JS 655 项、Rust 96 项通过，9 项跳过。doctor/check 的现有 verify/CI 调用保留，runtime/desktop 仍仅供手动联调和 associate 使用。

2026-11-24 应用 npm 工作区身份统一为 jshow-mcp-proxy，根过滤命令、CI、当前源码和文档均使用该名称。pnpm 已识别新身份，39 个根包转发目标核对通过，当前源码扫描无旧名称残留。补充了应用包身份断言，并修复插件归档校验对非 scoped 内部应用的遗漏：打包时同样拒绝嵌套 jshow-mcp-proxy；对应回归测试先失败后通过。相关改名文件按所属包配置完成格式校验。根 pnpm check、pnpm test 均通过，JS 655 项、Rust 96 项通过，9 项跳过。私有环境、缓存、历史日志及不可变构建回执保留原有记录。

平台打包在目标循环前执行一次应用包 build:ui，各目标直接嵌入 ../dist 并生成各自的产品回执。verify 的核心计划显式运行插件 build 和应用 build:ui；CI 携带这两份 dist 及手工构建的 protocol 产物进入原生验证。

2026-11-24 此方案验证通过。39 个根包转发目标均存在，所有公开 dev/build 命令均为包转发。根 pnpm check、pnpm test 通过，JS 655 项、Rust 96 项通过，9 项跳过；dev:doctor 实际通过，开发/原生构建参数透传验证通过。实际执行 build:shared 完成共享编译，第二次复用已校验回执；在 pnpm run 上下文内调用应用共享构建 API，成功读取并验证回执。根 build:mcp-plugin 实际调用插件 build:package，生成归档和 install.mjs。原生平台和浏览器验收范围沿用各自记录。

```mermaid
flowchart LR
  R[根开发与平台构建命令] --> P[包内正式命令]
  P --> O[包内联调/构建/打包]
  O --> I[应用 build:ui]
  I --> D[应用 dist]
  D --> C[按架构嵌入并生成原生产品回执]
```

根目录按各包当前脚本提供薄转发。init:local:plugin 和 init:local:app 分别转发到对应包；补齐 dev:dsh-plugin:dsh、dev:app:ui、build:app:ui、test:app:ui、test:rust:core/interop/host。插件独立验收入口为 test:dsh-plugin:installer/startup，根 test:installer 继续指原生应用安装包验收。root clean 顺序调用各包 clean，保留私有状态；执行后须显式构建 protocol，再进行消费者工作。root test 仍只顺序运行三个常规包测试，质量命令继续聚合各包检查，平台打包及独立验收保持显式执行。

2026-11-24 根脚本对齐验证通过。21 个 pnpm --filter 转发目标均存在；两个 init:local 显式入口正确透传并拒绝无效模式，test:app:ui 可透传 Vitest 文件选择。按各包当前生命周期命令修正了 protocol/app 两处旧脚本断言，并同步完整 check 的文档描述。根目录 pnpm check、pnpm test 均通过，JS 655 项、Rust 96 项通过，9 项跳过。

2026-11-24 应用 .local 整理验证通过。实际执行 pnpm -F jshow-mcp-proxy init:local dev/build 各两次，生成对应环境内的资源和配置，逐文件哈希确认已有私有设置、身份、锁文件及 TLS 未变，报告位于 packages/mcp-proxy/.local/init-local-verification.json。根目录 pnpm check、pnpm test 通过，JS 共 655 项通过、9 项跳过，Rust 96 项通过；修正了一处仍匹配旧 init:dev 提示的测试。使用新 .local/build/package-build.json 执行 pnpm -F jshow-mcp-proxy build --no-bundle，通过 Vite、Cargo 及资源库存校验并生成 release EXE。本轮证据覆盖初始化、自动测试及原生编译。汇总与产物哈希位于 logs/verify/20261124-app-local-environments/summary.json。

2026-11-24 本轮完整复验依次通过根目录 pnpm check、pnpm test、重新打包 pnpm build:mcp-plugin，以及插件 test:installer、test:startup，五个命令均以 0 退出。JS 通过 protocol 141、插件 249、应用 263 项，共 653 项，另跳过 9 项；Rust 通过 96 项。本轮无需代码修复。根汇总位于 logs/verify/20261124-plugin-regression/summary.json。

- 最新安装器 SHA-256 为 adb3529e7a21c265b5cae6063eaf65a06ca00300decb90641a3dfd7b53c9c773；重新打包的插件归档为 97e133783f76caa708cc1c85534f00e07ba41942e2a6d9c41f1875469192ffda。
- 安装验收新环境为 packages/dsh-plugin/.local/installer-acceptance-ws4Q93，result.json 确认首次及两次重复安装通过，原 YAML/注释/格式、profile、无关补丁、备份和锁文件保留，真实认证 HTTPS 插件接口通过。
- 启动验收新环境为 packages/dsh-plugin/.local/startup-acceptance-0mKVvH，result.json 确认缺失提示、手动初始化、两次真实认证 HTTPS 启动及文件保留通过，原开发 home 和固定配置未变，自有进程退出并释放端口。两项验收均止于激活 URI 生成，原始日志及密钥保留在各自私有目录。

真实开发启动验收已固化为 pnpm -F @jshow/dsh-plugin-mcp-proxy test:startup，独立于常规 test。先构建 protocol 和插件输出。工具位于 tests/utils/startup，每轮重置固定的 `.local/acceptance/startup/`，子进程调用生产初始化和启动入口，仅在内存配置中指定新 home。原开发 home 和固定 config.json 全程保留，并核对文件哈希。流程验证缺失时提示手动初始化且不创建 home、手动初始化后连续两次认证 HTTPS status/begin、已有配置/TLS/运行文件保持一致、进程正常退出和 3444/3082 端口释放。占用端口时直接失败，不停止未知进程。验证到激活 URI 生成为止；全部断言成功后写 result.json，原始日志和密钥留在私有目录。

2026-11-24 在 Windows 实际运行 test:startup 通过，报告位于 packages/dsh-plugin/.local/startup-acceptance-l90hzg/result.json。插件全量 31 个文件、249 项测试及根目录 pnpm check 同轮通过。独立命令多次执行均创建不同的新目录，原开发 home 与固定配置始终保持一致；其他操作系统尚未运行该命令。

2026-11-24 实际执行 pnpm init:local dev 和 pnpm -F @jshow/dsh-plugin-mcp-proxy dev:dsh 验证启动拆分。因 Windows 拒绝暂存现有开发 home，临时将固定配置的 home 指向包内 .local/startup-proof-20261124/home，使用全新环境，结束后逐字恢复配置并核对原 home 全部已有文件哈希一致。缺失 home 时启动非零退出，提示 pnpm init:local dev，且未创建 home；手动初始化后连续启动两次，通过真实认证及 CA 校验的 HTTPS status/begin 均返回 200。首次启动保留初始化所得全部已有文件，第二次启动保留首次启动后全部已有文件；配置、TLS 及已有运行文件哈希一致。两次通过自有 CLI 的 SIGINT 处理正常退出，并验证 3444/3082 端口释放。验证止于激活 URI 生成。脱敏报告位于 packages/dsh-plugin/.local/startup-proof-20261124/result.json，原始启动日志与新建 home 保留在同一私有目录。

dev:dsh 启动前只读核对已有开发环境的目录、checkout owner、配置文件、bundle 登记与实际依赖链接及 TLS 文件，然后启动 DSH。任何缺失、不完整或过时状态均提示手动执行 pnpm init:local dev；初始化、链接刷新和 TLS 生成由该手动命令负责。dev 自动启动 dev:dsh 时遵循同一前置条件。回归测试覆盖缺失 home 不创建目录、已准备环境可读取且配置不变、缺失 CA 不自动补齐。

2026-11-24 此启动/初始化拆分通过插件全量 31 个文件、249 项测试及根目录 pnpm check。另对现有 .local/dev/dsh-plugin 执行只读校验通过。本轮未重新执行真实 DSH HTTPS 安装验收。

在插件包中执行 pnpm init:local，依次初始化 dev 和 build，dev 失败时停止。传入 dev 或 build 时只初始化指定环境。仓库根目录通过 pnpm init:local:plugin 调用。环境位于 packages/dsh-plugin/.local/<name>。dev 复用并安装工作区声明的依赖，保留现有 DSH_HOME .local/dev/dsh-plugin，补齐 profile 和 TLS，并刷新属于当前 checkout 的依赖链接。build 使用静态 templates 在 .local/build/dsh 独立安装真实 DSH，DSH_HOME 为 .local/build/home；创建 web profile 和私有 TLS。重复执行更新模板要求的依赖版本并重新安装，保留额外依赖、其他 manifest 字段、现有 YAML/注释/格式、.env、profile 和证书。仅接受 dev/build，不改写未知目录或其他 checkout 的环境。build 初始化不会安装插件，插件仍通过发布安装器单独安装。执行前停止相应环境。安装验收使用独立的 `.local/acceptance/installer/`。

2026-11-24 在 Windows 实际执行两种环境的首次和重复初始化通过。对已有开发配置及新建 build 环境加入的临时配置/注释进行逐字节比较，profile、YAML、manifest、锁文件、.env 和 TLS 均保留；临时探针内容随后恢复。独立进程确认 build 的 CLI/session 均来自其自身 dsh/node_modules。根目录 pnpm check 通过，插件全量 31 个文件、248 项测试通过；早先并行运行时的协议检查超时在全量复跑中通过。

真实 DSH 安装验收已固化为 pnpm -F @jshow/dsh-plugin-mcp-proxy test:installer。从根目录依次执行 `pnpm build:protocol` 和 `pnpm build:plugin`，测试读取插件包 `release/` 中的产物。工具与固定 DSH 清单、工作区配置位于 packages/dsh-plugin/tests/utils/install，每轮在固定的 `.local/acceptance/installer/` 内重新创建安装与 profile。覆盖首次安装、两次重复安装、CRLF/注释/格式与既有 profile 保留、无关补丁实际生效、备份及锁文件稳定、单一 bundle，以及首次和重复安装后真实 DSH 的认证 HTTPS 接口。测试不派发 URI，正常与异常路径均回收自有 DSH 进程，脱敏结果和产物哈希写入 result.json。原始日志、TLS 私钥和 profile 留在私有测试目录供排查。该联网验收命令独立于常规 test。

两项验收各自持有文件锁，核对工作区归属后才清理上一轮日志、profile 和报告。同项并发运行立即退出。强制终止验收可能留下对应的 `installer.lock` 或 `startup.lock`；确认原验收进程及其子进程均已退出后，可删除该锁并重试。历史验收目录按原路径保留。

2026-11-27 在 Windows 验证固定目录。启动验收连续执行两轮，每轮均从缺失 home 开始，通过两次认证 HTTPS 启动，原开发环境哈希一致。安装验收完成首次安装、两次重复安装及认证 HTTPS 检查；并发调用同一命令时，第二个进程因锁占用退出，原进程继续通过。插件 252 项测试和根目录 `pnpm check` 通过。两项最新报告分别位于插件包的 `.local/acceptance/startup/result.json` 和 `.local/acceptance/installer/result.json`。

pnpm 安装可能替换包链接，长驻 Node 进程的模块路径缓存可能仍指向安装前的目录。测试通过独立 probe.mjs 子进程重新解析 CLI 和 session，核对实际路径均位于本次隔离安装内，并读取真实事件集合和无关补丁的模块哈希。

2026-11-22 在 Windows 实际执行该独立命令通过，最终报告位于 packages/dsh-plugin/.local/installer-acceptance-tvJJ2V/result.json。首次安装、两次重复安装、配置保留及两轮认证 HTTPS 验证均通过，自有进程已退出。测试正确接纳 DSH 在 SIGINT 正常清理后的 130 退出码。根目录 pnpm check 同轮通过；其他操作系统尚未执行此命令。

2026-11-22 在 source map 修复后重新执行 build:mcp-plugin，并在新的隔离 DSH 0.1.6-alpha.2 中复验首次安装和连续两次重复安装。预置工作区使用 CRLF、行内数组、引号、行内与末尾注释及无关 win32 补丁。首次安装仅插入 session 条目，移除该新增文本即可逐字恢复原 YAML；备份与原文件一致，无关补丁文件和实际模块哈希保持一致。已有 profile 的 cordis.yml、带自定义注释的 cordis.patch.yml 及 pnpm-workspace.yaml 逐字不变，manifest 仅新增目标插件依赖和 bundle。重复安装后配置、锁文件、设备注册表、补丁与备份哈希均不变，没有新增备份或重复 bundle。首次及重复安装后分别启动真实 DSH，通过认证 HTTPS 调用 status 和 begin，均返回 200；验证到来源匹配的激活 URI 生成为止，进程随后正常退出。私有证据位于 packages/dsh-plugin/.local/install-proof-latest-20261122/ 的 verified.json、repeat-verified.json 和 profile-before.json。安装器 SHA-256 为 adb3529e7a21c265b5cae6063eaf65a06ca00300decb90641a3dfd7b53c9c773，最新归档为 e00d4d3a3d404aa2c3e4e653baae87a7c2aea9acf62cfc579747225a32c2c7e8。

上游 dsh-client-ui-primitives@0.1.6-alpha.2 的 lib/index.js 引用了发布包中不存在的 index.js.map。Vitest 内联转换该真实 UI 模块时，Vite 因此发出缺失 source map 警告。仓库在 pnpm-workspace.yaml 中固定引用 packages/dsh-plugin/compat/dsh-client-ui-primitives-0.1.6-alpha.2.patch，仅删除失效的 sourceMappingURL；安装锁文件记录补丁哈希。升级上游版本时需重新评估，发布安装器仍只应用 session 兼容补丁。

2026-11-22 应用该补丁后重新执行根目录 pnpm check 和 pnpm test，均正常退出。JS 测试通过 650 项、跳过 9 项，Rust 测试通过 96 项。扫描本轮完整测试日志，已无 source map 诊断。日志位于 logs/source-map-check-20261122.log 和 logs/source-map-test-20261122.log；下文保留的 source map 警告描述属于修复前记录。

同日根目录 pnpm check 与 pnpm test 均以退出码 0 完成。JS 测试通过 protocol 141 项、插件 246 项、应用 263 项，应用另有 9 项跳过；Rust 通过 96 项。上游 UI 包的 source map 缺失警告仍存在。

2026-11-22 在同一隔离真实 DSH 中连续两次重跑打包安装器，均正常退出。安装根与 web profile 的 package.json、pnpm-workspace.yaml、pnpm-lock.yaml，profile 的 cordis 配置和设备注册表，以及补丁与原文件备份的 SHA-256 均未变化；补丁目录和备份列表未增加，插件 bundle 仍只有一条。重复安装后复用原 HTTPS 来源启动 DSH，认证 status、begin 接口继续通过。私有比较报告位于 packages/dsh-plugin/.local/install-proof-format-20261122/repeat-verified.json。

2026-11-22 的保留格式改造已重新打包，并在新的仓库内隔离 DSH 工作区通过实际安装验证。移除新增补丁条目的文本后，工作区 YAML 与安装前逐字一致；无关 win32 补丁文件、实际模块内容及原文件备份保持一致。安装后的真实 web profile 通过认证 HTTPS 调用 status 和 begin，分别取得 unbound 和来源匹配的激活 URI。私有报告位于 packages/dsh-plugin/.local/install-proof-format-20261122/verified.json。安装器 SHA-256 为 adb3529e7a21c265b5cae6063eaf65a06ca00300decb90641a3dfd7b53c9c773，插件归档 SHA-256 为 5f37ef7e48e17ad8360a59b152e7362e60c515efd4b4f27ef5b0f494d0ba706b。插件全量 246 项测试、包内 check 和根 check:types 通过；上游 UI 包缺失 source map 的警告仍存在。

2026-11-22 在 Windows 的仓库内独立 pnpm 工作区验证了发布安装器。目标 DSH 为 `0.1.6-alpha.2`，安装前已能加载 `web` profile，且 CLI 实际使用的 session 模块没有 `mcp-proxy/*` 事件。运行打包后的 `release/mcp-plugin/install.mjs` 后核对了以下结果。

- 工作区 YAML 解析后仅新增 session 补丁映射，安装器备份与原文件逐字节相同。已有 `dsh-win32-process` 补丁文件及其实际生效的模块内容均与安装前一致。
- 从目标 CLI 重新加载 session 后，事件集合包含 `mcp-proxy/input`、`mcp-proxy/turn`、`mcp-proxy/sampling` 和 `mcp-proxy/elicitation`。
- `web` profile 的依赖和 bundles 均登记了归档中的插件。启动该 profile 后，使用经 TLS 验证的 HTTPS 和 DSH 登录 cookie 调用插件接口，`status` 返回 HTTP 200 和 `unbound`，`begin` 返回 HTTP 200 和来源匹配的 `mcp-proxy:` URI。验证在生成 URI 处结束。

应用验收统一使用包内 `.local/acceptance/<suite>/`。运行锁和归属标记保护固定路径；冷启动按浏览器和序号新建隔离安装与 profile。产品、安装器、浏览器及原生宿主验收成功后清理工作目录，失败现场可用于排查，脱敏报告继续写入 `.local/reports/`。构建暂存、DMG 输入及备用 Node 解压使用各自独占的固定目录，退出后清理。

2026-11-27 在 Windows 连续两轮通过原生宿主验收，成功报告写入 `.local/reports/native-host.json`。win-64 产品 5 项、NSIS 安装及卸载、Rust 互操作和浏览器预检均通过。复查时 `.local/acceptance/` 为空。本轮未执行浏览器完整交互矩阵及 macOS/Linux 打包。

2026-11-27 在 Intel Mac（macOS 15.7.9）使用 Node 22.23.5 和 Rust 1.94.1 运行 `pnpm build:app:mac:intel`，生成 `release/mac-intel/mcp-proxy_0.1.0_x64.dmg`。修复了 Darwin 进程退出判定和断开对端引起的控制监听中止。产品用例改用包内独立目录，避开系统临时目录的 `/var` 链接。路径兼容向量按各自平台生成。

同一构建的 DMG 校验、只读挂载、程序与资源校验和 CLI 均通过。产品 3 项全部通过，零跳过，服务槽位在验收前后均为空闲，测试目录已清理。报告为应用包内 `.local/reports/installer-mac-intel.json` 和 `.local/reports/product-mac-intel.json`。DMG SHA-256 为 `e9e68ae4bfd1e11ee6867cdaba859fe7b1c7c14b9d9351ad1931cca9e6556b29`。同轮 Rust 核心 77 项、打包相关测试 24 项和 `pnpm check` 通过。

先运行 pnpm check、pnpm test，再运行 `pnpm -F jshow-mcp-proxy test:rust:interop` 检查身份证明、凭据、存储、TLS、MCP 和 DSH 双来源通道。`pnpm -F jshow-mcp-proxy test:rust:host` 单独验证空 PATH 下的原生进程。发布和原生验证计划分别记录这两步的结果。pnpm verify --plan 查看核心计划，pnpm verify --release --plan 查看平台计划，执行时去掉 --plan。CI 安装冻结锁文件并显式构建 protocol；保留失败步骤的日志，核心检查通过后运行原生阶段。根验证记录在 logs/verify，包内报告在 .local/reports。

原生构建后，从应用包执行 `pnpm test:product --target <目标>` 和 `node scripts/acceptance/installer.mjs --target <目标>`。Windows 五项产品用例要求全过，分别为后台投递文件并读回、目录确认前停止并回收、调用目录凭据优先级、URI 接受与拒绝后的单次转发；Mac/Linux 运行前三项。安装器单独验证：Windows 当前用户真实安装、CLI、注册和普通卸载恢复；Mac 挂载只读镜像、Linux 提取 deb，只记录实际执行范围。空闲服务位、初始 URI/安装归属和精确产物收据是操作前提。

截至 2026-11-22，已记录的本地 Windows Rust 切换验证包括 x86（WoW64）、x64 各五项产品用例零跳过，以及两个真实 NSIS 安装/卸载；2026-11-21 对应工作树的 pnpm check 和 pnpm test 通过（JS/TS 644 通过、9 跳过，Rust 核心76、桌面17、URI 1）。后续 Windows x64 单独验证了实际 Tauri dev 修改/恢复 Rust 后两次自动重启并就绪，以及不执行 init:gen 的包内 build：从 NSIS 解出的程序返回临时标记，逐字节恢复源码并更新修改时间后重建，安装包内探针消失。两套生成配置哈希未变。仓库还验证了手动 run init 的执行顺序和普通 install 不触发初始化。这些记录对应各自版本，不代表本次文档整理重新运行过产品。

2026-11-28 的 [GitHub Actions 运行](https://github.com/j-show/dsh-plugin-mcp-proxy/actions/runs/46152281492) 通过 macOS ARM 和 Linux 原生任务。Windows 在原生套件首次编译 URI helper 时耗尽 240 秒的子进程时限。打包与 URI 测试现共用 10 分钟的工具调用时限，测试为工具链目标安装和 Cargo 编译分别预留时间。CI 通过 `macos-15-intel` 默认排入 Intel DMG 打包、安装包与产品验收，手动运行可覆盖 Intel runner 标签。

[temp 分支运行](https://github.com/j-show/dsh-plugin-mcp-proxy/actions/runs/46154675098) 的 Intel 原生计划、只读 DMG 验收和 3 项产品用例全部通过。下载的 Intel DMG 与发布回执和产品报告的 SHA-256 一致。该轮 Windows 已完成编译、打包和 x64 安装器验收，但 5 项产品用例在启动时均失败。Windows 产品夹具现通过原生验收工具为新建的测试目录设置私有 ACL，再写入配置与凭据文件。

[后续 temp 分支运行](https://github.com/j-show/dsh-plugin-mcp-proxy/actions/runs/46157351939) 通过 Windows x64/x86 安装包验收及每目标 5 项产品用例，并通过 Chrome/Edge 冷启动矩阵。完整浏览器验收在校验原生 v1 URI 回执时失败。夹具现按原生注册写入的路径拼写计算 owner，并调用同一打包应用的 `--uninstall` 清理本轮 URI。

[下一轮运行](https://github.com/j-show/dsh-plugin-mcp-proxy/actions/runs/46160469428) 通过 URI 回执校验，在 Chrome 首次配对时未能识别原生确认按钮。该轮 NSIS 内的独立 URI helper 缺少 PE 版本资源，Windows 查询程序显示名称时会回退到文件显示名称。独立构建为两个 Windows 架构嵌入 `mcp-proxy` 的 `FileDescription`，保留浏览器原生协议提示的检查条件。

真实 32 位 Windows、完整 Chrome/Edge × 传输 × 故障、模型、多用户及多设备矩阵均待独立验收。历史 Electron/Node 及先前 CI 浏览器结果只作相应版本的证据。具体 A1–A7 判据见[需求](requirement.md#产品验收边界)。

下表是 2026-11-21 切换验收时绑定的安装包，供辨别验证范围。2026-11-22 的包内增量构建使用另一份本地产物。

| 目标   | buildId             | 安装包 SHA-256                                                     |
| ------ | ------------------- | ------------------------------------------------------------------ |
| win-32 | build-win-32-6DKLi1 | `941629fb6e6a0ddaa69fa6f5d7aeb9fcd8f51317083f55e43a1ac93e5aeff3db` |
| win-64 | build-win-64-8R46j7 | `41870278c57ebccc2a4c2ba6a04c7b7c2309086d77d1eb75b200658cad3c43f8` |

## 浏览器验收实现约束

自动化通过独立开发依赖启动 DSH。首次模型联合验收还需在目标部署安装插件、配置有效模型、正常登录，并在普通终端安装对应平台的桌面程序。添加一个能在受控工作目录 append/read 的下游 MCP，在浏览器发起关联后先核对 Web 和 GUI 的连接状态，再让模型写入唯一文件并读回，用独立文件读取检查实际字节。保留脱敏的工具事件及目标 buildId。

在同一轮次中触发 sampling、表单和 URL 请求，测试回答、拒绝、取消、关页及重开。用第二台电脑预置相同工作文件，以同名工具执行下一轮并验证第一轮结果仍归原设备。让同一 EXE 连入第二个独立 DSH，再次使用相同远端调用 ID，分别断开连接、删除并重建服务别名、打断网络。逐一核对取消范围、未知结果和实际文件副作用。最后关闭应用、禁用/卸载插件，重新打开旧会话确认历史可读；这些步骤对应需求 A1–A5。

验收夹具从新建浏览器 profile 的 CDP 目标列表中选择唯一的 `about:blank` 页面。在交互 Windows 桌面从应用包执行 `pnpm test:browser --preflight`，正式运行传入 `--target win-64` 或 `--target win-32`，并以 `--plugin-release` 指定同次打包的发布元数据。Chrome 和 Edge 各用独立 profile、真实认证与系统提示。--startup-only 只做冷启动：每浏览器三套新 DSH 安装，每套三个独立浏览器进程/profile；与页面重载分开计数，不注册 URI 或控制桌面服务。

| 场景               | 通过判据                                                                                                                |
| ------------------ | ----------------------------------------------------------------------------------------------------------------------- |
| 首次连接           | 真实 DSH 设置页面可用，点击连接后出现并确认浏览器协议提示；handler 实际运行，Web 关联 connected，GUI 显示来源及测试 MCP |
| GUI 关闭           | 通过 Windows 关闭窗口动作关闭，原窗口隐藏、GUI 进程和原服务 PID 继续存活；浏览器连接保持                                |
| 托盘恢复           | 在 Explorer 通知区域或其溢出区域定位本轮 mcp-proxy 图标，实际点击后原窗口可见；不创建第二个窗口或服务                   |
| 二次启动           | 再启动同一产品，复用原 GUI/服务；窗口数量和服务 PID 不增加                                                              |
| 手动断开与重新激活 | 使用 GUI 的真实断开操作验证该来源断开；通过同一浏览器再次点击并确认 URI，完成重新自动连接                               |
| 托盘退出           | 实际打开托盘菜单并选择退出；无需二次确认，GUI、服务、自有 MCP 进程和托盘图标均消失，机器服务位释放                      |
| 清理               | 正常卸载本轮 handler，移除本轮 CA，关闭本轮浏览器和服务端，验证自有进程退出后删除私有测试目录                           |

- **构建绑定**：校验同次安装包、应用程序和完整 runtime 的哈希及清单；服务端归档单独绑定哈希。拒绝链接目录、已有 URI owner、占用服务位，不停止未知进程。
- **进程归属**：用有限权限句柄查询映像，绑定 PID 与创建时间。Tauri GUI 按本轮 launcher 的创建身份查找，不按 app-data 下的 Electron 缓存路径猜测。已退出的协商 PID 不归属于新进程。
- **协议上下文**：确认控件必须在最小原生子树内，含应用品牌、预期 HTTPS authority 与唯一 Cancel。拒绝 Document、Omnibox；有限祖先链必须到达自有根。复选框状态不变。
- **输入与不重放**：验证焦点、前台、命中和稳定边界，尊重 Chromium 保护间隔。仅明确输入前拒绝可重试；派发、超时或结果不明后不得重放，尝试释放按键，使用自有配置/创建身份恢复。
- **托盘与菜单**：只操作当前 Explorer 根下精确品牌的通知图标；检查物理命中、重叠控件和 RuntimeId。遮挡拒绝；右键仅一次，再读取 GUI 自有可见窗口的唯一非空 Exit MenuItem。
- **拒绝回归**：每浏览器执行深层 HTML 伪协议确认拒绝，测得 Document 深度超过祖先上限；实际点击托盘前验证本轮遮挡窗拒绝并销毁。保留七场景和两个 guard 的独立证据。
- **退出清理**：等待已捕获 GUI、监督进程、服务、MCP 和浏览器创建身份退出；检查服务位、URI、测试 CA、托盘和私有状态。Tauri、原生监督／服务在分发目录运行，不能仅扫描 app-data 映像路径。
- **诊断隐私**：仅保留脱敏错误、查询外路径/状态码、控件类别和版本/hash。原生截图只裁剪已验证子树并扫描敏感内容；页面截图检查认证 URL、票据和私钥。只确认本轮 helper 身份、映像及 CA 文本匹配的证书提示。
- **分层结论**：预检、源码/模拟、真实浏览器、原生产物与产品验收分开记录。Node/Tauri 迁移和连续绿灯不证明历史启动异常根因已修复。
