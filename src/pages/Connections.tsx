import { useMemo, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  Cable,
  Cpu,
  Search,
  Trash2,
  TriangleAlert,
  X,
} from "lucide-react";
import { clashApi } from "../lib/clash";
import type { ClashConnection } from "../lib/types";
import { useConnections } from "../lib/useConnections";
import {
  cn,
  errorMessage,
  formatBytes,
  formatDuration,
  formatNumber,
} from "../lib/utils";
import { useApp } from "../state/AppContext";
import {
  Badge,
  Button,
  Card,
  EmptyState,
  Input,
  Modal,
  PageHeader,
  Select,
  Spinner,
} from "../components/ui";

function connectionHost(connection: ClashConnection): string {
  return (
    connection.metadata.sniffHost ||
    connection.metadata.host ||
    connection.metadata.destinationIP ||
    "未知目标"
  );
}

function destinationLabel(connection: ClashConnection): string {
  const ip = connection.metadata.destinationIP;
  const port = connection.metadata.destinationPort;
  if (!ip) return port ? `端口 ${port}` : "";
  return port ? `${ip}:${port}` : ip;
}

function processName(connection: ClashConnection): string {
  return (
    connection.metadata.process ||
    connection.metadata.processPath?.split("/").pop() ||
    "系统进程"
  );
}

function connectionAge(start: string): number {
  const started = new Date(start).getTime();
  if (!Number.isFinite(started)) return 0;
  return Math.max(0, (Date.now() - started) / 1000);
}

export function ConnectionsPage() {
  const { running, core, notify } = useApp();
  const { snapshot, connected } = useConnections(running, 1200);
  const [query, setQuery] = useState("");
  const [network, setNetwork] = useState("all");
  const [route, setRoute] = useState("all");
  const [closingId, setClosingId] = useState<string | null>(null);
  const [confirmAll, setConfirmAll] = useState(false);
  const [closingAll, setClosingAll] = useState(false);

  const allConnections = snapshot?.connections ?? [];

  const visibleConnections = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return allConnections.filter((connection) => {
      if (network !== "all" && (connection.metadata.network ?? "tcp") !== network) return false;
      if (route === "proxy" && connection.chains[0] === "DIRECT") return false;
      if (route === "direct" && connection.chains[0] !== "DIRECT") return false;
      if (!needle) return true;
      const haystack = [
        connectionHost(connection),
        connection.metadata.destinationIP ?? "",
        connection.metadata.destinationPort ?? "",
        processName(connection),
        connection.chains.join(" "),
        connection.rule,
        connection.rulePayload ?? "",
      ]
        .join(" ")
        .toLowerCase();
      return haystack.includes(needle);
    });
  }, [allConnections, query, network, route]);

  const closeConnection = async (connection: ClashConnection) => {
    setClosingId(connection.id);
    try {
      await clashApi.closeConnection(connection.id);
      notify({ tone: "success", title: "连接已关闭", detail: connectionHost(connection) });
    } catch (error) {
      notify({ tone: "error", title: "关闭连接失败", detail: errorMessage(error) });
    } finally {
      setClosingId((current) => (current === connection.id ? null : current));
    }
  };

  const closeAll = async () => {
    setClosingAll(true);
    try {
      await clashApi.closeAllConnections();
      setConfirmAll(false);
      notify({ tone: "success", title: "已关闭全部活动连接" });
    } catch (error) {
      notify({ tone: "error", title: "关闭全部连接失败", detail: errorMessage(error) });
    } finally {
      setClosingAll(false);
    }
  };

  return (
    <div className="page connections-page">
      <PageHeader
        kicker="实时观测"
        title="连接"
        subtitle="查看当前经过内核的每一条连接，并按需结束它们。"
        actions={
          <Button
            variant="danger"
            icon={Trash2}
            disabled={!running || allConnections.length === 0}
            onClick={() => setConfirmAll(true)}
          >
            关闭全部
          </Button>
        }
      />

      {!running && core.status !== "starting" && (
        <div className="banner banner-warning">
          <div className="banner-icon">
            <TriangleAlert size={18} />
          </div>
          <div className="banner-copy">
            <div className="banner-title">代理内核没有运行</div>
            <div className="banner-detail">{core.message ?? "启动内核后，活动连接会实时显示在这里。"}</div>
          </div>
        </div>
      )}

      <div className="stats-row">
        <div className="stat-tile">
          <span className="stat-tile-icon is-green">
            <Cable size={18} />
          </span>
          <div>
            <div className="stat-tile-label">活动连接</div>
            <div className="stat-tile-value">{allConnections.length}</div>
          </div>
          <span className={cn("live-dot stat-live", connected && running && "is-live")}>
            {connected && running ? "实时" : "离线"}
          </span>
        </div>
        <div className="stat-tile">
          <span className="stat-tile-icon is-blue">
            <ArrowDown size={18} />
          </span>
          <div>
            <div className="stat-tile-label">本次下行</div>
            <div className="stat-tile-value">{formatBytes(snapshot?.downloadTotal ?? 0)}</div>
          </div>
        </div>
        <div className="stat-tile">
          <span className="stat-tile-icon is-amber">
            <ArrowUp size={18} />
          </span>
          <div>
            <div className="stat-tile-label">本次上行</div>
            <div className="stat-tile-value">{formatBytes(snapshot?.uploadTotal ?? 0)}</div>
          </div>
        </div>
        <div className="stat-tile">
          <span className="stat-tile-icon is-violet">
            <Cpu size={18} />
          </span>
          <div>
            <div className="stat-tile-label">内核内存</div>
            <div className="stat-tile-value">
              {snapshot?.memory ? formatBytes(snapshot.memory) : "—"}
            </div>
          </div>
        </div>
      </div>

      <Card className="connections-card">
        <div className="connections-toolbar">
          <div className="search-box">
            <Search size={16} aria-hidden="true" />
            <Input
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder="搜索主机、进程、规则或链路"
              aria-label="搜索连接"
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
          <div className="connections-filters">
            <Select
              value={network}
              onChange={(event) => setNetwork(event.target.value)}
              aria-label="网络类型"
            >
              <option value="all">全部网络</option>
              <option value="tcp">TCP</option>
              <option value="udp">UDP</option>
            </Select>
            <Select
              value={route}
              onChange={(event) => setRoute(event.target.value)}
              aria-label="线路筛选"
            >
              <option value="all">全部去向</option>
              <option value="proxy">经过代理</option>
              <option value="direct">直接连接</option>
            </Select>
          </div>
        </div>

        <div className="connections-head">
          <span>目标</span>
          <span>规则与网络</span>
          <span>流量</span>
          <span />
        </div>

        {allConnections.length === 0 ? (
          <EmptyState
            icon={Cable}
            title={running ? "还没有活动连接" : "代理内核没有运行"}
            description={
              running
                ? "打开浏览器或应用访问网络，新的连接会实时出现在这里。"
                : "启动内核并接管流量后，连接列表会开始更新。"
            }
          />
        ) : visibleConnections.length === 0 ? (
          <EmptyState
            icon={Search}
            title="没有匹配的连接"
            description="换一个关键词，或调整筛选条件。"
            action={
              <Button
                variant="secondary"
                onClick={() => {
                  setQuery("");
                  setNetwork("all");
                  setRoute("all");
                }}
              >
                清除筛选
              </Button>
            }
          />
        ) : (
          <div className="connections-rows">
            {visibleConnections.map((connection) => {
              const host = connectionHost(connection);
              const networkType = (connection.metadata.network ?? "tcp").toUpperCase();
              const direct = connection.chains[0] === "DIRECT";
              const age = connectionAge(connection.start);
              return (
                <div className="connection-row" key={connection.id}>
                  <div className="connection-target">
                    <div className="conn-avatar">{processName(connection).slice(0, 1).toUpperCase()}</div>
                    <div className="connection-target-copy">
                      <div className="connection-host">
                        <span>{host}</span>
                        <span className="connection-dest">{destinationLabel(connection)}</span>
                      </div>
                      <div className="connection-sub">
                        <span>{processName(connection)}</span>
                        <span className="conn-meta-dot" />
                        <span className="connection-chain" title={connection.chains.join(" → ")}>
                          {connection.chains.join(" → ")}
                        </span>
                      </div>
                    </div>
                  </div>
                  <div className="connection-rule">
                    <div className="connection-rule-top">
                      <Badge tone={direct ? "neutral" : "success"}>{direct ? "直连" : "代理"}</Badge>
                      <Badge tone="outline">{networkType}</Badge>
                    </div>
                    <div className="connection-rule-text">
                      {connection.rule}
                      {connection.rulePayload ? `(${connection.rulePayload})` : ""}
                    </div>
                  </div>
                  <div className="connection-traffic">
                    <div className="connection-traffic-line">
                      <span className="down">↓ {formatBytes(connection.download)}</span>
                      <span className="up">↑ {formatBytes(connection.upload)}</span>
                    </div>
                    <div className="connection-age">{formatDuration(age)}</div>
                  </div>
                  <button
                    type="button"
                    className="icon-btn connection-close"
                    onClick={() => void closeConnection(connection)}
                    disabled={closingId === connection.id}
                    aria-label={`关闭 ${host} 的连接`}
                    title="关闭连接"
                  >
                    {closingId === connection.id ? <Spinner size={15} /> : <X size={16} />}
                  </button>
                </div>
              );
            })}
          </div>
        )}

        <div className="connections-foot">
          <span>
            显示 {visibleConnections.length} / {formatNumber(allConnections.length)} 条连接
          </span>
          <span>{running ? "数据来自内核控制接口" : "等待内核启动"}</span>
        </div>
      </Card>

      <Modal
        open={confirmAll}
        onClose={() => {
          if (!closingAll) setConfirmAll(false);
        }}
        title="关闭全部连接"
        description="当前所有经过内核的连接都会被立即中断。"
        closeOnBackdrop={!closingAll}
        footer={
          <>
            <Button variant="secondary" onClick={() => setConfirmAll(false)} disabled={closingAll}>
              取消
            </Button>
            <Button variant="danger" icon={Trash2} loading={closingAll} onClick={() => void closeAll()}>
              关闭 {allConnections.length} 条连接
            </Button>
          </>
        }
      >
        <p className="modal-plain-text">
          正在传输的数据会中断。网页通常会自动重连，下载或上传任务可能需要手动重新开始。
        </p>
      </Modal>
    </div>
  );
}
