# 架构

本文说明 MP 0.1.0 的结构、状态归属与平台边界。macOS（Apple Silicon）是已完整验证的交付目标；Windows x64 桌面端已实现系统代理、TUN、内核守护与打包配置，平台差异集中在 `helper.rs` / `winhelper.rs` / `winproxy.rs` / `platform.rs`，其余界面、命令与配置生成与 macOS 共享。Windows 实现已通过 `cargo-xwin` 交叉编译检查与共享单元测试，尚未在真实 Windows 机器上完成运行时验证。Android 与 iOS 尚未实现。

## 目标与约束

MP 要提供常规代理客户端的核心工作流：导入订阅，选择节点，按规则或全局模式分流，通过系统代理或 TUN 接管流量，观察并结束连接，查看日志，调整 DNS 与端口，安全退出并恢复系统状态。

首版把“可验证”放在“平台数量”前面。用户先要一个能用的 Mac 客户端，其他平台后续补充。因此工程保留共享界面、共享数据模型与 Rust 后端，同时把只能在 macOS 完成的操作集中在少数模块里。

## 为什么选 Tauri 2

| 方案 | macOS 产物 | 向后复用的能力 | 主要问题 |
| --- | --- | --- | --- |
| SwiftUI 原生应用 | 可以，工具链现成 | 几乎没有 | Windows、Android、iOS 需要重写界面与业务逻辑 |
| Flutter | 可以，但需要完整 Xcode | 共享 Dart 界面 | 本机只有 Command Line Tools，无法构建 |
| Tauri 2 + React + Rust | 可以，CLT 即可打包 | 共享界面、类型、Rust 命令与配置生成 | 移动端仍需要原生 VPN 外壳 |

选择 Tauri 2 后，Windows 可以复用桌面后端的大部分代码。Android 与 iOS 可以复用界面、命令协议与配置生成，但代理内核与 VPN 接入必须在移动端单独实现。

## 组件图

```text
┌──────────────────────── React UI (WebView) ────────────────────────┐
│ 总览 / 节点 / 订阅 / 规则 / 连接 / 日志 / 设置                    │
│ AppContext 保存 Bootstrap、Clash 快照、流量历史与事件             │
└───────────────┬───────────────────────────────┬────────────────────┘
                │ invoke / events               │ HTTP + WebSocket
                ▼                               ▼
   ┌────────────────────────────┐      ┌─────────────────────────┐
   │ Rust 后端 (Tauri commands) │      │ mihomo 控制接口         │
   │ 配置生成、内核生命周期、   │      │ 127.0.0.1:19090         │
   │ 订阅元数据、系统代理、退出 │      │ /proxies /providers ... │
   └───────────────┬────────────┘      └────────────┬────────────┘
                   │ spawn / signal                 │
                   ▼                                │
   ┌────────────────────────────┐        ┌──────────┴───────────────┐
   │ run-core-user.sh           │        │ mihomo v1.19.36          │
   │   └─ mihomo (普通用户)     │◀──────▶│ 代理协议 / 规则 / DNS    │
   │ 或特权助手 + 子进程         │        │ TUN / 流量统计           │
   │   └─ mihomo (root, TUN)    │        └──────────────────────────┘
   └────────────────────────────┘
                   │ 首次安装（osascript 管理员授权一次）
                   ├── 从应用复制助手、mihomo 与 Geo 数据到 root 目录
                   └── LaunchDaemon com.myproxy.desktop.helper
                   │ 本地 Unix socket（校验连接方 UID）
                   ├── networksetup：系统代理应用、恢复、关闭
                   └── TUN：校验并启动 root mihomo、等待退出、清理
```

## 数据模型

核心数据定义在 `src-tauri/src/model.rs`，序列化为 camelCase JSON，供前端与 Rust 共用。

- `AppStore` 是持久化的唯一来源，包含 `AppSettings` 与 `Vec<Subscription>`。
- `Subscription` 保存链接、名称、启用状态、自动更新开关、可选的单条更新间隔、用量与到期时间等元数据。未设置单条间隔时沿用 `AppSettings.subscription_interval_min`。节点协议不进入应用模型，统一由 mihomo 的 proxy-provider 解析。
- `CoreSnapshot` 描述内核状态：`stopped`、`starting`、`running`、`stopping` 或 `error`，加上版本、PID、错误信息与是否以管理员权限运行。
- `Bootstrap` 是界面启动与状态同步的快照，包含 store、core、版本、数据目录与平台。

选择 provider 而不是在应用内重写节点解析器，是为了复用内核已经覆盖的协议、分享链接格式和 `subscription-userinfo` 解析。应用只生成策略组、规则、DNS、TUN 与顶层设置。

## 配置生成

`src-tauri/src/config.rs` 把 `AppStore` 转成 YAML，再交给内核校验。

订阅条目变成 `proxy-providers`。每个 provider 的名称是 `sub_` 加随机十六进制。节点名称通过正则去掉账号前缀和域名后缀，再加上订阅名称前缀。例如 `JMS-0000000@c62s2.example-provider.com:443` 在策略组里变成 `[默认订阅] c62s2`。这样界面、日志与规则目标不会反复暴露订阅账号。

每条启用的订阅自动生成四个策略组：

| 策略组 | 类型 | 行为 |
| --- | --- | --- |
| `Proxy` | select | 主选择器，选项是三个策略组和全部订阅节点 |
| `Auto` | url-test | 选择延迟最低的可用节点 |
| `Fallback` | fallback | 按节点顺序选择第一个可用节点 |
| `Balance` | load-balance | 使用一致性哈希分配连接 |

规则顺序固定为：本地与私有地址、自定义规则、国内直连、兜底规则。私有地址始终直连，自定义规则可以覆盖国内直连，最终兜底在存在启用订阅时指向 `Proxy`，否则指向 `DIRECT`。界面用规则索引 `10 .. 10 + customRules.length` 标记自定义条目，这与生成顺序对应。

全局模式下，后端会把 `GLOBAL` 策略组指向 `Proxy`，这样节点选择、自动优选与故障转移仍然走同一套界面。直连模式只修改内核的 mode。

DNS 与 TUN 配置由同一份设置生成。TUN 的 `dns-mode: hijack` 与 `dns-hijack: ["any:53"]` 在开启 DNS 劫持时写入。Geo 数据随应用分发，首次启动时复制到数据目录的 `core/`。

## 内核生命周期

`src-tauri/src/engine.rs` 负责状态迁移与文件操作。

```text
stopped ──start──▶ starting ──API ready──▶ running
   ▲                  │                     │
   │                  ├─ validate/start err ├─ process exit
   │                  ▼                     ▼
   └──── stop ◀── stopping ◀──── stop ◀── error
```

启动流程：

1. 停止旧内核；递增 generation，使旧监听线程的后续事件失效。
2. 确保数据目录中存在内核、Geo 数据与 provider 缓存目录。
3. 生成 YAML，写入 `config.yaml`，执行 `mihomo -t`。
4. 等待端口释放，检查混合端口与控制端口。
5. 普通模式写入空的 `core.log` 并启动普通守护脚本；TUN 模式把当前 store 交给特权助手，由助手写入并校验 root 目录中的配置后启动 mihomo。
6. 轮询 `/version`。成功后把实际 mihomo PID 写入快照；全局模式下把 `GLOBAL` 设为 `Proxy`。
7. 启动对应 watchdog，检测进程意外退出。

普通模式的内核由 `run-core-user.sh` 启动。这个脚本把 mihomo 放到自己的进程组，记录 mihomo PID，循环确认应用 PID 仍然存在。应用退出或崩溃后，脚本杀死 mihomo 并清理 PID 文件。Rust 停止内核时向整个进程组发 `SIGTERM`，等待最多两秒，再发 `SIGKILL`。

首次启用系统代理或 TUN 时，应用通过一次 `osascript` 管理员授权安装特权助手。安装脚本把 MP 可执行文件、mihomo 与 Geo 数据复制到 `/Library/PrivilegedHelperTools` 和 `/Library/Application Support/.../helper`，全部由 root 拥有，并注册 `com.myproxy.desktop.helper` LaunchDaemon。助手只监听 `/var/run/com.myproxy.desktop.helper.sock`，对每个连接用 `getpeereid` 校验 UID 必须等于安装用户。

TUN 模式通过助手的 `start_tun` 请求启动。应用发送当前 `AppStore`，助手用共享的 `build_config` 生成配置、写入 root 目录并执行 `mihomo -t`，随后把 mihomo 作为子进程启动并返回 PID。应用仍通过本地控制接口等待 API 就绪。关闭 TUN 调用 `stop_tun`，助手向进程组发送 `SIGTERM`，最多等待 5 秒，再按需 `SIGKILL`；应用会等助手返回后才启动普通内核。助手每秒检查应用 PID，应用退出或崩溃时同样按上述流程结束 TUN 内核；助手重启时会根据 PID 文件清理遗留的 root 内核。TUN 日志位于 root 目录，由助手通过 `read_log` 提供给日志页。

每次修改内核配置的操作先保存新 store，再重启内核。校验或启动失败时，恢复旧 store 并启动旧配置。订阅、规则、端口、DNS、TUN 选项都走这条路径。模式切换与节点选择使用控制接口即时生效，不重启内核。

## 系统代理

`src-tauri/src/sysproxy.rs` 把解析与脚本生成写成纯函数，真实命令只在 macOS 平台分支执行。

1. 从 `networksetup -listallhardwareports` 与 `-listnetworkserviceorder` 取交集，只选中已启用并绑定到物理网卡的**网络服务**。VPN、Tailscale 与应用创建的虚拟服务不会出现在结果中。
2. 读取每个服务的 HTTP、HTTPS、SOCKS 与绕过域名，生成 `ProxySnapshot`。
3. 生成带严格单引号的 shell 脚本，内容是将三种代理指向 `127.0.0.1:<混合端口>` 并设置绕过列表。
4. 把服务列表、端口与绕过列表作为结构化请求发送给特权助手；助手校验后生成并执行 `networksetup` 脚本。首次调用会先安装助手，安装脚本仍通过 base64 编码交给 `osascript`，避免 AppleScript 字符串转义问题。
5. 快照在修改前写入 `system_proxy_snapshot.json`。脚本失败时自动用快照回滚；退出或手动关闭时通过助手恢复。导入备份要求先断开接管，所以不会在这里触发恢复。

macOS 不提供认证代理的密码。恢复时遇到原来的认证代理会关闭它。绕过列表会完整恢复，原始列表为空时使用 `networksetup` 的 `Empty` 占位符清空。

系统代理的启用是事务式的：快照写盘后才执行修改；修改失败时自动恢复；若恢复也失败，快照会保留并把状态标记为“已接管”，让用户可以通过关闭开关重试恢复。应用正常退出、Cmd+Q、SIGTERM、SIGINT 与 SIGHUP 都会尝试清理。应用被强杀时无法运行用户态清理，系统代理可能残留，重新打开应用会恢复本地端口。

服务代理命令本身不访问网络；首次安装助手会出现一次 `osascript` 授权窗口，之后系统代理与 TUN 的开关都不再弹窗。应用启动与加载订阅不需要管理员权限。

## Windows 平台实现

Windows 与 macOS 共享 React 界面、Tauri 命令层、`AppStore` 与 `config.rs` 的配置生成；平台差异只在“内核怎样运行”和“流量怎样接管”两处。

**系统代理（`src-tauri/src/winproxy.rs`）**

- 不使用特权助手，读写当前用户的 `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`：`ProxyEnable`、`ProxyServer`、`ProxyOverride`、`AutoConfigURL`、`AutoDetect`。
- `ProxyServer` 写成 `http=127.0.0.1:<port>;https=127.0.0.1:<port>`，**不写 `socks=`**：Chromium 把 `socks=` 当作"其余流量"的兜底并按 SOCKS4 理解，而 WebSocket（ws/wss）连接会优先使用这个兜底；SOCKS4 不能远程解析域名，客户端只能用系统 DNS（在 DNS 被污染的网络上会得到错误地址），ChatGPT/Codex 桌面端因此报"无法连接网络"。`ProxyOverride` 由绕过列表用分号连接，条目不接受分号或控制字符。
- 开启时清除 `AutoConfigURL` 并把 `AutoDetect` 置 0，避免 PAC 优先于手动代理；关闭/恢复时按快照逐项写回或删除。
- 每次写入后调用 `InternetSetOptionW` 的 `INTERNET_OPTION_SETTINGS_CHANGED` 与 `INTERNET_OPTION_REFRESH`，并向顶层窗口广播 `WM_SETTINGCHANGE`。刷新是尽力而为，注册表才是事实来源。
- `ProxySnapshot` 增加可选的 `windows: WindowsProxyState` 字段（带 `serde(default)`），macOS 快照保持原有 `services` 结构。`commands.rs` 的快照/回滚/退出清理流程对两种平台完全相同。

**内核进程与 Job Object（`src-tauri/src/platform.rs`）**

- 普通（非 TUN）模式不再写 `run-core-user.sh`：`engine.rs` 直接以 `CREATE_NO_WINDOW` 启动 `mihomo.exe -d <core> -f <config>`，标准输出与错误重定向到 `core.log`。
- 子进程被放入设置了 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 的 Job Object，句柄由 `CoreRuntime.guard` 持有。应用正常退出、被结束或因崩溃关闭句柄时，Windows 会结束作业中的内核进程。
- 停止时先 `TerminateJobObject` 再回收 `Child`；进程存活检查改用 `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `GetExitCodeProcess`，不再调用 `libc::kill`。

**TUN 提权助手（`src-tauri/src/winhelper.rs`）**

- 首次开启 TUN 时，应用用 `ShellExecuteExW` 的 `runas` 动词（UAC 一次）以当前用户的管理员令牌启动同一个可执行文件的 `--helper-daemon --helper-app-pid <pid>` 模式；取消授权会得到明确的“已取消管理员授权”错误。
- 助手只根据自身可执行文件位置（或开发时的 `CARGO_MANIFEST_DIR/resources`）定位 `bin/mihomo.exe`、`bin/wintun.dll` 与 `geo/`，不接受调用方传入任意路径。复制内核与 Wintun 驱动前按内置 SHA-256 校验来源，复制后再校验目标；不匹配就拒绝以管理员权限运行。
- 助手把资源复制到 `%ProgramData%\MP\helper`，并在使用前用 `icacls` 把 `%ProgramData%\MP` 的所有者设为 Administrators、DACL 收紧为仅 SYSTEM 与 Administrators 可完全访问；若该路径是符号链接/联接（重解析点）则拒绝运行。已有子项先 `/reset` 为纯继承（清除预先植入的显式 ACE），而授权命令**只作用于目录本身、不带 `/T`**：`/inheritance:r /T` 会删掉已有文件的全部继承 ACE，但 icacls 对文件会忽略带 `(OI)(CI)` 的授权并以退出码 0 报告成功，文件因此得到空 DACL、连管理员都无法读写，之后每次启动助手都会在复制内核时失败。收紧后会逐项检查目录树，仍有"拒绝访问"的条目就整棵删除重建。配置写在同一受保护目录，`mihomo -t` 校验后才启动。
- 助手监听 `127.0.0.1` 的随机端口，与界面交换单行 JSON；令牌由助手随机生成，写入当前用户 AppData 的 `helper-ipc/endpoint.json`。IPC 同样按“同一登录用户可信”建模：其他本地用户无法读取该用户目录，但同一用户的进程可以读取令牌。
- TUN 内核由助手作为子进程启动，放在另一个带 `KILL_ON_JOB_CLOSE` 的 Job Object 中。助手每秒检查应用 PID，应用退出或崩溃时结束内核并退出；重置应用发送的 `ResetRuntime` 也会结束内核并让助手退出。同一次应用运行期间助手常驻，再次开关 TUN 不需要重新授权；应用退出后不留下常驻服务。
- 助手没有安装计划任务或 Windows 服务，因此应用重启后恢复 TUN 会再次请求 UAC。这是与 macOS LaunchDaemon 方案的主要差异。

**其他平台分支**

- 应用菜单只在 macOS 创建；Windows 使用系统标题栏与托盘菜单。
- 托盘图标在 macOS 使用模板图标，Windows 使用普通 PNG 图标。
- Unix 的 `SIGHUP`/`SIGTERM`/`SIGINT` 清理只在 `cfg(unix)` 编译；Windows 依赖 Tauri 的退出事件、托盘退出与 Job Object。
- “打开数据目录”在 Windows 调用 `explorer.exe`，在 macOS 调用 `open`，其他平台调用 `xdg-open`。
- `tauri.macos.conf.json` 与 `tauri.windows.conf.json` 分别声明资源与打包目标：macOS 打包 `app`/`dmg`，Windows 打包 `nsis`（当前用户安装）。

## 权限与边界

| 边界 | 处理 |
| --- | --- |
| 订阅链接 | 只接受 `http` 或 `https`；拒绝内嵌用户名密码；本地文件权限 `0600` |
| 内核配置 | 每次启动前执行 `mihomo -t`；错误摘要只保留可操作的内核错误行 |
| 本地 API | 只监听 `127.0.0.1`；随机密钥；前端请求带 Bearer token；WebSocket 使用 token 查询参数 |
| 前端 CSP | 仅允许自身资源、本地 HTTP 与 WebSocket、内联样式与本地字体 |
| 特权助手 | 安装来源由 root 复制到固定目录；LaunchDaemon 以 root 运行；Unix socket 用 `getpeereid` 只允许安装用户 UID；TUN 配置由助手重新生成并保存在 root 目录 |
| 管理员脚本 | 只在首次安装助手时运行；所有动态值单引号转义；AppleScript 只接收 base64 文本；不拼接密码 |
| 数据目录 | `0700`；配置 `0600`；provider 缓存位于私有目录 |
| 退出与回滚 | 关闭窗口、退出菜单与 Cmd+Q 都走同一清理路径；清理最多等待操作锁 1.5 秒，避免界面卡在长时间操作上；取消授权或后台操作未结束时阻止退出并说明原因 |
| 单实例 | 第二个应用实例立即退出，并唤起已有窗口 |

当前版本的安全边界仍是“同一登录用户可信”。助手、TUN 内核、Geo 数据、配置与缓存由 root 拥有，但助手只校验连接方 UID，没有校验客户端代码签名；同一登录用户下的进程都能调用该助手。正式公开分发前应使用 Developer ID 签名与公证，并让助手通过代码签名要求确认调用方。这个限制不影响单用户本机使用，但应当在使用 TUN 前知晓。

## 前端结构

`AppProvider` 负责启动加载、事件订阅、主题解析、Clash 轮询、流量订阅与订阅元数据同步。页面不各自维护一份全局状态。

- HTTP 请求通过 `src/lib/clash.ts`。连接快照的 `connections` 字段可能是 `null`，入口统一归一化为空数组。
- `/traffic`、`/logs` 与 `/connections` 使用 WebSocket，断线后自动重连。
- `src/lib/bridge.ts` 在真实 Tauri 环境调用 `invoke` 与 Tauri 事件；在浏览器预览中自动切到 `mock.ts`。演示数据只用于界面开发与截图，不参与真实构建数据。
- 浏览器模式支持有状态交互：添加订阅、切换节点、规则保存、主题预览、端口验证、备份等，便于在无管理员权限的情况下验证界面。

界面不使用组件库。按钮、开关、分段控件、弹窗、空状态与日志控制台在 `src/components/ui.tsx` 与 `src/styles/app.css` 中统一定义。浅色主题为默认“晨雾”，深色主题为“夜航”，也可跟随 macOS。

## 平台扩展

共享的资产包括 React 页面、TypeScript 类型、Rust 命令边界、配置生成与 `AppStore`。平台差异集中在“内核怎样运行”和“系统怎样接管流量”。

**Windows**：已按上述设计实现；仍待真实 Windows 环境验证（UAC 授权、WinINet 生效范围、Wintun TUN 流量、退出清理与 NSIS 安装包）。

**Android 与 iOS**：不能沿用桌面 sidecar。VPN 的 TUN 文件描述符由 `VpnService` 或 Network Extension 创建，描述符只在同一进程内有效。整个 mihomo 内核需要以库的形式嵌入应用进程，并暴露与桌面相同的本地控制语义；Android 用 Kotlin `VpnService` 与前台通知，iOS 用 Packet Tunnel Provider、App Group 与签名配置。移动端还要处理后台限制、NE 配置描述文件、电量策略以及应用商店对 VPN 声明的审核。当前代码没有声称这些移动端能力已经存在。

为了让后续迁移少改界面，`Bootstrap` 与 `CoreSnapshot` 不包含 macOS 专属字段；平台专属行为集中在 `sysproxy.rs`、`engine.rs` 的启动分支与 `commands.rs` 的系统集成命令。
