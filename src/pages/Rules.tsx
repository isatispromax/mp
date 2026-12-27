import { useEffect, useMemo, useState } from "react";
import {
  ArrowRight,
  Check,
  Database,
  GitBranch,
  Globe,
  Pencil,
  RefreshCw,
  Search,
  TriangleAlert,
  X,
} from "lucide-react";
import { appCommands } from "../lib/bridge";
import { clashApi } from "../lib/clash";
import type { ClashRule, ProxyMode } from "../lib/types";
import { useTask } from "../lib/useTask";
import { cn, errorMessage, modeLabel } from "../lib/utils";
import { useApp } from "../state/AppContext";
import {
  Badge,
  Button,
  Card,
  EmptyState,
  Modal,
  PageHeader,
  Spinner,
  Textarea,
} from "../components/ui";

const MODE_CARDS: Array<{
  id: ProxyMode;
  label: string;
  title: string;
  description: string;
  icon: typeof GitBranch;
  note: string;
}> = [
  {
    id: "rule",
    label: "规则",
    title: "规则分流",
    description: "私有地址与国内站点直连，其余流量按规则交给代理。",
    icon: GitBranch,
    note: "推荐 · 日常使用",
  },
  {
    id: "global",
    label: "全局",
    title: "全局代理",
    description: "除本地与私有地址外，所有流量统一经过代理组出口。",
    icon: Globe,
    note: "需要固定出口时使用",
  },
  {
    id: "direct",
    label: "直连",
    title: "全部直连",
    description: "所有流量直接连接，不经过代理节点，适合排查问题。",
    icon: ArrowRight,
    note: "跳过代理",
  },
];

const RULE_TYPE_LABELS: Record<string, string> = {
  DomainSuffix: "域名后缀",
  Domain: "域名",
  DomainKeyword: "域名关键字",
  DomainRegex: "域名正则",
  IPCIDR: "IP 网段",
  GeoIP: "GeoIP",
  GeoSite: "GeoSite",
  Geosite: "GeoSite",
  ProcessName: "进程名",
  RuleSet: "规则集",
  Match: "兜底规则",
  Network: "网络类型",
  DstPort: "目标端口",
  SrcIPCIDR: "来源 IP",
};

function ruleTypeLabel(type: string): string {
  return RULE_TYPE_LABELS[type] ?? type;
}

function targetTone(proxy: string): "neutral" | "danger" | "success" | "info" {
  if (proxy === "REJECT" || proxy === "REJECT-DROP") return "danger";
  if (proxy === "DIRECT") return "neutral";
  if (["Proxy", "Auto", "Fallback", "Balance"].includes(proxy)) return "success";
  return "info";
}

function ruleDetail(rule: ClashRule): string {
  if (rule.type === "Match") return "未命中以上规则的全部流量";
  return rule.payload || "—";
}

export function RulesPage() {
  const { settings, core, running, clashError, refreshClash, notify, applyBootstrap } = useApp();
  const { busy, run } = useTask();
  const [rules, setRules] = useState<ClashRule[]>([]);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [editorOpen, setEditorOpen] = useState(false);
  const [draft, setDraft] = useState("");
  const [editorError, setEditorError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const loadRules = async (quiet = false) => {
    if (!running) {
      setRules([]);
      return;
    }
    if (!quiet) setLoading(true);
    try {
      setRules(await clashApi.getRules());
    } catch (error) {
      if (!quiet) notify({ tone: "error", title: "读取规则失败", detail: errorMessage(error) });
    } finally {
      if (!quiet) setLoading(false);
    }
  };

  useEffect(() => {
    void loadRules();
    if (!running) return;
    const interval = window.setInterval(() => void loadRules(true), 6000);
    return () => window.clearInterval(interval);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [running, core.version]);

  const customCount = settings.customRules.length;
  const privateRuleCount = 10;
  const visibleRules = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return rules;
    return rules.filter((rule) => {
      const haystack = [
        rule.type,
        ruleTypeLabel(rule.type),
        rule.payload ?? "",
        rule.proxy,
      ]
        .join(" ")
        .toLowerCase();
      return haystack.includes(needle);
    });
  }, [rules, query]);

  const customRuleIndexes = useMemo(() => {
    const set = new Set<number>();
    for (let index = privateRuleCount; index < privateRuleCount + customCount; index += 1) {
      set.add(index);
    }
    return set;
  }, [customCount]);

  const changeMode = async (mode: ProxyMode) => {
    if (mode === settings.mode || busy === "mode") return;
    await run("mode", () => appCommands.setMode(mode), {
      success: `已切换到${modeLabel(mode)}`,
      errorTitle: "切换模式失败",
      onSuccess: () => {
        void refreshClash();
        window.setTimeout(() => void loadRules(true), 300);
      },
    });
  };

  const openEditor = () => {
    setDraft(settings.customRules.join("\n"));
    setEditorError(null);
    setEditorOpen(true);
  };

  const closeEditor = () => {
    if (saving) return;
    setEditorOpen(false);
    setEditorError(null);
  };

  const saveEditor = async () => {
    const lines = draft.split(/\r?\n/);
    for (const rawLine of lines) {
      const line = rawLine.trim();
      if (!line || line.startsWith("#")) continue;
      if (line.toUpperCase().startsWith("MATCH,")) {
        setEditorError("自定义规则不能包含 MATCH。最终兜底规则由应用根据订阅状态自动维护。");
        return;
      }
      if (!line.includes(",")) {
        setEditorError(`第 ${lines.indexOf(rawLine) + 1} 行格式无效：规则需要以英文逗号分隔。`);
        return;
      }
    }
    setSaving(true);
    setEditorError(null);
    try {
      const result = await appCommands.saveRules(lines);
      applyBootstrap(result);
      setEditorOpen(false);
      notify({ tone: "success", title: "自定义规则已保存并应用" });
      window.setTimeout(() => {
        void refreshClash();
        void loadRules(true);
      }, 1800);
    } catch (error) {
      setEditorError(errorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  const draftCount = draft
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line && !line.startsWith("#")).length;

  return (
    <div className="page rules-page">
      <PageHeader
        kicker="分流策略"
        title="规则"
        subtitle="选择分流方式，管理分流规则与自定义条目。"
        actions={
          <>
            <Button
              variant="secondary"
              icon={Database}
              loading={busy === "geo"}
              disabled={!running}
              onClick={() =>
                void run("geo", () => appCommands.updateGeo(), {
                  success: "GeoIP 与 GeoSite 数据已更新",
                  errorTitle: "更新地理数据库失败",
                })
              }
            >
              更新 Geo 数据
            </Button>
            <Button variant="primary" icon={Pencil} onClick={openEditor} disabled={!running}>
              编辑自定义规则
            </Button>
          </>
        }
      />

      {!running && core.status !== "starting" && (
        <div className="banner banner-warning">
          <div className="banner-icon">
            <TriangleAlert size={18} />
          </div>
          <div className="banner-copy">
            <div className="banner-title">代理内核没有运行，规则暂时不可读取</div>
            <div className="banner-detail">{core.message ?? "启动内核后可查看生效中的规则。"}</div>
          </div>
        </div>
      )}
      {clashError && running && (
        <div className="banner banner-warning">
          <div className="banner-copy">
            <div className="banner-title">读取规则时遇到问题</div>
            <div className="banner-detail">{clashError}</div>
          </div>
          <Button variant="ghost" size="sm" icon={RefreshCw} onClick={() => void loadRules()}>
            重试
          </Button>
        </div>
      )}

      <section className="mode-cards" aria-label="代理模式">
        {MODE_CARDS.map((card) => {
          const Icon = card.icon;
          const active = settings.mode === card.id;
          return (
            <button
              key={card.id}
              type="button"
              className={cn("mode-card", active && "is-active")}
              onClick={() => void changeMode(card.id)}
              disabled={busy === "mode" || !running}
              aria-pressed={active}
            >
              <span className="mode-card-top">
                <span className="mode-card-icon">
                  <Icon size={20} />
                </span>
                <span className="mode-card-note">{card.note}</span>
                {active && (
                  <span className="mode-card-check">
                    {busy === "mode" ? <Spinner size={13} /> : <Check size={14} />}
                  </span>
                )}
              </span>
              <span className="mode-card-title">{card.title}</span>
              <span className="mode-card-desc">{card.description}</span>
              <span className="mode-card-label">{card.label}模式</span>
            </button>
          );
        })}
      </section>

      {settings.mode !== "rule" && (
        <div className="banner banner-info">
          <div className="banner-copy">
            <div className="banner-title">当前是{modeLabel(settings.mode)}，规则列表暂不参与分流</div>
            <div className="banner-detail">切回规则模式后，下面的规则才会生效。自定义规则会被保留。</div>
          </div>
          <Button
            variant="secondary"
            size="sm"
            onClick={() => void changeMode("rule")}
            disabled={busy === "mode" || !running}
          >
            切回规则模式
          </Button>
        </div>
      )}

      <Card className="rule-list-card">
        <div className="rule-list-head">
          <div>
            <div className="eyebrow">生效顺序</div>
            <h2>规则列表</h2>
          </div>
          <div className="rule-list-tools">
            <div className="search-box">
              <Search size={16} aria-hidden="true" />
              <input
                className="input"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder="搜索类型、域名或目标"
                aria-label="搜索规则"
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
            <Button
              variant="ghost"
              size="sm"
              icon={RefreshCw}
              loading={loading}
              onClick={() => void loadRules()}
              aria-label="刷新规则"
            />
          </div>
        </div>

        <div className="rule-summary">
          <span>私有与本地规则优先</span>
          <span className="rule-summary-arrow">→</span>
          <span className="is-custom">自定义 {customCount} 条</span>
          <span className="rule-summary-arrow">→</span>
          <span>国内直连规则</span>
          <span className="rule-summary-arrow">→</span>
          <span>兜底规则</span>
        </div>

        {loading && rules.length === 0 ? (
          <div className="node-loading">
            <Spinner size={22} />
            <span>正在读取规则…</span>
          </div>
        ) : visibleRules.length === 0 ? (
          <EmptyState
            icon={GitBranch}
            title={query ? "没有匹配的规则" : "暂无生效中的规则"}
            description={query ? "换一个关键词试试。" : "内核运行且配置有效时，规则会显示在这里。"}
            action={
              query ? (
                <Button variant="secondary" onClick={() => setQuery("")}>
                  清除搜索
                </Button>
              ) : undefined
            }
          />
        ) : (
          <div className="rule-rows">
            <div className="rule-row rule-row-head">
              <span className="rule-index">#</span>
              <span>匹配条件</span>
              <span>去向</span>
              <span>命中</span>
            </div>
            {visibleRules.map((rule) => {
              const isCustom = customRuleIndexes.has(rule.index);
              return (
                <div
                  key={`${rule.index}-${rule.type}-${rule.payload}`}
                  className={cn("rule-row", isCustom && "is-custom", rule.extra?.disabled && "is-disabled")}
                >
                  <span className="rule-index">{String(rule.index + 1).padStart(2, "0")}</span>
                  <span className="rule-condition">
                    <span className="rule-type">{ruleTypeLabel(rule.type)}</span>
                    <span className="rule-payload">{ruleDetail(rule)}</span>
                    {isCustom && <Badge tone="lime">自定义</Badge>}
                  </span>
                  <span className="rule-target">
                    <span className={cn("target-pill", `target-${targetTone(rule.proxy)}`)}>{rule.proxy || "—"}</span>
                  </span>
                  <span className="rule-hits">
                    {rule.extra?.disabled
                      ? "已停用"
                      : rule.extra?.hitCount
                        ? `${rule.extra.hitCount} 次`
                        : "—"}
                  </span>
                </div>
              );
            })}
          </div>
        )}

        <div className="rule-list-foot">
          <span>显示 {visibleRules.length} / {rules.length} 条</span>
          <span>私有地址 → 自定义 → 国内直连 → 兜底</span>
        </div>
      </Card>

      <Modal
        open={editorOpen}
        onClose={closeEditor}
        title="编辑自定义规则"
        description="每行一条规则，以 # 开头的行会被忽略。保存后内核会校验配置并重启。"
        className="rule-editor-modal"
        closeOnBackdrop={!saving}
        footer={
          <>
            <span className="modal-foot-note">{draftCount} 条有效规则</span>
            <Button variant="secondary" onClick={closeEditor} disabled={saving}>
              取消
            </Button>
            <Button variant="primary" icon={Check} loading={saving} onClick={() => void saveEditor()}>
              保存并应用
            </Button>
          </>
        }
      >
        <div className="rule-editor-stack">
          <Textarea
            className="code-textarea"
            value={draft}
            onChange={(event) => {
              setDraft(event.target.value);
              setEditorError(null);
            }}
            rows={14}
            spellCheck={false}
            placeholder={
              "# 每行一条，例如：\nDOMAIN-SUFFIX,example.com,Proxy\nDOMAIN-KEYWORD,openai,Proxy\nIP-CIDR,203.0.113.0/24,DIRECT,no-resolve"
            }
          />
          <div className="rule-editor-help">
            <div className="rule-help-card">
              <div className="rule-help-title">可以写到哪些去向</div>
              <p>
                <code>Proxy</code> 跟随当前选择，<code>Auto</code> 自动优选，
                <code>Fallback</code> 故障转移，<code>Balance</code> 负载均衡，
                <code>DIRECT</code> 直连，<code>REJECT</code> 拒绝。
              </p>
            </div>
            <div className="rule-help-card">
              <div className="rule-help-title">常用写法</div>
              <p>
                <code>DOMAIN-SUFFIX,example.com,Proxy</code>
                <br />
                <code>DOMAIN-KEYWORD,openai,Proxy</code>
                <br />
                <code>IP-CIDR,203.0.113.0/24,DIRECT,no-resolve</code>
              </p>
            </div>
          </div>
          {editorError && (
            <div className="form-error">
              <TriangleAlert size={16} />
              <span>{editorError}</span>
            </div>
          )}
        </div>
      </Modal>
    </div>
  );
}
