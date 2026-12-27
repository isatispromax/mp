# 架构

本文说明 MyProxy 0.1.0 的结构、状态归属与后续平台边界。macOS 是当前唯一交付目标；Windows、Android 与 iOS 作为后续客户端，不在这份交付范围内。

## 目标与约束

MyProxy 要提供常规代理客户端的核心工作流：导入订阅，选择节点，按规则或全局模式分流，通过系统代理或 TUN 接管流量，观察并结束连接，查看日志，调整 DNS 与端口，安全退出并恢复系统状态。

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
   │ 或 run-core-root.sh        │        │ TUN / 流量统计           │
   │   └─ mihomo (root, TUN)    │        └──────────────────────────┘
   └────────────────────────────┘
                   │ 管理员脚本 (osascript → do shell script)
                   ├── networksetup：系统代理快照、应用、恢复
                   └── launchctl submit/remove：root TUN 守护任务
```

## 数据模型

核心数据定义在 `src-tauri/src/model.rs`，序列化为 camelCase JSON，供前端与 Rust 共用。

- `AppStore` 是持久化的唯一来源，包含 `AppSettings` 与 `Vec<Subscription>`。
- `Subscription` 保存链接、名称、启用状态、自动更新开关、用量与到期时间等元数据。节点协议不进入应用模型，统一由 mihomo 的 proxy-provider 解析。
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
5. 写入空的 `core.log`，启动普通守护脚本或 root TUN 守护脚本。
6. 轮询 `/version`。成功后把实际 mihomo PID 写入快照；全局模式下把 `GLOBAL` 设为 `Proxy`。
7. 启动对应 watchdog，检测进程意外退出。

普通模式的内核由 `run-core-user.sh` 启动。这个脚本把 mihomo 放到自己的进程组，记录 mihomo PID，循环确认应用 PID 仍然存在。应用退出或崩溃后，脚本杀死 mihomo 并清理 PID 文件。Rust 停止内核时向整个进程组发 `SIGTERM`，等待最多两秒，再发 `SIGKILL`。

TUN 模式先写 root 守护脚本，再通过 `osascript` 请求管理员权限，并用 `launchctl submit` 提交任务。root 守护脚本同样监控应用 PID。停止 TUN 时通过管理员脚本移除 launchd 任务，并在验证命令行后终止 PID 文件中的 mihomo 进程。

每次修改内核配置的操作先保存新 store，再重启内核。校验或启动失败时，恢复旧 store 并启动旧配置。订阅、规则、端口、DNS、TUN 选项都走这条路径。模式切换与节点选择使用控制接口即时生效，不重启内核。

## 系统代理

`src-tauri/src/sysproxy.rs` 把解析与脚本生成写成纯函数，真实命令只在 macOS 平台分支执行。

1. 从 `networksetup -listallhardwareports` 与 `-listnetworkserviceorder` 取交集，只选中已启用并绑定到物理网卡的**网络服务**。VPN、Tailscale 与应用创建的虚拟服务不会出现在结果中。
2. 读取每个服务的 HTTP、HTTPS、SOCKS 与绕过域名，生成 `ProxySnapshot`。
3. 生成带严格单引号的 shell 脚本，内容是将三种代理指向 `127.0.0.1:<混合端口>` 并设置绕过列表。
4. 把脚本 base64 编码后传给 `osascript` 的 `do shell script ... with administrator privileges`，避免 AppleScript 字符串转义问题。
5. 快照在修改前写入 `system_proxy_snapshot.json`。脚本失败时自动用快照回滚；退出或手动关闭时恢复。导入备份要求先断开接管，所以不会在这里触发恢复。

macOS 不提供认证代理的密码。恢复时遇到原来的认证代理会关闭它。绕过列表会完整恢复，原始列表为空时使用 `networksetup` 的 `Empty` 占位符清空。

系统代理的启用是事务式的：快照写盘后才执行修改；修改失败时自动恢复；若恢复也失败，快照会保留并把状态标记为“已接管”，让用户可以通过关闭开关重试恢复。应用正常退出、Cmd+Q、SIGTERM、SIGINT 与 SIGHUP 都会尝试清理。应用被强杀时无法运行用户态清理，系统代理可能残留，重新打开应用会恢复本地端口。

服务代理命令本身不访问网络，除了 `osascript` 的授权窗口；应用启动与加载订阅不需要管理员权限。

## 权限与边界

| 边界 | 处理 |
| --- | --- |
| 订阅链接 | 只接受 `http` 或 `https`；拒绝内嵌用户名密码；本地文件权限 `0600` |
| 内核配置 | 每次启动前执行 `mihomo -t`；错误摘要只保留可操作的内核错误行 |
| 本地 API | 只监听 `127.0.0.1`；随机密钥；前端请求带 Bearer token；WebSocket 使用 token 查询参数 |
| 前端 CSP | 仅允许自身资源、本地 HTTP 与 WebSocket、内联样式与本地字体 |
| 管理员脚本 | 所有动态值单引号转义；AppleScript 只接收 base64 文本；不拼接密码 |
| 数据目录 | `0700`；配置 `0600`；provider 缓存位于私有目录 |
| 退出与回滚 | 关闭窗口、退出菜单与 Cmd+Q 都走同一清理路径；清理最多等待操作锁 1.5 秒，避免界面卡在长时间操作上；取消授权或后台操作未结束时阻止退出并说明原因 |
| 单实例 | 第二个应用实例立即退出，并唤起已有窗口 |

当前版本的安全边界是“同一登录用户可信”。TUN 的管理员脚本从用户数据目录读取内核、配置与守护脚本，同账户下的恶意进程可以在管理员授权期间替换这些文件。正式公开分发前应安装由 root 拥有并由签名应用验证的特权助手，把内核、配置与脚本放进 root 管理的目录。这个限制不影响单用户本机使用，但应当在使用 TUN 前知晓。

## 前端结构

`AppProvider` 负责启动加载、事件订阅、主题解析、Clash 轮询、流量订阅与订阅元数据同步。页面不各自维护一份全局状态。

- HTTP 请求通过 `src/lib/clash.ts`。连接快照的 `connections` 字段可能是 `null`，入口统一归一化为空数组。
- `/traffic`、`/logs` 与 `/connections` 使用 WebSocket，断线后自动重连。
- `src/lib/bridge.ts` 在真实 Tauri 环境调用 `invoke` 与 Tauri 事件；在浏览器预览中自动切到 `mock.ts`。演示数据只用于界面开发与截图，不参与真实构建数据。
- 浏览器模式支持有状态交互：添加订阅、切换节点、规则保存、主题预览、端口验证、备份等，便于在无管理员权限的情况下验证界面。

界面不使用组件库。按钮、开关、分段控件、弹窗、空状态与日志控制台在 `src/components/ui.tsx` 与 `src/styles/app.css` 中统一定义。浅色主题为默认“晨雾”，深色主题为“夜航”，也可跟随 macOS。

## 后续平台

共享的资产包括 React 页面、TypeScript 类型、Rust 命令边界、配置生成与 `AppStore`。平台差异集中在“内核怎样运行”和“系统怎样接管流量”。

**Windows**：桌面方向可以复用 Tauri 壳、React 界面与 Rust 命令。需要把 macOS 专属模块替换为 Windows 实现：系统代理通过 WinINet 或注册表写入并用 WinHTTP 刷新；TUN 依赖 Wintun 驱动与管理员启动；内核继续作为 sidecar，守护逻辑改用 Job Object，保证应用退出时子进程一起结束。

**Android 与 iOS**：不能沿用桌面 sidecar。VPN 的 TUN 文件描述符由 `VpnService` 或 Network Extension 创建，描述符只在同一进程内有效。整个 mihomo 内核需要以库的形式嵌入应用进程，并暴露与桌面相同的本地控制语义；Android 用 Kotlin `VpnService` 与前台通知，iOS 用 Packet Tunnel Provider、App Group 与签名配置。移动端还要处理后台限制、NE 配置描述文件、电量策略以及应用商店对 VPN 声明的审核。当前代码没有声称这些移动端能力已经存在。

为了让后续迁移少改界面，`Bootstrap` 与 `CoreSnapshot` 不包含 macOS 专属字段；平台专属行为集中在 `sysproxy.rs`、`engine.rs` 的启动分支与 `commands.rs` 的系统集成命令。
