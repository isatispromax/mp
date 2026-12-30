# MP

一个面向 macOS 与 Windows 的代理客户端。界面使用 React 与 TypeScript，桌面后端使用 Rust 与 Tauri 2，代理协议、订阅解析、分流与 TUN 由内置的 mihomo 内核处理。

![MP 总览](docs/screenshots/dashboard-light.png)

> 截图使用演示数据。macOS（Apple Silicon）是已完成完整验证的交付平台；Windows x64 已实现系统代理、TUN、内核守护与打包配置，并通过 Windows 目标的交叉编译检查（cargo-xwin）与共享单元测试，但尚未在真实 Windows 机器上完成运行时验证。Android 与 iOS 仍未实现。

## 已实现的功能

| 模块 | 能力 |
| --- | --- |
| 订阅 | 添加、编辑、删除、启用或停用订阅；链接可访问性检查；手动更新；全局更新周期、单条更新间隔覆盖与单条自动更新开关；展示流量、到期时间与节点数（订阅服务器返回这些信息时） |
| 节点 | 手动选择、自动优选、故障转移与负载均衡；批量延迟测试；按名称、协议、来源搜索；协议筛选与排序；中文协议标签 |
| 分流 | 规则、全局、直连三种模式；规则列表与命中次数；自定义规则编辑；GeoIP 与 GeoSite 数据更新；国内站点直连 |
| 本地代理 | 混合端口同时提供 HTTP 与 SOCKS5；局域网共享；IPv6；流量嗅探；进程识别；DNS 覆盖（Fake IP 与 Redir Host、DoH） |
| 系统接管 | 系统代理：读取、快照并恢复物理网络服务的 HTTP、HTTPS、SOCKS 与绕过列表；TUN：gVisor、System、Mixed 协议栈，自动路由，自动识别出口网卡，严格路由，DNS 劫持，可调 MTU；两者由一次性安装的特权助手执行，日常开关不再输入密码 |
| 观测 | 实时上下行速率与 60 秒曲线；活动连接列表、筛选、搜索、单条关闭与全部关闭；实时日志、等级筛选、搜索、暂停、复制与清空 |
| 桌面集成 | 菜单栏图标与快捷菜单；关闭窗口保留在菜单栏；开机自动启动；启动时最小化；单实例；应用菜单与 Cmd+Q 安全退出 |
| 数据 | JSON 备份导出与导入；重置应用；打开数据目录；订阅链接不显示完整内容，界面只展示主机名 |
| 可靠性 | 每次应用内核配置前调用 `mihomo -t` 校验；启动失败自动回滚到上一份配置与内核；系统代理修改失败自动恢复原设置；内核守护脚本在应用异常退出后结束代理进程 |
| Windows | 系统代理写入当前用户的 WinINet 注册表设置并通过 `InternetSetOptionW` 刷新（无需管理员）；TUN 使用随应用分发的 `wintun.dll`，通过 UAC 提权的助手进程运行并托管内核；普通内核由 Job Object 守护，应用崩溃时自动结束；支持 NSIS 安装包构建 |

## 安装与使用

### macOS（Apple Silicon）

构建产物位于 `release/`：

- `MP-0.1.0-macos-arm64.dmg`
- `MP-0.1.0-macos-arm64.zip`

打开 DMG 后把 `MP.app` 拖到“应用程序”。应用使用本地临时签名，没有经过 Apple 公证。首次打开时，如果系统提示无法验证开发者，请在访达中右键应用并选择“打开”。

首次使用：

1. 打开 **订阅**，点击 **添加订阅**，粘贴订阅链接并保存。
2. 进入 **节点**，点击 **全部测速**，再选择出口节点。默认策略为自动优选。
3. 回到 **总览**。点击中间的电源按钮开启系统代理；也可以在“流量入口”中开启 TUN 模式。
4. 首次开启系统代理或 TUN 时，macOS 会显示一次管理员授权窗口，用于安装 MP 特权助手。MP 不保存管理员密码。助手安装完成后，开启、关闭系统代理或 TUN，以及退出清理都不再弹出密码窗口。

通过应用菜单、Cmd+Q、窗口关闭或菜单栏退出时，如果系统代理或 TUN 正在运行，MP 会先撤销接管。首次安装助手时若授权被取消，应用会保留窗口并说明原因，不会假装已经退出。

### Windows（x64）

在 Windows 上运行 `.\scripts\build-release.ps1` 生成 NSIS 安装包，产物位于 `release/MP-<版本>-windows-x64-setup.exe`。需要 Windows 10/11 x64、Node.js 24、pnpm 10、Rust 稳定版 MSVC 工具链、Visual Studio Build Tools（C++ 工作负载）与 WebView2 运行时。当前未配置代码签名证书，首次运行安装包时 SmartScreen 可能会提示未知发布者。

`release/` 下另附一份本次在 macOS 上用 `cargo-xwin` 交叉构建的 `MP-0.1.0-windows-x64-setup.exe`（校验值见 `release/SHA256SUMS-windows.txt`）；它没有在 Windows 实机上安装或运行过，正式分发前应优先在 Windows 上重新构建并验证。

首次使用：

1. 打开 **订阅**，添加订阅；进入 **节点** 测速并选择出口。
2. 在 **总览** 开启系统代理。Windows 系统代理写入当前用户的 WinINet 设置，**不需要管理员权限**，对 IE/Edge/Chrome 等遵循系统代理的应用生效。
3. TUN 模式首次开启时会弹出一次 UAC 授权窗口，启动 MP 特权助手。助手按内置 SHA-256 校验 `mihomo.exe` 与 `wintun.dll` 后，把它们复制到 `%ProgramData%\MP\helper`（仅 SYSTEM 与 Administrators 可访问），并在管理员权限下运行 mihomo。同一次应用运行期间再次开关 TUN 不再弹出授权窗口；退出应用后助手随之结束，下次启动应用再开启 TUN 需要重新授权。
4. 退出应用或关闭系统代理时，MP 按启用前的快照恢复当前用户的 Windows 代理设置（`ProxyEnable`、`ProxyServer`、`ProxyOverride`、`AutoConfigURL`、`AutoDetect`）。

Windows 的 TUN 需要随应用分发的 Wintun 驱动（0.14.1，见第三方组件说明）。应用退出或崩溃后，助手的 PID 监控线程会结束 TUN 内核；普通（非 TUN）内核由 Job Object 的 `KILL_ON_JOB_CLOSE` 保证一起退出。

## 真实连通性结果

在构建与验证环境中，使用提供的订阅完成了以下验证：

- 内核识别出 1 个 Shadowsocks 节点与 5 个 VLESS Reality 节点。
- 在预热完成后，6 个节点逐一通过本地混合端口访问 `https://api.ipify.org`，全部返回 `200`，出口 IP 与所选节点一致。
- 应用内选择 `c62s2` 后，代理出口为 `96.45.188.76`；切到全局模式仍走该节点；切到直连后连接链路为 `DIRECT`。
- 规则模式访问国内站点命中直连；访问境外站点命中 `Match → Proxy`。活动连接页能看到 `Proxy → Auto → 节点` 链路，并成功关闭一条活动连接。
- 自定义规则 `DOMAIN-SUFFIX,example.org,REJECT` 生效；改成不存在的策略组会被内核校验拒绝，应用恢复原配置与原内核。
- Cmd+Q 退出后内核进程、守护进程、PID 文件与监听端口全部清理。对应用进程执行 `SIGKILL` 后，守护脚本也会结束内核。

特权助手的真实安装与管理员授权窗口没有在本次自动化运行中执行：系统代理的实际开启与恢复、TUN 的 root 启动与停用、TUN 流量没有经过真实授权窗口。助手协议、守护进程启停、命令生成、解析、权限取消处理与配置语法已有单元测试、集成测试或 `mihomo -t` 覆盖，但首次使用时仍需要你在系统授权窗口中确认。完整记录见 [docs/verification.md](docs/verification.md)。

## 数据与安全

macOS 的应用数据保存在 `~/Library/Application Support/com.myproxy.desktop/`，目录权限为 `0700`，`store.json`、`config.yaml` 与系统代理快照权限为 `0600`。

Windows 的应用数据保存在 `%APPDATA%\com.myproxy.desktop\`（Tauri 的 per-user 数据目录）。TUN 的受保护运行副本位于 `%ProgramData%\MP\helper`，由助手通过 `icacls` 收紧为仅 SYSTEM 与 Administrators 可访问；助手拒绝使用符号链接或联接作为该目录。助手与本机界面之间通过 `127.0.0.1` 的随机端口通信，令牌写入当前用户 AppData 下的 `helper-ipc/endpoint.json`。系统代理快照与备份同样包含敏感信息，导出后请妥善保管。

订阅链接会写入本地配置，mihomo 读取订阅后把原始内容缓存在 `core/proxies/` 中。目录仅当前用户可访问。备份文件没有加密，包含订阅访问凭证，导出后请妥善保管。

本地控制接口只监听 `127.0.0.1:19090`，每次启动使用随机密钥，配置带 bearer token。界面通过 Bearer 密钥与 WebSocket token 读写节点、规则、连接与流量。渲染层使用 CSP，禁止远程脚本与远程样式。

首次启用系统代理或 TUN 时，应用会请求一次管理员授权，把 MP 可执行文件、内核和 Geo 数据复制到由 root 拥有的目录，并注册 `com.myproxy.desktop.helper` LaunchDaemon。后续操作通过本地 Unix socket 发送结构化请求，助手只接受安装用户 UID 的连接。TUN 内核由助手作为子进程托管，配置由助手重新生成并保存在 root 目录；关闭或应用退出时助手会发送 SIGTERM 并等待内核退出，必要时再强制结束。系统代理只修改已启用且绑定到物理网卡的 macOS 网络服务，不修改 VPN 或应用创建的服务。认证代理的密码无法从 macOS 读取，恢复时该代理会被关闭而不是伪造密码。

## 开发

macOS 要求：macOS 13 或更新版本、Node.js 24、pnpm 10、Rust 1.92 或更新版本、Xcode Command Line Tools。打包图标与 `.dmg` 需要 macOS 的 `iconutil`、`hdiutil` 等系统工具。

Windows 要求：Windows 10/11 x64、Node.js 24、pnpm 10、Rust 稳定版 MSVC 工具链、Visual Studio Build Tools（C++ 工作负载）；运行应用需要 WebView2 运行时。

```bash
pnpm install
pnpm dev                 # 浏览器界面预览，自动使用演示数据
pnpm tauri:dev           # 运行真实桌面应用
./scripts/test-all.sh    # 类型检查、前端构建、Rust 单元测试
./scripts/build-release.sh
```

Windows（PowerShell）：

```powershell
pnpm install
pnpm build
.\scripts\fetch-core.ps1        # 校验并下载 mihomo.exe、wintun.dll 与 Geo 数据
pnpm tauri build                # 生成 NSIS 安装包
.\scripts\build-release.ps1     # 构建并暂存 release/MP-<版本>-windows-x64-setup.exe
```

在 macOS 上交叉检查 Windows 代码（需要 `cargo-xwin`、LLVM 与 Rust 的 `x86_64-pc-windows-msvc` 目标）：

```bash
(cd src-tauri && cargo xwin check --target x86_64-pc-windows-msvc)
```

Rust 依赖在 `.cargo/config.toml` 中通过 `rsproxy.cn` 镜像拉取，因为本次构建环境访问 crates.io 索引超时。如你的网络可直接访问 crates.io，可删除该配置。

`src-tauri/resources/` 已包含固定版本的内核与地理数据库。需要重新下载时运行 `./scripts/fetch-core.sh`，脚本会校验 SHA-256。

`src-tauri/resources/bin/` 同时包含 macOS arm64 的 `mihomo` 与 Windows x64 的 `mihomo.exe`、`wintun.dll`。`./scripts/fetch-core.sh` 默认按宿主平台下载，也可以传 `macos-arm64` 或 `windows-x64` 显式指定。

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
  src/helper.rs           特权助手安装、守护进程、TUN 托管与系统代理命令
  src/winhelper.rs        Windows UAC 提权助手、本地 IPC、Job Object 与 TUN 托管
  src/winproxy.rs         Windows WinINet 系统代理（注册表快照/恢复）
  src/platform.rs         进程存活检测与跨平台内核守护
  src/commands.rs         暴露给前端的命令与托盘动作
  src/sysproxy.rs         macOS 系统代理快照与脚本
  resources/              内核与 GeoIP/GeoSite 数据
scripts/                  构建、测试、拉取内核、连通性检查
docs/                     架构、验证记录与截图
decisions.tsv             实现过程中的决策与验证日志
```

## 已知限制

- macOS Apple Silicon 已完整构建并验证；Windows x64 已实现并生成打包配置，但本次只在 macOS 上完成 Windows 目标交叉编译检查与共享单元测试，**尚未在真实 Windows 机器上验证系统代理、TUN、UAC 授权与退出清理**；没有 Intel Mac、Android 或 iOS 产物。
- Windows 的系统代理是当前用户的 WinINet 设置（`HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`）；不覆盖 WinHTTP、部分服务模式应用或自管代理的应用。WinINET 的绕过列表以分号分隔，条目不能包含分号，CIDR 写法（如 `10.0.0.0/8`）可能被 WinINET 忽略；应用会保留这些条目但不会转换它们。
- Windows 的 TUN 通过 UAC 按需启动助手，只在本次应用运行期间有效，没有安装常驻 Windows 服务；应用重启后再开启 TUN 需要再次授权。若应用在 TUN 开启时异常退出，助手会结束内核，下次启动应用恢复 TUN 时可能再次请求 UAC。TUN 模式需要 Wintun 驱动与管理员权限。
- Windows 构建产物未配置代码签名；Windows 安装包默认按当前用户安装，不写入 Program Files。
- 首次启用系统代理或 TUN 需要管理员授权安装特权助手；之后开关与退出清理不需要重复输入密码。应用升级后如果助手构建版本变化，下一次特权操作会再次请求一次授权以更新助手。
- 系统代理启用时不能修改混合端口；需要先关闭系统代理。修改绕过列表后，需要重新开关一次系统代理才会写入 macOS。
- 通过 Dock、脚本或强制结束等方式异常退出，且当时系统代理仍开启时，macOS 的代理可能继续指向已经停止的本地端口。重新打开 MP 会恢复本地监听；也可以在系统设置的网络代理中手动关闭。正常使用应用内退出或 Cmd+Q 时会先恢复系统代理。
- 特权助手只校验连接方 UID，没有验证客户端代码签名；同一登录用户下的进程都能调用它。助手和 TUN 使用的内核、Geo 数据、配置与缓存由 root 拥有，但当前仍是面向个人本机的实现。公开分发版本应使用 Developer ID 签名与公证，并让助手校验客户端签名要求。
- 自定义规则不能包含 `MATCH`；最终兜底规则由应用根据是否存在启用的订阅自动维护。
- 没有内置应用或内核自动更新，也没有完整的规则集订阅编辑器与多语言界面。
- 应用未使用 Developer ID 签名与 Apple 公证，公开分发前需要配置签名、公证与更新通道。
- 目前只支持 Apple Silicon 内核；在 Intel Mac 上需要替换 `fetch-core.sh` 中的内核并重新构建。

## 第三方组件

mihomo v1.19.36 以独立进程运行，许可证为 GPL-3.0，源码位于 <https://github.com/MetaCubeX/mihomo/tree/v1.19.36>。地理数据来自 MetaCubeX 的 meta-rules-dat。Windows 的 TUN 使用 WireGuard LLC 的 Wintun 0.14.1 预编译驱动，许可证见 [licenses/wintun-LICENSE.txt](licenses/wintun-LICENSE.txt)。界面使用 Tauri 2、React、Lucide 图标、Manrope 与 JetBrains Mono 字体。详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) 与 [licenses/mihomo-GPL-3.0.txt](licenses/mihomo-GPL-3.0.txt)。
