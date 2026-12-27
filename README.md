# MyProxy

一个面向 macOS 的代理客户端。界面使用 React 与 TypeScript，桌面后端使用 Rust 与 Tauri 2，代理协议、订阅解析、分流与 TUN 由内置的 mihomo 内核处理。

![MyProxy 总览](docs/screenshots/dashboard-light.png)

> 截图使用演示数据。当前交付的平台是 macOS（Apple Silicon）。Windows、Android 与 iOS 仍按共享工程的方式预留，尚未构建。

## 已实现的功能

| 模块 | 能力 |
| --- | --- |
| 订阅 | 添加、编辑、删除、启用或停用订阅；链接可访问性检查；手动更新；全局更新周期与单条自动更新开关；展示流量、到期时间与节点数（订阅服务器返回这些信息时） |
| 节点 | 手动选择、自动优选、故障转移与负载均衡；批量延迟测试；按名称、协议、来源搜索；协议筛选与排序；中文协议标签 |
| 分流 | 规则、全局、直连三种模式；规则列表与命中次数；自定义规则编辑；GeoIP 与 GeoSite 数据更新；国内站点直连 |
| 本地代理 | 混合端口同时提供 HTTP 与 SOCKS5；局域网共享；IPv6；流量嗅探；进程识别；DNS 覆盖（Fake IP 与 Redir Host、DoH） |
| 系统接管 | 系统代理：读取、快照并恢复物理网络服务的 HTTP、HTTPS、SOCKS 与绕过列表；TUN：gVisor、System、Mixed 协议栈，自动路由，自动识别出口网卡，严格路由，DNS 劫持，可调 MTU |
| 观测 | 实时上下行速率与 60 秒曲线；活动连接列表、筛选、搜索、单条关闭与全部关闭；实时日志、等级筛选、搜索、暂停、复制与清空 |
| 桌面集成 | 菜单栏图标与快捷菜单；关闭窗口保留在菜单栏；开机自动启动；启动时最小化；单实例；应用菜单与 Cmd+Q 安全退出 |
| 数据 | JSON 备份导出与导入；重置应用；打开数据目录；订阅链接不显示完整内容，界面只展示主机名 |
| 可靠性 | 每次应用内核配置前调用 `mihomo -t` 校验；启动失败自动回滚到上一份配置与内核；系统代理修改失败自动恢复原设置；内核守护脚本在应用异常退出后结束代理进程 |

## 安装与使用

构建产物位于 `release/`：

- `MyProxy-0.1.0-macos-arm64.dmg`
- `MyProxy-0.1.0-macos-arm64.zip`

打开 DMG 后把 `MyProxy.app` 拖到“应用程序”。应用使用本地临时签名，没有经过 Apple 公证。首次打开时，如果系统提示无法验证开发者，请在访达中右键应用并选择“打开”。

首次使用：

1. 打开 **订阅**，点击 **添加订阅**，粘贴订阅链接并保存。
2. 进入 **节点**，点击 **全部测速**，再选择出口节点。默认策略为自动优选。
3. 回到 **总览**。点击中间的电源按钮开启系统代理；也可以在“流量入口”中开启 TUN 模式。
4. 开启系统代理或 TUN 时，macOS 会显示管理员授权窗口。授权只用于修改网络服务或启动 TUN 内核，MyProxy 不保存管理员密码。

通过应用菜单、Cmd+Q、窗口关闭或菜单栏退出时，如果系统代理或 TUN 正在运行，MyProxy 会先撤销接管。授权被取消时，应用会保留窗口并说明原因，不会假装已经退出。

## 真实连通性结果

在构建与验证环境中，使用提供的订阅完成了以下验证：

- 内核识别出 1 个 Shadowsocks 节点与 5 个 VLESS Reality 节点。
- 在预热完成后，6 个节点逐一通过本地混合端口访问 `https://api.ipify.org`，全部返回 `200`，出口 IP 与所选节点一致。
- 应用内选择 `c62s2` 后，代理出口为 `96.45.188.76`；切到全局模式仍走该节点；切到直连后连接链路为 `DIRECT`。
- 规则模式访问国内站点命中直连；访问境外站点命中 `Match → Proxy`。活动连接页能看到 `Proxy → Auto → 节点` 链路，并成功关闭一条活动连接。
- 自定义规则 `DOMAIN-SUFFIX,example.org,REJECT` 生效；改成不存在的策略组会被内核校验拒绝，应用恢复原配置与原内核。
- Cmd+Q 退出后内核进程、守护进程、PID 文件与监听端口全部清理。对应用进程执行 `SIGKILL` 后，守护脚本也会结束内核。

管理员授权相关的真实改写没有在本次自动化运行中执行：系统代理的实际开启与恢复、TUN 的 root 启动与停用、TUN 流量没有经过真实授权窗口。它们的命令生成、解析、权限取消处理与配置语法已有单元测试或 `mihomo -t` 覆盖，但首次使用时仍需要你在系统授权窗口中确认。完整记录见 [docs/verification.md](docs/verification.md)。

## 数据与安全

应用数据保存在 `~/Library/Application Support/com.myproxy.desktop/`，目录权限为 `0700`，`store.json`、`config.yaml` 与系统代理快照权限为 `0600`。

订阅链接会写入本地配置，mihomo 读取订阅后把原始内容缓存在 `core/proxies/` 中。目录仅当前用户可访问。备份文件没有加密，包含订阅访问凭证，导出后请妥善保管。

本地控制接口只监听 `127.0.0.1:19090`，每次启动使用随机密钥，配置带 bearer token。界面通过 Bearer 密钥与 WebSocket token 读写节点、规则、连接与流量。渲染层使用 CSP，禁止远程脚本与远程样式。

TUN 内核以 root 身份通过 `launchctl submit` 运行，由独立守护脚本监控应用进程；应用退出后守护脚本会结束它。系统代理只修改已启用且绑定到物理网卡的 macOS 网络服务，不修改 VPN 或应用创建的服务。认证代理的密码无法从 macOS 读取，恢复时该代理会被关闭而不是伪造密码。

## 开发

要求：macOS 13 或更新版本、Node.js 24、pnpm 10、Rust 1.77 或更新版本、Xcode Command Line Tools。打包图标与 `.dmg` 需要 macOS 的 `iconutil`、`hdiutil` 等系统工具。

```bash
pnpm install
pnpm dev                 # 浏览器界面预览，自动使用演示数据
pnpm tauri:dev           # 运行真实桌面应用
./scripts/test-all.sh    # 类型检查、前端构建、42 个 Rust 单元测试
./scripts/build-release.sh
```

Rust 依赖在 `.cargo/config.toml` 中通过 `rsproxy.cn` 镜像拉取，因为本次构建环境访问 crates.io 索引超时。如你的网络可直接访问 crates.io，可删除该配置。

`src-tauri/resources/` 已包含固定版本的内核与地理数据库。需要重新下载时运行 `./scripts/fetch-core.sh`，脚本会校验 SHA-256。

### 目录

```text
src/                      React 界面
  pages/                  总览、节点、订阅、规则、连接、日志、设置
  components/             通用界面组件与品牌图标
  lib/                    桥接、Clash API、类型、格式化与演示数据
  state/                  应用状态与事件同步
src-tauri/                Tauri 2 Rust 后端
  src/model.rs            配置、订阅、内核快照等数据模型
  src/config.rs           mihomo 配置生成
  src/engine.rs           内核启动、校验、回滚、日志与守护
  src/commands.rs         暴露给前端的命令与托盘动作
  src/sysproxy.rs         macOS 系统代理快照与脚本
  resources/              内核与 GeoIP/GeoSite 数据
scripts/                  构建、测试、拉取内核、连通性检查
docs/                     架构、验证记录与截图
decisions.tsv             实现过程中的决策与验证日志
```

## 已知限制

- 当前只构建并验证 macOS Apple Silicon；没有 Intel Mac、Windows、Android 或 iOS 产物。
- 启用或关闭系统代理、启动或停止 TUN 会调用 macOS 管理员授权，每次操作可能都需要确认。没有安装常驻特权助手。
- 系统代理启用时不能修改混合端口；需要先关闭系统代理。修改绕过列表后，需要重新开关一次系统代理才会写入 macOS。
- 通过 Dock、脚本或强制结束等方式异常退出，且当时系统代理仍开启时，macOS 的代理可能继续指向已经停止的本地端口。重新打开 MyProxy 会恢复本地监听；也可以在系统设置的网络代理中手动关闭。正常使用应用内退出或 Cmd+Q 时会先恢复系统代理。
- TUN 以管理员权限读取应用数据目录中的脚本、配置与内核文件。这是面向个人本机的实现；在同一账户下运行不受信任程序的环境里，不应开启 TUN。公开分发版本应改用签名、公证并由 root 拥有的特权助手。
- 自定义规则不能包含 `MATCH`；最终兜底规则由应用根据是否存在启用的订阅自动维护。
- 没有内置应用或内核自动更新，也没有完整的规则集订阅编辑器与多语言界面。
- 应用未使用 Developer ID 签名与 Apple 公证，公开分发前需要配置签名、公证与更新通道。
- 目前只支持 Apple Silicon 内核；在 Intel Mac 上需要替换 `fetch-core.sh` 中的内核并重新构建。

## 第三方组件

mihomo v1.19.36 以独立进程运行，许可证为 GPL-3.0，源码位于 <https://github.com/MetaCubeX/mihomo/tree/v1.19.36>。地理数据来自 MetaCubeX 的 meta-rules-dat。界面使用 Tauri 2、React、Lucide 图标、Manrope 与 JetBrains Mono 字体。详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) 与 [licenses/mihomo-GPL-3.0.txt](licenses/mihomo-GPL-3.0.txt)。
