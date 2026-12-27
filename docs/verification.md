# 验证记录

时间：2026-12-27，Asia/Shanghai。环境：macOS 27.3.1，Apple Silicon，Node.js 24.22.3，pnpm 10.30.2，Rust 1.99.1，mihomo v1.19.36。

本记录区分三类结果：自动化测试通过、在真实应用中手动操作通过、没有在本次运行中执行。没有执行的项目不会被写成通过。

## 自动化检查

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 前端严格类型检查与生产构建 | `pnpm build`（含 `noUnusedLocals`、`noUnusedParameters`） | 通过 |
| Rust 单元测试 | `cargo test --lib` | 42 通过，0 失败 |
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
| `release/MyProxy-0.1.0-macos-arm64.dmg` | 约 36.4 MB | `ac42ebc05a8e6d84ec003ef91158aed66bec13ee1b6e36cadea46422a67a0f3a` |
| `release/MyProxy-0.1.0-macos-arm64.zip` | 约 36.4 MB | `57f32cb4cbad37c21c059bc159ff6244172fd2bc549093a1cb8eeade3d5ae76d` |

检查结果：

- `codesign --verify --deep --strict` 通过。签名类型为 ad-hoc，没有 Team Identifier，也没有 Apple 公证。
- `Info.plist` 的 bundle id 为 `com.myproxy.desktop`，版本 `0.1.0`，最低系统版本 `13.0`。
- DMG 可以只读挂载，内含 `MyProxy.app` 与指向 `/Applications` 的软链接。应用内包含 60 MB 的 mihomo 与约 20 MB 的 Geo 数据。
- zip 与 DMG 的 SHA-256 与 `release/SHA256SUMS.txt` 一致。
- 启动发布 `.app` 后，订阅恢复到 6 个节点，当前出口保持为手动选择的 `c62s2`。运行 `scripts/verify-live-proxy.sh` 的结果为：mode `rule`，provider 6 个节点全部 alive，经 7897 访问 ipify 返回 `96.45.188.76` 与 `HTTP:200`，国内站点直连返回 `HTTP:200`。
- 发布版 Cmd+Q 退出后，MyProxy、守护脚本与 mihomo 全部退出，7897 与 19090 释放。
- 修正后的发布版在点击“更新”后，store 的 `updatedAt` 与 provider 的 RFC 3339 时间戳解析结果一致，不再随每分钟轮询变化。
- 对发布版应用进程发送 `SIGTERM` 后，应用、守护脚本与 mihomo 全部退出，7897 与 19090 释放，日志包含 `Mihomo shutting down`。
- 原生窗口截图保存在 `docs/screenshots/release-dashboard-native.webp` 与 `docs/screenshots/release-nodes-native.webp`。

## 未在本次运行中验证

以下项目需要真实的管理员授权或额外工具链，本次没有执行：

- 通过系统授权窗口真实开启、关闭并恢复系统代理，以及修改失败后的自动回滚。已覆盖的部分：真实读取物理网络服务与代理快照、脚本解析与转义、base64 授权的无提权管道、30 个系统代理单元测试。实际修改 `networksetup` 需要管理员确认，没有在无人值守运行中提交，所以事务回滚的真实授权路径仍未实测。
- 通过系统授权窗口真实启动、停止 root TUN 内核以及经 TUN 转发流量。已覆盖的部分：生成的 TUN 配置通过 `mihomo -t`；`launchctl submit` 在当前 macOS 上以普通用户验证可执行；root 脚本与普通守护脚本共用父子 PID 监控结构，普通守护脚本的强杀恢复已实测。
- 在系统代理或 TUN 开启时通过 Dock 退出、强杀应用、注销或重启系统，确认系统代理一定被恢复。正常应用内退出、Cmd+Q 与 SIGTERM 已实测；异常退出的系统代理恢复仍受已知限制约束，见 README。
- 端口冲突的错误提示与回滚。两次尝试（7890 与 7000）都实际绑定成功：测试期间 7890 的原有监听已消失，而 7000 上 AirPlay 与 mihomo 在 macOS 上可以同时绑定；因此没有在真实应用里触发“端口被占用”分支。回滚机制本身已通过非法规则目标触发 `mihomo -t` 失败并验证。
- Developer ID 签名、Apple 公证、应用自动更新、Intel Mac 产物。
- 真实注销并重新登录后的“启动时最小化到菜单栏”路径没有执行；开机启动开关本身已在真实应用中开启并关闭。
- Windows、Android 与 iOS 构建。它们不在本次 macOS 交付范围内。

## 证据文件

- 单元测试：`src-tauri/src/*.rs` 内的 `#[cfg(test)]` 模块，共 42 项。
- 界面预览：`docs/screenshots/dashboard-light.png`、`dashboard-dark.png`、`nodes-light.png`、`subscriptions-light.png`、`rules-light.png`、`connections-light.png`、`logs-light.png`、`settings-light.png`、`settings-tun-dark.png`。
- 发布版原生截图：`docs/screenshots/release-dashboard-native.webp`、`release-nodes-native.webp`。
- 决策与修正：`decisions.tsv`。
- 可重跑检查：`scripts/test-all.sh`、`scripts/verify-live-proxy.sh`、`scripts/build-release.sh`。
