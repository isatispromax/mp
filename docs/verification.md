# 验证记录

时间：2026-12-27 首版验证，2026-12-28 增量验证，2026-12-29 安装脚本修复，Asia/Shanghai。环境：macOS 27.3.1，Apple Silicon，Node.js 24.22.3，pnpm 10.30.2，Rust 1.99.1，mihomo v1.19.36。

本记录区分三类结果：自动化测试通过、在真实应用中手动操作通过、没有在本次运行中执行。没有执行的项目不会被写成通过。

## 自动化检查

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 前端严格类型检查与生产构建 | `pnpm build`（含 `noUnusedLocals`、`noUnusedParameters`） | 通过 |
| Rust 单元测试 | `cargo test --lib` | 51 通过，0 失败（2026-12-29） |
| Tauri 开发包与 DMG | `pnpm tauri build --debug` | 通过，生成 `.app` 与 `.dmg` |
| macOS 发布包 | `./scripts/build-release.sh` | 通过；生成 `.app`、DMG 与 zip，版本 0.1.0，arm64 |
| 界面交互（演示数据） | Playwright，见下 | 全部通过 |
| 演示模式核心流程 | 系统代理、TUN 开关，节点选择，订阅增删改，规则编辑，连接筛选，日志暂停，主题与设置保存 | 全部通过 |

Playwright 用本机 Chrome 打开生产构建的 `?mock=1` 预览，在 1240×820 下逐项点击并断言界面。覆盖的流程包括：

1. 系统代理开关与 TUN 互斥。
2. 规则、全局、直连三种模式切换。
3. 手动与自动策略组切换、节点选择、批量测速。
4. 添加订阅、链接检测、启用、关闭自动更新、删除、编辑弹窗回填。
5. 自定义规则拒绝 `MATCH`，保存带注释的合法规则。
6. 连接搜索与关闭全部确认框。
7. 日志暂停、继续与等级切换。
8. 深色主题预览、设置保存、草稿还原。

控制台没有 error 或 warning。界面预览图在 `docs/screenshots/`。

## 2026-12-28 增量验证

本次针对 TUN 关闭、订阅更新间隔与特权助手做了以下检查：

- `./scripts/test-all.sh` 通过：前端类型检查与生产构建成功，50 个 Rust 单元测试全部通过。
- 特权助手守护进程集成测试通过：以普通用户启动带临时 socket、状态目录与模拟内核的 `--helper-daemon`，完成 Ping、StartTun、TunStatus、StopTun、重复 StopTun 与 ReadLog；StopTun 返回后内核 PID 已不存在；被监控的应用 PID 退出后，TunStatus 在下一轮检查中变为 `running: false`；allowed UID 不匹配的连接收到“未授权的本地用户”。发布版可执行文件的助手模式也通过了 Ping 检查，返回版本 `0.1.0`、协议 `1`。
- 安装脚本通过 `/bin/sh -n` 语法检查，生成的 LaunchDaemon plist 通过 `plutil -lint`，脚本包含路径单引号转义与旧版 TUN 进程清理。
- 浏览器演示模式：打开默认订阅的编辑窗口，开启“自定义更新间隔”，改为 45 分钟并保存后，卡片显示“每 45 分钟更新”。全局周期与单条覆盖会写入生成的 `proxy-providers.interval`（单元测试覆盖 720 分钟全局与 30 分钟覆盖）。
- 最终发布包重新构建并通过 `codesign --verify --deep --strict`，DMG 与 zip 的 SHA-256 与 `release/SHA256SUMS.txt` 一致。

没有在自动化中执行的部分：真实管理员授权安装特权助手、真实 root TUN 启动与停止、真实修改 `networksetup`。这些需要用户在系统授权窗口中输入密码。

## 2026-12-29 安装脚本修复

用户在真实应用中首次点击电源按钮开启系统代理，管理员授权通过，但一直失败。现场证据：`/Library/PrivilegedHelperTools/` 下 helper 与 core 两个二进制已复制（root:wheel 0755），`/Library/Application Support/com.myproxy.desktop/helper` 已创建（root 0700），但 `/Library/LaunchDaemons/com.myproxy.desktop.helper.plist`、助手 socket 与 `/var/log/com.myproxy.desktop.helper.log` 都不存在；系统统一日志显示 osascript 在授权后约 250 ms 退出。也就是安装脚本在复制二进制之后、写 plist 之前中断。

把 `install_script()` 生成的脚本重定向到临时目录后，按真实方式（解码后经管道交给 `/bin/sh`）执行，复现出同一位置的失败。安装脚本使用 `set -eu`，连续三处命令各自都会终止脚本：

1. `cp geosite.dat GeoSite.dat`：macOS 默认 APFS 大小写不敏感，两个名字指向同一文件，`cp` 报 `are identical (not copied)` 并退出 1。这是现场实际中断的位置。用户态 `engine.rs` 里同样的拷贝有 `exists()` 守卫，所以用户态内核目录一直正常。
2. `/bin/printf`：macOS 上不存在，正确路径是 `/usr/bin/printf`。
3. `/bin/chown`：macOS 上不存在，正确路径是 `/usr/sbin/chown`（脚本其他位置本来就用对了）。

原单元测试只对脚本做 `sh -n` 语法检查，无法发现运行期错误；验证记录也曾明确说明真实安装没有执行过。

修复：GeoSite 拷贝改为仅当 `$STATE_DIR/core/GeoSite.dat` 不存在时执行（与 `engine.rs` 一致，大小写敏感与不敏感的文件系统都正确）；两处二进制改为正确路径。新增 `install_script_runs_to_completion_in_sandbox`：在临时目录生成脚本，替换系统路径并把 `chown`、`launchctl` 替换为 `true`，经管道交给 `/bin/sh` 真实执行，断言退出码为 0 且 plist 已写出。去掉 GeoSite 守卫后该测试精确复现现场的 `are identical` 错误，恢复后通过。51 个 Rust 测试全部通过。同时审计了源码中所有生成的 shell 脚本引用的绝对路径二进制，其余均存在。

`HELPER_BUILD` 是 `helper.rs` 等文件的哈希，新构建的戳不同，安装修复后的应用再开启系统代理时会自动重新执行安装脚本并覆盖半成品，不需要手动清理。

## 订阅与真实内核

提供的订阅返回 6 个节点：1 个 Shadowsocks `aes-256-gcm`，5 个 VLESS，使用 TCP、Vision Reality 与 Chrome 指纹。订阅服务器没有返回 `subscription-userinfo`，所以应用显示“未返回用量信息”，到期时间显示为长期。这是数据源行为，不是解析失败。

启动初期曾出现快速切换时短暂失败。预热完成后，用 mihomo 逐个选择节点并通过本地混合端口请求 `https://api.ipify.org`，结果如下：

| 节点 | 协议 | 结果 | 出口 IP |
| --- | --- | --- | --- |
| c62s1 | Shadowsocks | 200 | 199.115.229.248 |
| c62s2 | VLESS Reality | 200 | 96.45.188.76 |
| c62s3 | VLESS Reality | 200 | 104.243.20.224 |
| c62s4 | VLESS Reality | 200 | 23.106.130.229 |
| c62s5 | VLESS Reality | 200 | 104.193.9.150 |
| c62s801 | VLESS Reality | 200 | 176.122.136.83 |

该表来自真实代理流量，不是 TCP 端口探测。最终应用生成的配置中，6 个节点均被内核识别且显示可用。

## 真实应用操作

通过对原生窗口的辅助功能操作与截图，记录了以下结果：

| 操作 | 观察到的结果 |
| --- | --- |
| 启动 `.app` | 主窗口显示，内核状态为运行中，版本 v1.19.36，监听 `127.0.0.1:7897` 与 `127.0.0.1:19090` |
| 在订阅弹窗粘贴链接并检测 | 返回“链接可访问 · 未返回用量信息” |
| 保存订阅 | 内核重启并读取到 6 个节点；`core.log` 显示提供方抓取与监听成功 |
| 全部测速 | 6 个节点都有延迟结果；`c62s1` 约 210 ms，`c62s4` 约 85 ms，`c62s2` 约 206 ms（随网络波动） |
| 选择 c62s2 | 页面标记“当前出口”；`Proxy.now = [默认订阅] c62s2`；经 7897 访问 ipify 返回 96.45.188.76 |
| 全局模式 | `/configs` 的 mode 为 `global`，代理与国内站点均经代理；切回规则后恢复规则分流 |
| 直连模式 | `/configs` 的 mode 为 `direct`，连接链为 `DIRECT` |
| 规则模式 | 国内站点快速直连；`/connections` 中境外连接显示 `Proxy → Auto → 节点`，规则为 `Match` |
| 自定义规则 | `DOMAIN-SUFFIX,example.org,REJECT` 出现在生效规则索引 10；访问 example.org 的 TLS 被拒绝；删除规则后恢复 |
| 非法规则回滚 | `DOMAIN-SUFFIX,example.org,NoSuchGroup` 导致 `mihomo -t` 报 `proxy [NoSuchGroup] not found`；store 未改变，旧内核重新启动并保持代理可用 |
| 端口修改 | 将混合端口改为 7890 后保存成功，内核监听 7890，代理返回 96.45.188.76；之后在界面改回 7897 并再次验证 |
| 订阅更新 | 点击“更新”后，core 日志出现新的订阅请求，store 的 `updatedAt` 更新为 provider 返回的时间戳，节点仍为 6 个；等待每分钟同步不会再把“最近更新”改成当前时间 |
| 连接页 | 在真实流量持续期间显示 1 条活动连接；点击关闭后列表清空并显示“连接已关闭” |
| 日志页 | 首次打开显示 `core.log` 中的启动历史；生成流量后 WebSocket 实时出现 `[TCP] ... --> api.ipify.org:443 ...` 行 |
| 订阅刷新后的会话恢复 | 关闭并重新启动应用后，订阅、6 个节点和手动选择的 c62s2 仍然存在 |
| Cmd+Q 退出 | 应用、守护脚本、mihomo 全部退出，7897/19090 端口释放，`core.pid` 被删除，日志包含 `Mihomo shutting down` |
| 重复启动 | 第二个进程立即退出，只保留一个 MyProxy 进程，原窗口继续显示 |
| 强制结束应用 | 对应用 PID 执行 `SIGKILL` 后约 3 秒，守护脚本与 mihomo 退出，端口释放，PID 文件删除 |
| 开机自动启动 | 在设置中开启后，`~/Library/LaunchAgents/MyProxy.plist` 创建，开关显示为开；关闭后 Toast 提示“已关闭开机自动启动”，LaunchAgent 文件移除 |

## 发布包验证

发布构建由 `./scripts/build-release.sh` 完成。最终生成：

| 文件 | 大小 | SHA-256 |
| --- | --- | --- |
| `release/MyProxy-0.1.0-macos-arm64.dmg` | 约 36.5 MB | `e64ea4aa0a93914ff9cd45d7c5173bb9ee053029db25f1e8efdd13398175db78` |
| `release/MyProxy-0.1.0-macos-arm64.zip` | 约 36.5 MB | `31f40a143444ef4c389388bd2d1140f307af4ae240b71a812a22afb0ca420f4e` |

检查结果：

- `codesign --verify --deep --strict` 通过。签名类型为 ad-hoc，没有 Team Identifier，也没有 Apple 公证。
- `Info.plist` 的 bundle id 为 `com.myproxy.desktop`，版本 `0.1.0`，最低系统版本 `13.0`。
- DMG 可以只读挂载，内含 `MyProxy.app` 与指向 `/Applications` 的软链接。应用内包含 60 MB 的 mihomo 与约 20 MB 的 Geo 数据。
- zip 与 DMG 的 SHA-256 与 `release/SHA256SUMS.txt` 一致。
- 2026-12-28 重新构建的发布版启动后，原生窗口显示新的订阅间隔文案。运行 `scripts/verify-live-proxy.sh` 的结果为：mode `rule`，provider 6 个节点全部 alive，经 7897 访问 ipify 返回 `HTTP:200`，国内站点直连返回 `HTTP:200`。
- 首版（2026-12-27）发布包还验证过 Cmd+Q 退出清理、SIGTERM 清理、订阅更新时间戳与原生截图。本次重构了 TUN 与系统代理的管理员路径，上述发布包级退出验证未在最终构建上全部重跑，相关记录仅作为首版结果保留。

## 2026-12-30 Windows 平台实现验证

本次在 macOS 27.3.1 / Apple Silicon 上完成 Windows x64 平台代码，环境为 Rust 1.99.1、LLVM 20（`clang-cl`、`llvm-lib`、`llvm-rc`）、lld-link 23.1.7、cargo-xwin 0.25.0、NSIS makensis 3.13、Node.js 24、pnpm 10.30.2。

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 前端严格类型检查与生产构建 | `pnpm build` | 通过 |
| macOS Rust 单元测试 | `cargo test --lib` | 58 通过，0 失败（新增 `winproxy` 5 项跨平台纯逻辑测试） |
| macOS 打包配置回归 | `pnpm tauri build --debug --bundles app` | 通过；拆分平台配置后仍生成 `MP.app`（130.75 MiB，未配置公证） |
| Windows 目标交叉编译检查 | `cargo xwin check --target x86_64-pc-windows-msvc` | 通过（只做类型与编译检查，不链接最终安装包，也不能在 macOS 上运行） |
| Windows 测试代码编译 | `cargo xwin test --no-run --lib --target x86_64-pc-windows-msvc` | 通过（生成 Windows 测试可执行文件；依赖 POSIX shell/osascript 的 macOS 专属测试已按平台排除，但测试本身未在 Windows 上执行） |
| Windows 交叉构建与 NSIS 打包 | `pnpm tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc --bundles nsis` | 通过；链接生成 PE32+ x86-64 的 `mp.exe`，NSIS 生成约 25.71 MiB（26,957,962 字节）的 `MP_0.1.0_x64-setup.exe`（SHA-256 `925b16fc339cee235beaac9ba6bb89b0326196509e72b57050382a8366880547`）；生成的 `installer.nsi` 包含 `bin\mihomo.exe`、`bin\wintun.dll` 与 `geo\` 下三个数据文件 |
| Windows 资源 | `mihomo-windows-amd64-v1.19.36.zip` 与 `wintun-0.14.1.zip` | 下载后校验 SHA-256，放入 `src-tauri/resources/bin/mihomo.exe` 与 `wintun.dll` |
| 脚本语法 | `bash -n scripts/fetch-core.sh scripts/build-release.sh` | 通过；PowerShell 脚本为新编写，未在 PowerShell 中执行 |

Windows 代码与检查覆盖：

- `winproxy.rs`：WinINet 代理值生成、绕过列表分号限制、快照 JSON 往返与旧快照兼容，5 项测试在 macOS 上通过；注册表读写与 `InternetSetOptionW` 刷新只在 Windows 目标编译。
- `cargo-xwin` 编译覆盖 `winhelper.rs`、`winproxy.rs`、`platform.rs` 以及 `engine.rs`、`helper.rs`、`lib.rs`、`commands.rs` 的 Windows 分支；`tauri.windows.conf.json` 的 NSIS 目标与资源映射被 `tauri-build` 解析通过。
- 交叉构建产生的安装包已在 `release/MP-0.1.0-windows-x64-setup.exe` 暂存，校验值在 `release/SHA256SUMS-windows.txt`；Tauri 提示跨平台编译为实验性功能，安装包未签名（`Warn Signing ... skipping signing`）。
- 未执行：在真实 Windows 10/11 x64 上安装或运行应用；UAC 授权与取消、`icacls` 目录收紧、Wintun TUN 实际转发、WinINet 系统代理实际生效与恢复、Job Object 在强杀后的清理、NSIS 安装包安装与卸载、PowerShell 资源脚本真实运行。这些项目需要在 Windows 实机上完整验证，当前不能写成通过。

### 反馈修正：TUN 开关不可点击

用户在 Windows 上反馈 TUN 模式开关点不了。检查界面代码后确认：Dashboard 与设置页的 TUN 开关在“内核未运行（`!running`）”或“系统代理已开启（`systemProxyEnabled`）”时被 `disabled` 属性禁用；总览的大电源按钮默认开启的是系统代理，因此系统代理接管期间 TUN 开关无法点击。macOS 与 Windows 共用同一前端逻辑。

修正：

- TUN 开关只在其他切换任务进行中禁用；系统代理开启时点击 TUN，会先调用 `setSystemProxy(false)` 关闭并恢复系统代理，再调用 `setTunEnabled(true)`。内核未运行时点击 TUN 也会提交切换，由后端按新配置重新启动内核，失败时显示错误提示而不是把控件置灰。
- 反向同样处理：TUN 开启时点击系统代理会先关闭 TUN，再开启系统代理。设置页与总览页保持一致。
- 设置页 TUN 说明由“与系统代理互斥/系统代理开启时无法启用 TUN”改为“开启时自动切换接管方式/开启 TUN 时会自动关闭系统代理”；Dashboard 的接管说明按 Windows/macOS 分别显示。
- 同时修正 `state.rs` 在 Windows 开发模式下检测内置内核时仍查找无扩展名 `bin/mihomo` 的问题（安装版不受影响，它直接使用 exe 同级的资源目录）。

验证：`pnpm build` 通过；`cargo test --lib` 58 项通过；`cargo xwin check --target x86_64-pc-windows-msvc` 无警告；重新交叉打包生成约 25.71 MiB 的更新安装包（SHA-256 `925b16fc339cee235beaac9ba6bb89b0326196509e72b57050382a8366880547`）。本次修正尚未在真实 Windows 实机上点击验证。

## 未在本次运行中验证

以下项目需要真实的管理员授权或额外工具链，本次没有执行：

- 通过系统授权窗口真实安装特权助手，以及通过助手真实开启、关闭并恢复系统代理。2026-12-29 用户的首次真实安装已暴露并修复了安装脚本的三处运行期错误（见上文），但修复后的真实安装与随后的系统代理开启、关闭、恢复仍待用户在授权窗口中确认。已覆盖的部分：助手协议与守护进程生命周期集成测试、安装脚本语法与沙箱内真实执行、plist 校验、系统代理脚本解析与转义、base64 授权的无提权管道。实际修改 `networksetup` 需要管理员确认，没有在无人值守运行中提交，所以事务回滚的真实授权路径仍未实测。
- 通过助手真实启动、停止 root TUN 内核以及经 TUN 转发流量。已覆盖的部分：TUN 配置生成与 `mihomo -t` 校验、助手 StartTun/StopTun/Status/ReadLog 与模拟内核集成测试、应用进程退出后的自动停止、未授权 UID 拒绝。需要 root 的真实 TUN 路径仍未实测。
- 在系统代理或 TUN 开启时通过 Dock 退出、强杀应用、注销或重启系统，确认系统代理一定被恢复。正常应用内退出、Cmd+Q 与 SIGTERM 已实测；异常退出的系统代理恢复仍受已知限制约束，见 README。
- 端口冲突的错误提示与回滚。两次尝试（7890 与 7000）都实际绑定成功：测试期间 7890 的原有监听已消失，而 7000 上 AirPlay 与 mihomo 在 macOS 上可以同时绑定；因此没有在真实应用里触发“端口被占用”分支。回滚机制本身已通过非法规则目标触发 `mihomo -t` 失败并验证。
- Developer ID 签名、Apple 公证、应用自动更新、Intel Mac 产物。
- 真实注销并重新登录后的“启动时最小化到菜单栏”路径没有执行；开机启动开关本身已在真实应用中开启并关闭。
- Windows 运行时与 Android、iOS 构建：Windows 已完成 `cargo-xwin` 交叉编译检查、共享单元测试与交叉生成的 NSIS 安装包，但尚未在 Windows 实机上安装或运行；Android 与 iOS 仍未实现。

## 证据文件

- 单元测试：`src-tauri/src/*.rs` 内的 `#[cfg(test)]` 模块，共 58 项（2026-12-30，含 5 项 Windows 代理纯逻辑测试）；特权助手集成测试使用模拟内核验证进程生命周期，安装脚本在沙箱内经管道真实执行到写出 plist。
- 界面预览：`docs/screenshots/dashboard-light.png`、`dashboard-dark.png`、`nodes-light.png`、`subscriptions-light.png`、`rules-light.png`、`connections-light.png`、`logs-light.png`、`settings-light.png`、`settings-tun-dark.png`。
- 发布版原生截图：`docs/screenshots/release-dashboard-native.webp`、`release-nodes-native.webp`。
- 决策与修正：`decisions.tsv`。
- 可重跑检查：`scripts/test-all.sh`、`scripts/verify-live-proxy.sh`、`scripts/build-release.sh`。
