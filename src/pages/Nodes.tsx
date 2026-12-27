import { useMemo, useState } from "react";
import {
  Check,
  ChevronRight,
  Gauge,
  Hand,
  Layers,
  RefreshCw,
  Search,
  ShieldCheck,
  Waypoints,
  X,
  Zap,
} from "lucide-react";
import { appCommands } from "../lib/bridge";
import { clashApi } from "../lib/clash";
import type { NodeItem } from "../lib/types";
import { useTask } from "../lib/useTask";
import {
  cn,
  delayTone,
  formatRelativeTime,
  protocolLabel,
  splitNodeName,
} from "../lib/utils";
import { useApp } from "../state/AppContext";
import {
  Badge,
  Button,
  Card,
  EmptyState,
  Input,
  PageHeader,
  Select,
  Spinner,
} from "../components/ui";

type GroupChoice = "Manual" | "Auto" | "Fallback" | "Balance";
type SortKey = "default" | "latency" | "name";

const GROUP_CARDS: Array<{
  id: GroupChoice;
  label: string;
  description: string;
  icon: typeof Hand;
  clashName?: string;
}> = [
  {
    id: "Manual",
    label: "手动选择",
    description: "从节点列表中指定出口。",
    icon: Hand,
  },
  {
    id: "Auto",
    label: "自动优选",
    description: "选择当前延迟最低的节点。",
    icon: Zap,
    clashName: "Auto",
  },
  {
    id: "Fallback",
    label: "故障转移",
    description: "优先使用顺序靠前的可用节点。",
    icon: ShieldCheck,
    clashName: "Fallback",
  },
  {
    id: "Balance",
    label: "负载均衡",
    description: "按一致性哈希分散连接。",
    icon: Layers,
    clashName: "Balance",
  },
];

function SignalBars({ delay }: { delay: number | null }) {
  const tone = delayTone(delay);
  const active =
    tone === "fast" ? 4 : tone === "good" ? 3 : tone === "fair" ? 2 : tone === "slow" ? 1 : 0;
  return (
    <span className={cn("signal-bars", `tone-${tone}`)} aria-hidden="true">
      {[1, 2, 3, 4].map((bar) => (
        <i key={bar} className={cn(bar <= active && "is-on")} />
      ))}
    </span>
  );
}

export function NodesPage() {
  const {
    settings,
    subscriptions,
    core,
    running,
    proxies,
    nodes,
    exitNode,
    clashError,
    refreshClash,
    setPage,
    notify,
  } = useApp();
  const { busy, run } = useTask();
  const [query, setQuery] = useState("");
  const [typeFilter, setTypeFilter] = useState("all");
  const [sort, setSort] = useState<SortKey>("default");

  const enabledSubs = subscriptions.filter((sub) => sub.enabled);
  const proxyNow = proxies.Proxy?.now ?? "";
  const autoGroups = ["Auto", "Fallback", "Balance"];
  const activeGroup: GroupChoice = (autoGroups.includes(proxyNow) ? proxyNow : "Manual") as GroupChoice;
  const groupCurrent = activeGroup === "Manual" ? proxyNow : (proxies[activeGroup]?.now ?? "");

  const protocolTypes = useMemo(() => {
    const seen = new Map<string, string>();
    for (const node of nodes) seen.set(node.protocol, protocolLabel(node.protocol));
    return Array.from(seen.entries()).map(([value, label]) => ({ value, label }));
  }, [nodes]);

  const visibleNodes = useMemo(() => {
    const needle = query.trim().toLowerCase();
    const filtered = nodes.filter((node) => {
      if (typeFilter !== "all" && node.protocol !== typeFilter) return false;
      if (!needle) return true;
      return (
        node.name.toLowerCase().includes(needle) ||
        node.displayName.toLowerCase().includes(needle) ||
        node.protocolLabel.toLowerCase().includes(needle) ||
        node.sourceName.toLowerCase().includes(needle)
      );
    });
    if (sort === "latency") filtered.sort((a, b) => (a.delay ?? 99999) - (b.delay ?? 99999));
    if (sort === "name") filtered.sort((a, b) => a.displayName.localeCompare(b.displayName, "zh-CN"));
    return filtered;
  }, [nodes, query, typeFilter, sort]);

  const aliveCount = nodes.filter((node) => node.alive).length;
  const lastSync = subscriptions
    .map((sub) => sub.updatedAt ?? 0)
    .reduce((max, value) => Math.max(max, value), 0);

  const restart = () =>
    run("restart", () => appCommands.restartCore(), {
      success: "代理内核已重新启动",
      errorTitle: "重新启动失败",
    });

  const chooseGroup = async (group: GroupChoice) => {
    if (!running || busy || group === activeGroup) return;
    let target: string | undefined;
    if (group === "Manual") {
      target =
        exitNode && !autoGroups.includes(exitNode) && exitNode !== "DIRECT" && exitNode !== "REJECT"
          ? exitNode
          : groupCurrent || nodes.find((node) => node.alive)?.name;
    } else {
      target = GROUP_CARDS.find((card) => card.id === group)?.clashName;
    }
    if (!target) return;
    await run(
      "group",
      async () => {
        await clashApi.selectProxy("Proxy", target);
        await refreshClash();
      },
      { errorTitle: "切换选择方式失败" },
    );
  };

  const selectNode = async (node: NodeItem) => {
    if (!running || busy || proxyNow === node.name) return;
    await run(
      "select",
      async () => {
        await clashApi.selectProxy("Proxy", node.name);
        await refreshClash();
      },
      { success: "节点已切换", errorTitle: "切换节点失败" },
    );
  };

  const testAll = async () => {
    if (enabledSubs.length === 0) {
      notify({ tone: "info", title: "没有启用中的订阅", detail: "启用订阅后才能批量测速。" });
      return;
    }
    await run(
      "test",
      async () => {
        await Promise.all(
          enabledSubs.map((sub) => clashApi.testProvider(sub.id, settings.testUrl, 5000)),
        );
        await refreshClash();
      },
      { success: "测速完成", errorTitle: "批量测速失败" },
    );
  };

  return (
    <div className="page nodes-page">
      <PageHeader
        kicker="代理线路"
        title="节点"
        subtitle={
          enabledSubs.length > 0
            ? `${nodes.length} 个节点，${aliveCount} 个可用。最近同步于 ${formatRelativeTime(lastSync)}。`
            : "启用订阅后，节点会从代理内核读取。"
        }
        actions={
          <>
            <Button
              variant="secondary"
              icon={RefreshCw}
              loading={busy === "refresh"}
              disabled={!running}
              onClick={() => void run("refresh", () => refreshClash(), { silentSuccess: true })}
            >
              刷新
            </Button>
            <Button
              variant="primary"
              icon={Gauge}
              loading={busy === "test"}
              disabled={!running || nodes.length === 0}
              onClick={() => void testAll()}
            >
              全部测速
            </Button>
          </>
        }
      />

      {(core.status === "error" || clashError) && (
        <div className="banner banner-danger">
          <div className="banner-copy">
            <div className="banner-title">节点状态暂时不可用</div>
            <div className="banner-detail">{clashError ?? core.message ?? "代理内核没有运行。"}</div>
          </div>
          <Button
            variant="secondary"
            size="sm"
            icon={RefreshCw}
            loading={busy === "restart"}
            onClick={() => void restart()}
          >
            重试
          </Button>
        </div>
      )}

      <section className="group-cards" aria-label="策略组">
        {GROUP_CARDS.map((card) => {
          const Icon = card.icon;
          const active = activeGroup === card.id;
          const groupNow = card.clashName ? proxies[card.clashName]?.now : "";
          const currentName =
            card.id === "Manual"
              ? active && proxyNow
                ? splitNodeName(proxyNow).name
                : "由你选择"
              : groupNow
                ? splitNodeName(groupNow).name
                : "等待节点";
          return (
            <button
              key={card.id}
              type="button"
              className={cn("group-card", active && "is-active")}
              onClick={() => void chooseGroup(card.id)}
              disabled={!running || busy === "group"}
              aria-pressed={active}
            >
              <span className="group-card-icon">
                <Icon size={19} />
              </span>
              <span className="group-card-body">
                <span className="group-card-top">
                  <span className="group-card-title">{card.label}</span>
                  {active &&
                    (busy === "group" ? (
                      <Spinner size={13} />
                    ) : (
                      <span className="group-check">
                        <Check size={13} />
                      </span>
                    ))}
                </span>
                <span className="group-card-desc">{card.description}</span>
                <span className="group-card-now">
                  当前 <b>{currentName}</b>
                </span>
              </span>
            </button>
          );
        })}
      </section>

      <Card className="node-list-card">
        <div className="node-toolbar">
          <div className="search-box">
            <Search size={16} aria-hidden="true" />
            <Input
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder="搜索节点、协议或来源"
              aria-label="搜索节点"
            />
            {query && (
              <button
                type="button"
                className="search-clear"
                onClick={() => setQuery("")}
                aria-label="清空搜索"
              >
                <X size={14} />
              </button>
            )}
          </div>
          <div className="node-filters" role="group" aria-label="协议筛选">
            <button
              type="button"
              className={cn("filter-chip", typeFilter === "all" && "is-active")}
              onClick={() => setTypeFilter("all")}
            >
              全部
            </button>
            {protocolTypes.map((type) => (
              <button
                key={type.value}
                type="button"
                className={cn("filter-chip", typeFilter === type.value && "is-active")}
                onClick={() => setTypeFilter(type.value)}
              >
                {type.label}
              </button>
            ))}
          </div>
          <div className="node-sort">
            <Select
              value={sort}
              onChange={(event) => setSort(event.target.value as SortKey)}
              aria-label="节点排序"
            >
              <option value="default">默认排序</option>
              <option value="latency">延迟从低到高</option>
              <option value="name">按名称排序</option>
            </Select>
          </div>
        </div>

        <div className="node-list-head">
          <span>节点</span>
          <span>延迟</span>
          <span />
        </div>

        {!running && core.status !== "starting" ? (
          <EmptyState
            icon={Waypoints}
            title="代理内核没有运行"
            description={core.message ?? "启动内核后即可读取订阅节点并测速。"}
            action={
              <Button variant="primary" icon={RefreshCw} loading={busy === "restart"} onClick={() => void restart()}>
                启动内核
              </Button>
            }
          />
        ) : enabledSubs.length === 0 ? (
          <EmptyState
            icon={Waypoints}
            title="还没有启用中的订阅"
            description="添加一条订阅，或启用已有订阅，节点就会出现在这里。"
            action={
              <Button variant="primary" onClick={() => setPage("subscriptions")}>
                管理订阅
              </Button>
            }
          />
        ) : !running ? (
          <div className="node-loading">
            <Spinner size={22} />
            <span>代理内核正在启动，节点稍后出现…</span>
          </div>
        ) : nodes.length === 0 ? (
          <div className="node-loading">
            <Spinner size={22} />
            <span>正在从订阅服务器读取节点…</span>
          </div>
        ) : visibleNodes.length === 0 ? (
          <EmptyState
            icon={Search}
            title="没有匹配的节点"
            description="换一个关键词，或清除筛选条件。"
            action={
              <Button
                variant="secondary"
                onClick={() => {
                  setQuery("");
                  setTypeFilter("all");
                }}
              >
                清除筛选
              </Button>
            }
          />
        ) : (
          <div className="node-rows">
            {visibleNodes.map((node) => {
              const isExit = node.name === exitNode;
              const isManual = activeGroup === "Manual" && node.name === proxyNow;
              const tone = delayTone(node.delay);
              return (
                <button
                  type="button"
                  key={node.name}
                  className={cn(
                    "node-row",
                    isExit && "is-exit",
                    isManual && "is-selected",
                    !node.alive && "is-dead",
                  )}
                  onClick={() => void selectNode(node)}
                  disabled={busy === "select" || busy === "group"}
                  aria-pressed={isManual}
                >
                  <span className="node-identity">
                    <span className={cn("node-radio", isExit && "is-on", isManual && "is-manual")}>
                      {isExit && (busy === "select" ? <Spinner size={11} /> : <Check size={13} />)}
                    </span>
                    <span className="node-text">
                      <span className="node-name-line">
                        <span className="node-name">{node.displayName}</span>
                        {isExit && <Badge tone="success">当前出口</Badge>}
                        {!node.alive && <Badge tone="danger">不可用</Badge>}
                      </span>
                      <span className="node-meta-line">
                        <span className="node-source">{node.sourceName}</span>
                        <span className="node-dot" />
                        <span className="node-protocol">{protocolLabel(node.protocol)}</span>
                        {isManual && <span className="node-manual-note">手动选择</span>}
                      </span>
                    </span>
                  </span>
                  <span className={cn("node-latency", `tone-${tone}`)}>
                    <SignalBars delay={node.delay} />
                    <span className="node-latency-value">
                      {node.alive && node.delay !== null ? `${node.delay} ms` : "不可用"}
                    </span>
                  </span>
                  <span className="node-chevron">
                    <ChevronRight size={17} />
                  </span>
                </button>
              );
            })}
          </div>
        )}

        <div className="node-list-foot">
          <span>
            {enabledSubs.length > 0
              ? `${enabledSubs.length} 条已启用订阅 · ${nodes.length} 个节点`
              : "节点由已启用的订阅提供"}
          </span>
          <span>延迟来自最近一次内核测速</span>
        </div>
      </Card>
    </div>
  );
}
