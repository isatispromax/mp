import { useMemo } from "react";
import {
  Activity,
  ArrowDown,
  ArrowRight,
  ArrowUp,
  Cable,
  ChevronRight,
  CircleAlert,
  Clock,
  Globe,
  Network,
  Power,
  Radio,
  RefreshCw,
  ShieldCheck,
  TriangleAlert,
  Waypoints,
} from "lucide-react";
import { appCommands } from "../lib/bridge";
import { clashApi } from "../lib/clash";
import type { ProxyMode } from "../lib/types";
import { useConnections } from "../lib/useConnections";
import { useTask } from "../lib/useTask";
import {
  cn,
  daysUntil,
  delayTone,
  formatBytes,
  formatInterval,
  formatSpeed,
  formatTime,
  modeLabel,
  protocolLabel,
  shortExitName,
  splitNodeName,
  subscriptionUsage,
} from "../lib/utils";
import { useApp } from "../state/AppContext";
import { TrafficChart } from "../components/TrafficChart";
import {
  Badge,
  Button,
  Card,
  EmptyState,
  PageHeader,
  Segmented,
  Spinner,
  Switch,
} from "../components/ui";

const MODE_OPTIONS = [
  { value: "rule" as ProxyMode, label: "规则", icon: Waypoints },
  { value: "global" as ProxyMode, label: "全局", icon: Globe },
  { value: "direct" as ProxyMode, label: "直连", icon: ArrowRight },
];

function todayLabel(): string {
  const date = new Intl.DateTimeFormat("zh-CN", {
    year: "numeric",
    month: "long",
    day: "numeric",
  }).format(new Date());
  const weekday = new Intl.DateTimeFormat("zh-CN", { weekday: "long" }).format(new Date());
  return `${date} · ${weekday}`;
}

function latencyText(delay: number | null): string {
  if (delay === null) return "未测速";
  return `${delay} ms`;
}

export function DashboardPage() {
  const {
    settings,
    subscriptions,
    bootstrap,
    core,
    running,
    connected,
    proxies,
    nodes,
    exitNode,
    trafficSamples,
    trafficLatest,
    trafficConnected,
    clashError,
    refreshClash,
    setPage,
    notify,
  } = useApp();
  const { busy, run } = useTask();
  const { snapshot: connections } = useConnections(running);
  const isWindows = bootstrap.platform === "windows";

  const activeSub = useMemo(
    () => subscriptions.find((sub) => sub.enabled) ?? subscriptions[0] ?? null,
    [subscriptions],
  );
  const quota = activeSub ? subscriptionUsage(activeSub) : null;
  const expiryDays = daysUntil(activeSub?.expiresAt);
  const selectedNode = nodes.find((node) => node.name === exitNode) ?? null;
  const exitIsGroup = exitNode === "Auto" || exitNode === "Fallback" || exitNode === "Balance";
  const exitLabel = exitIsGroup
    ? "正在自动选择"
    : exitNode === "DIRECT" || exitNode === "REJECT"
      ? shortExitName(exitNode, proxies)
      : selectedNode?.displayName ??
        (exitNode ? splitNodeName(exitNode).name : "尚未选择");
  const quickNodes = useMemo(
    () =>
      [...nodes]
        .filter((node) => node.alive && node.name !== exitNode)
        .sort((a, b) => (a.delay ?? 99999) - (b.delay ?? 99999))
        .slice(0, 3),
    [nodes, exitNode],
  );
  const activeConnections = connections?.connections ?? [];
  const enabledCount = subscriptions.filter((sub) => sub.enabled).length;

  const toggleConnection = async () => {
    if (connected) {
      if (settings.tunEnabled) {
        await run("power", () => appCommands.setTunEnabled(false), {
          success: "已关闭 TUN 接管",
          errorTitle: "关闭 TUN 失败",
        });
      } else {
        await run("power", () => appCommands.setSystemProxy(false), {
          success: "系统代理已关闭",
          errorTitle: "关闭系统代理失败",
        });
      }
      return;
    }
    if (!running) {
      notify({
        tone: "info",
        title: "代理内核尚未就绪",
        detail: core.status === "error" ? core.message ?? "请先重试启动内核。" : "请稍等片刻再连接。",
      });
      return;
    }
    if (enabledCount === 0) {
      notify({
        tone: "info",
        title: "先添加一条订阅",
        detail: "有可用节点后才能接管系统流量。",
      });
      setPage("subscriptions");
      return;
    }
    await run("power", () => appCommands.setSystemProxy(true), {
      success: "系统代理已接管",
      errorTitle: "开启系统代理失败",
    });
  };

  const toggleTakeover = async (kind: "system" | "tun", next: boolean) => {
    if (kind === "system") {
      await run(
        "system",
        async () => {
          if (next && settings.tunEnabled) {
            await appCommands.setTunEnabled(false);
          }
          return appCommands.setSystemProxy(next);
        },
        {
        success: next ? "系统代理已接管" : "系统代理已关闭",
        errorTitle: next ? "开启系统代理失败" : "关闭系统代理失败",
        },
      );
    } else {
      await run(
        "tun",
        async () => {
          if (next && settings.systemProxyEnabled) {
            await appCommands.setSystemProxy(false);
          }
          return appCommands.setTunEnabled(next);
        },
        {
        success: next ? "TUN 模式已开启" : "TUN 模式已关闭",
        errorTitle: next ? "开启 TUN 失败" : "关闭 TUN 失败",
        },
      );
    }
  };

  const selectMode = (mode: ProxyMode) => {
    if (mode === settings.mode) return;
    void run("mode", () => appCommands.setMode(mode), {
      errorTitle: "切换模式失败",
      onSuccess: () => void refreshClash(),
    });
  };

  const selectQuickNode = async (name: string) => {
    const ok = await run(
      "quick-node",
      async () => {
        await clashApi.selectProxy("Proxy", name);
        await refreshClash();
        return null;
      },
      {
        onSuccess: () => notify({ tone: "success", title: "已切换节点", detail: splitNodeName(name).name }),
        errorTitle: "切换节点失败",
      },
    );
    return ok;
  };

  const heroTitle = connected
    ? "网络已接管"
    : running
      ? "准备连接"
      : core.status === "error"
        ? "引擎需要处理"
        : "正在唤醒引擎";
  const heroDescription = connected
    ? `${settings.tunEnabled ? "TUN 模式" : "系统代理"}正在把流量交给 MP，当前使用${modeLabel(settings.mode)}。`
    : running
      ? "代理内核已就绪。点击左侧按钮，让流量经由所选节点分流。"
      : core.status === "error"
        ? "内核没能按当前配置启动。请检查错误提示后重试，或调整设置。"
        : "正在校验配置并启动 mihomo，稍候即可连接。";

  const quotaPercent = quota ? Math.round(quota.ratio * 100) : 0;
  const quotaUnavailable = !activeSub || !activeSub.total || activeSub.total <= 0;

  return (
    <div className="page dashboard-page">
      <PageHeader
        kicker={todayLabel()}
        title="网络总览"
        subtitle="连接状态、实时流量和当前线路。"
        actions={
          <Button
            variant="ghost"
            size="sm"
            icon={RefreshCw}
            loading={busy === "refresh"}
            onClick={() => void run("refresh", async () => { await refreshClash(); }, { silentSuccess: true })}
          >
            刷新状态
          </Button>
        }
      />

      {core.status === "error" && (
        <div className="banner banner-danger">
          <div className="banner-icon">
            <TriangleAlert size={19} />
          </div>
          <div className="banner-copy">
            <div className="banner-title">代理内核未能启动</div>
            <div className="banner-detail">{core.message ?? "请查看日志并重试。"}</div>
          </div>
          <Button
            variant="secondary"
            size="sm"
            icon={RefreshCw}
            loading={busy === "restart"}
            onClick={() =>
              void run("restart", () => appCommands.restartCore(), {
                success: "代理内核已重新启动",
                errorTitle: "重新启动失败",
              })
            }
          >
            重试启动
          </Button>
        </div>
      )}
      {clashError && core.status !== "error" && (
        <div className="banner banner-warning">
          <div className="banner-icon">
            <CircleAlert size={19} />
          </div>
          <div className="banner-copy">
            <div className="banner-title">暂时读不到节点状态</div>
            <div className="banner-detail">{clashError}</div>
          </div>
          <Button variant="ghost" size="sm" icon={RefreshCw} onClick={() => void refreshClash()}>
            重试
          </Button>
        </div>
      )}

      <div className="dashboard-grid">
        <Card tone="dark" className="hero-card">
          <div className="hero-rings" aria-hidden="true">
            <span />
            <span />
            <span />
          </div>
          <div className="hero-top">
            <div className="hero-top-label">
              <span className={cn("status-dot", connected ? "dot-online" : running ? "dot-idle" : "dot-offline")} />
              {connected ? "已连接" : running ? "引擎待命" : core.status === "error" ? "引擎异常" : "正在启动"}
            </div>
            <span className="hero-version">{core.version ? `mihomo ${core.version}` : `MP ${core.status}`}</span>
          </div>

          <div className="hero-main">
            <div className="power-wrap">
              <button
                type="button"
                className={cn("power-button", connected && "is-on", busy === "power" && "is-busy")}
                onClick={() => void toggleConnection()}
                disabled={busy === "power" || busy === "system" || busy === "tun" || core.status === "starting"}
                aria-label={connected ? "断开网络接管" : "开启系统代理并连接"}
              >
                <span className="power-halo" aria-hidden="true" />
                {busy === "power" ? <Spinner size={30} /> : <Power size={34} strokeWidth={2.2} />}
              </button>
              <span className="power-caption">
                {busy === "power" ? "正在切换" : connected ? "点击断开" : "点击连接"}
              </span>
            </div>
            <div className="hero-copy">
              <div className="hero-eyebrow">连接状态</div>
              <h2>{heroTitle}</h2>
              <p>{heroDescription}</p>
              <div className="hero-route">
                <span className="route-pill">
                  <ShieldCheck size={14} />
                  {settings.tunEnabled ? "TUN" : settings.systemProxyEnabled ? "系统代理" : "未接管"}
                </span>
                <span className="route-arrow">/</span>
                <span>{modeLabel(settings.mode)}</span>
              </div>
            </div>
          </div>

          <div className="hero-metrics">
            <div className="hero-metric hero-metric-wide">
              <span className="hero-metric-label">当前出口</span>
              <span className="hero-metric-value">{exitLabel}</span>
              <span className="hero-metric-sub">
                {selectedNode
                  ? `${protocolLabel(selectedNode.protocol)} · ${selectedNode.sourceName}`
                  : exitNode === "DIRECT" || exitIsGroup
                    ? modeLabel(settings.mode)
                    : "等待节点数据"}
              </span>
            </div>
            <div className="hero-metric">
              <span className="hero-metric-label">节点延迟</span>
              <span className={cn("hero-metric-value", "is-numeric", `delay-${delayTone(selectedNode?.delay ?? null)}`)}>
                {latencyText(selectedNode?.delay ?? null)}
              </span>
              <span className="hero-metric-sub">{selectedNode?.alive ? "最近一次测速" : "尚未测速"}</span>
            </div>
            <div className="hero-metric">
              <span className="hero-metric-label">规则条目</span>
              <span className="hero-metric-value is-numeric">{12 + settings.customRules.length}</span>
              <span className="hero-metric-sub">含 {settings.customRules.length} 条自定义</span>
            </div>
          </div>
        </Card>

        <Card className="takeover-card">
          <div className="card-head">
            <div>
              <div className="eyebrow">接管方式</div>
              <h2>流量入口</h2>
            </div>
            <Badge tone={connected ? "success" : "neutral"} dot>
              {connected ? "接管中" : "未接管"}
            </Badge>
          </div>

          <div className="takeover-list">
            <div className={cn("takeover-row", settings.systemProxyEnabled && "is-active")}>
              <div className="takeover-icon">
                <Network size={19} />
              </div>
              <div className="takeover-copy">
                <div className="takeover-title">
                  系统代理
                  {busy === "system" && <span className="inline-busy">正在应用…</span>}
                </div>
                <div className="takeover-desc">
                  {isWindows
                    ? "写入当前用户的 Windows 代理设置，覆盖 HTTP、HTTPS 与 SOCKS。"
                    : "为启用的物理网络服务设置 HTTP、HTTPS 与 SOCKS 代理。"}
                </div>
              </div>
              <Switch
                checked={settings.systemProxyEnabled}
                onChange={(next) => void toggleTakeover("system", next)}
                disabled={
                  (!running && !settings.systemProxyEnabled) ||
                  busy === "power" ||
                  busy === "tun"
                }
                busy={busy === "system"}
                label="系统代理"
              />
            </div>
            <div className={cn("takeover-row", settings.tunEnabled && "is-active")}>
              <div className="takeover-icon">
                <Radio size={19} />
              </div>
              <div className="takeover-copy">
                <div className="takeover-title">
                  TUN 模式
                  <span className="beta-tag">虚拟网卡</span>
                  {busy === "tun" && <span className="inline-busy">正在切换…</span>}
                </div>
                <div className="takeover-desc">
                  {isWindows
                    ? "接管本机全部 TCP 与 UDP 流量。首次开启需通过 UAC 授权启动特权助手，同一次运行期间开关无需再次授权。"
                    : "接管本机全部 TCP 与 UDP 流量。首次开启需授权安装一次特权助手，之后开关无需输入密码。"}
                </div>
              </div>
              <Switch
                checked={settings.tunEnabled}
                onChange={(next) => void toggleTakeover("tun", next)}
                disabled={
                  busy === "power" || busy === "system"
                }
                busy={busy === "tun"}
                label="TUN 模式"
              />
            </div>
          </div>

          <div className="mode-block">
            <div className="mode-head">
              <div>
                <div className="takeover-title">分流模式</div>
                <div className="takeover-desc">切换后立即应用到内核。</div>
              </div>
              {busy === "mode" && <Spinner size={16} />}
            </div>
            <Segmented
              options={MODE_OPTIONS}
              value={settings.mode}
              onChange={(mode) => selectMode(mode)}
              ariaLabel="分流模式"
              className="mode-segmented"
            />
            <div className="mode-note">
              {settings.mode === "rule" && "国内站点直连，其余流量按规则交给代理。"}
              {settings.mode === "global" && "除本地与私有地址外，所有流量都走代理组。"}
              {settings.mode === "direct" && "所有流量绕过代理，只保留端口监听。"}
            </div>
          </div>
        </Card>

        <Card className="traffic-card">
          <div className="card-head">
            <div>
              <div className="eyebrow">实时流量</div>
              <h2>最近 60 秒</h2>
            </div>
            <div className="traffic-legend">
              <span className="legend-item">
                <i className="legend-dot down" /> 下行
              </span>
              <span className="legend-item">
                <i className="legend-dot up" /> 上行
              </span>
              <span className={cn("live-dot", trafficConnected && "is-live")}>
                {trafficConnected ? "实时" : "未连接"}
              </span>
            </div>
          </div>
          <div className="traffic-numbers">
            <div className="traffic-stat">
              <span className="traffic-stat-icon down">
                <ArrowDown size={18} />
              </span>
              <div>
                <div className="traffic-stat-label">下行</div>
                <div className="traffic-stat-value">{formatSpeed(trafficLatest?.down ?? 0)}</div>
              </div>
            </div>
            <div className="traffic-stat">
              <span className="traffic-stat-icon up">
                <ArrowUp size={18} />
              </span>
              <div>
                <div className="traffic-stat-label">上行</div>
                <div className="traffic-stat-value">{formatSpeed(trafficLatest?.up ?? 0)}</div>
              </div>
            </div>
            <div className="traffic-totals">
              <span>本次下行 <b>{formatBytes(trafficLatest?.downTotal ?? 0)}</b></span>
              <span>本次上行 <b>{formatBytes(trafficLatest?.upTotal ?? 0)}</b></span>
            </div>
          </div>
          <TrafficChart samples={trafficSamples} height={154} />
        </Card>

        <Card className="quota-card">
          <div className="card-head">
            <div>
              <div className="eyebrow">订阅额度</div>
              <h2>{activeSub?.name ?? "尚未添加订阅"}</h2>
            </div>
            <button type="button" className="text-link" onClick={() => setPage("subscriptions")}>
              管理 <ChevronRight size={15} />
            </button>
          </div>
          {activeSub ? (
            <>
              {quotaUnavailable ? (
                <div className="quota-unknown">
                  <div className="quota-big">{formatBytes((activeSub.upload ?? 0) + (activeSub.download ?? 0))}</div>
                  <div className="quota-unknown-note">订阅服务没有返回总额度，当前只显示已记录的用量。</div>
                </div>
              ) : (
                <>
                  <div className="quota-main">
                    <span className="quota-used">{formatBytes(quota?.used ?? 0)}</span>
                    <span className="quota-total">/ {formatBytes(quota?.total ?? 0)}</span>
                  </div>
                  <div className="quota-bar" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={quotaPercent}>
                    <span style={{ width: `${Math.max(2, quotaPercent)}%` }} />
                  </div>
                  <div className="quota-scale">
                    <span>已用 {quotaPercent}%</span>
                    <span>剩余 {formatBytes(Math.max(0, (quota?.total ?? 0) - (quota?.used ?? 0)))}</span>
                  </div>
                </>
              )}
              <div className="quota-meta">
                <div className="quota-meta-item">
                  <span className="quota-meta-label">有效期</span>
                  <span className="quota-meta-value">
                    {expiryDays === null
                      ? "长期有效"
                      : expiryDays <= 0
                        ? "已到期"
                        : `${expiryDays} 天后到期`}
                  </span>
                </div>
                <div className="quota-meta-item">
                  <span className="quota-meta-label">最近同步</span>
                  <span className="quota-meta-value">{formatTime(activeSub.updatedAt)}</span>
                </div>
                <div className="quota-meta-item">
                  <span className="quota-meta-label">节点</span>
                  <span className="quota-meta-value">{activeSub.nodeCount ?? nodes.length ?? 0} 个</span>
                </div>
              </div>
              <div className="quota-foot">
                <Clock size={14} />
                <span>
                  {activeSub.autoUpdate
                    ? `每 ${formatInterval(activeSub.updateIntervalMin ?? settings.subscriptionIntervalMin)}自动更新订阅`
                    : "已关闭自动更新"}
                </span>
              </div>
            </>
          ) : (
            <EmptyState
              compact
              icon={ShieldCheck}
              title="还没有订阅"
              description="添加订阅链接后，节点与用量会显示在这里。"
              action={
                <Button variant="primary" size="sm" onClick={() => setPage("subscriptions")}>
                  添加订阅
                </Button>
              }
            />
          )}
        </Card>

        <Card className="node-spotlight">
          <div className="card-head">
            <div>
              <div className="eyebrow">当前节点</div>
              <h2>出口线路</h2>
            </div>
            <button type="button" className="text-link" onClick={() => setPage("nodes")}>
              全部节点 <ChevronRight size={15} />
            </button>
          </div>
          {exitNode ? (
            <>
              <div className="spotlight-main">
                <div className="spotlight-avatar">
                  <span className="spotlight-ring" />
                  <Activity size={22} />
                </div>
                <div className="spotlight-copy">
                  <div className="spotlight-name">{exitLabel}</div>
                  <div className="spotlight-tags">
                    {selectedNode ? (
                      <>
                        <Badge tone="outline">{protocolLabel(selectedNode.protocol)}</Badge>
                        <span className="spotlight-source">{selectedNode.sourceName}</span>
                      </>
                    ) : (
                      <span className="spotlight-source">{modeLabel(settings.mode)}</span>
                    )}
                  </div>
                </div>
                <div className={cn("latency-badge", `tone-${delayTone(selectedNode?.delay ?? null)}`)}>
                  {selectedNode?.delay ? `${selectedNode.delay} ms` : "—"}
                </div>
              </div>
              <div className="spotlight-divider" />
              <div className="quick-node-head">
                <span>低延迟备选</span>
                <span>点击切换</span>
              </div>
              <div className="quick-node-list">
                {quickNodes.length === 0 ? (
                  <div className="quick-node-empty">
                    {running ? "暂无可切换的备选节点。" : "内核运行后可切换节点。"}
                  </div>
                ) : (
                  quickNodes.map((node) => (
                    <button
                      type="button"
                      key={node.name}
                      className="quick-node"
                      onClick={() => void selectQuickNode(node.name)}
                      disabled={busy !== null}
                    >
                      <span className="quick-node-name">{node.displayName}</span>
                      <span className="quick-node-type">{protocolLabel(node.protocol)}</span>
                      <span className={cn("quick-node-delay", `tone-${delayTone(node.delay)}`)}>
                        {node.delay} ms
                      </span>
                      <ChevronRight size={14} />
                    </button>
                  ))
                )}
              </div>
            </>
          ) : (
            <EmptyState
              compact
              icon={Waypoints}
              title={running ? "正在加载节点" : "节点暂不可用"}
              description={enabledCount === 0 ? "先添加并启用一条订阅。" : "内核运行后会自动读取订阅节点。"}
              action={
                enabledCount === 0 ? (
                  <Button variant="primary" size="sm" onClick={() => setPage("subscriptions")}>
                    添加订阅
                  </Button>
                ) : undefined
              }
            />
          )}
        </Card>

        <Card className="connections-preview">
          <div className="card-head">
            <div>
              <div className="eyebrow">活动连接</div>
              <h2>{activeConnections.length > 0 ? `${activeConnections.length} 条连接正在经过内核` : "当前没有活动连接"}</h2>
            </div>
            <button type="button" className="text-link" onClick={() => setPage("connections")}>
              查看全部 <ChevronRight size={15} />
            </button>
          </div>
          {activeConnections.length === 0 ? (
            <EmptyState
              compact
              icon={Cable}
              title={running ? "还没有活动连接" : "内核运行后显示活动连接"}
              description="打开应用或刷新网页，连接会实时出现在这里。"
            />
          ) : (
            <div className="conn-preview-list">
              {activeConnections.slice(0, 4).map((connection) => {
                const name =
                  connection.metadata.sniffHost ||
                  connection.metadata.host ||
                  connection.metadata.destinationIP ||
                  "未知目标";
                const process =
                  connection.metadata.process ||
                  connection.metadata.processPath?.split("/").pop() ||
                  "系统进程";
                const chain = connection.chains.join(" → ");
                return (
                  <div className="conn-preview-row" key={connection.id}>
                    <div className="conn-avatar">{process.slice(0, 1).toUpperCase()}</div>
                    <div className="conn-main">
                      <div className="conn-host">{name}</div>
                      <div className="conn-meta">
                        <span>{process}</span>
                        <span className="conn-meta-dot" />
                        <span className="conn-chain">{chain}</span>
                      </div>
                    </div>
                    <div className="conn-volume">
                      <span className="down">↓ {formatBytes(connection.download)}</span>
                      <span className="up">↑ {formatBytes(connection.upload)}</span>
                    </div>
                    <ChevronRight size={15} className="conn-chevron" />
                  </div>
                );
              })}
            </div>
          )}
        </Card>
      </div>
    </div>
  );
}
