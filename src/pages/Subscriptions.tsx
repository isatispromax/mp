import { useMemo, useState } from "react";
import {
  Calendar,
  Check,
  Clock,
  Copy,
  Pencil,
  Plus,
  RefreshCw,
  Rss,
  Server,
  Trash2,
  TriangleAlert,
} from "lucide-react";
import { appCommands } from "../lib/bridge";
import type { Subscription, SubscriptionPreview } from "../lib/types";
import {
  cn,
  daysUntil,
  errorMessage,
  formatBytes,
  formatDate,
  formatInterval,
  formatRelativeTime,
  hostFromUrl,
  isHttpUrl,
  maskUrl,
  subscriptionUsage,
} from "../lib/utils";
import { useApp } from "../state/AppContext";
import {
  Badge,
  Button,
  Card,
  EmptyState,
  Field,
  Input,
  Modal,
  PageHeader,
  Switch,
  Textarea,
} from "../components/ui";

interface EditorState {
  mode: "add" | "edit";
  id?: string;
  name: string;
  url: string;
  autoUpdate: boolean;
  updateIntervalMin: number | null;
}

function quotaText(sub: Subscription): { used: number; total: number; ratio: number; known: boolean } {
  const usage = subscriptionUsage(sub);
  const known = Boolean(sub.total && sub.total > 0) || sub.upload != null || sub.download != null;
  return { ...usage, known };
}

export function SubscriptionsPage() {
  const { subscriptions, settings, running, refreshClash, applyBootstrap, notify } = useApp();
  const [editor, setEditor] = useState<EditorState | null>(null);
  const [preview, setPreview] = useState<SubscriptionPreview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  const [saving, setSaving] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<Subscription | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [busyKey, setBusyKey] = useState<string | null>(null);

  const enabledCount = subscriptions.filter((sub) => sub.enabled).length;
  const totalNodes = useMemo(
    () => subscriptions.reduce((sum, sub) => sum + (sub.nodeCount ?? 0), 0),
    [subscriptions],
  );

  const openAdd = () => {
    setEditor({ mode: "add", name: "", url: "", autoUpdate: true, updateIntervalMin: null });
    setPreview(null);
    setPreviewError(null);
    setFormError(null);
  };

  const openEdit = (sub: Subscription) => {
    setEditor({
      mode: "edit",
      id: sub.id,
      name: sub.name,
      url: sub.url,
      autoUpdate: sub.autoUpdate,
      updateIntervalMin: sub.updateIntervalMin ?? null,
    });
    setPreview(null);
    setPreviewError(null);
    setFormError(null);
  };

  const closeEditor = () => {
    if (saving) return;
    setEditor(null);
    setFormError(null);
    setPreview(null);
    setPreviewError(null);
  };

  const checkLink = async () => {
    if (!editor) return;
    setPreview(null);
    setPreviewError(null);
    if (!isHttpUrl(editor.url.trim())) {
      setPreviewError("请输入以 http:// 或 https:// 开头的订阅链接");
      return;
    }
    setChecking(true);
    try {
      const result = await appCommands.previewSubscription(editor.url.trim());
      setPreview(result);
    } catch (error) {
      setPreviewError(errorMessage(error));
    } finally {
      setChecking(false);
    }
  };

  const saveEditor = async () => {
    if (!editor) return;
    const name = editor.name.trim();
    const url = editor.url.trim();
    if (!name) {
      setFormError("订阅名称不能为空");
      return;
    }
    if (name.length > 40) {
      setFormError("订阅名称不能超过 40 个字符");
      return;
    }
    if (!isHttpUrl(url)) {
      setFormError("请输入以 http:// 或 https:// 开头的订阅链接");
      return;
    }
    if (
      editor.updateIntervalMin !== null &&
      (!Number.isInteger(editor.updateIntervalMin) ||
        editor.updateIntervalMin < 15 ||
        editor.updateIntervalMin > 10080)
    ) {
      setFormError("订阅更新间隔必须是 15 到 10080 之间的整数");
      return;
    }
    setSaving(true);
    setFormError(null);
    try {
      const result =
        editor.mode === "add"
          ? await appCommands.addSubscription(name, url, editor.updateIntervalMin)
          : await appCommands.updateSubscription(
              editor.id ?? "",
              name,
              url,
              editor.autoUpdate,
              editor.updateIntervalMin,
            );
      applyBootstrap(result);
      notify({
        tone: "success",
        title: editor.mode === "add" ? "订阅已添加" : "订阅已更新",
        detail:
          editor.mode === "add"
            ? "代理内核正在读取节点，稍后会出现在节点页。"
            : undefined,
      });
      setEditor(null);
      window.setTimeout(() => {
        void refreshClash();
      }, 1600);
    } catch (error) {
      setFormError(errorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  const runSubscriptionTask = async (
    key: string,
    task: () => Promise<Awaited<ReturnType<typeof appCommands.refreshSubscription>>>,
    success: string,
    errorTitle: string,
  ) => {
    setBusyKey(key);
    try {
      const result = await task();
      applyBootstrap(result);
      notify({ tone: "success", title: success });
      window.setTimeout(() => void refreshClash(), 500);
    } catch (error) {
      notify({ tone: "error", title: errorTitle, detail: errorMessage(error) });
    } finally {
      setBusyKey((current) => (current === key ? null : current));
    }
  };

  const removeSubscription = async () => {
    if (!deleteTarget) return;
    setDeleting(true);
    try {
      const result = await appCommands.deleteSubscription(deleteTarget.id);
      applyBootstrap(result);
      notify({ tone: "success", title: "订阅已删除" });
      setDeleteTarget(null);
      window.setTimeout(() => void refreshClash(), 600);
    } catch (error) {
      notify({ tone: "error", title: "删除订阅失败", detail: errorMessage(error) });
    } finally {
      setDeleting(false);
    }
  };

  const copyUrl = async (sub: Subscription) => {
    try {
      await navigator.clipboard.writeText(sub.url);
      notify({ tone: "success", title: "订阅链接已复制" });
    } catch {
      notify({
        tone: "error",
        title: "无法复制订阅链接",
        detail: "系统拒绝了剪贴板访问，请在编辑窗口中手动复制。",
      });
    }
  };

  return (
    <div className="page subscriptions-page">
      <PageHeader
        kicker="订阅管理"
        title="订阅"
        subtitle={
          subscriptions.length > 0
            ? `${subscriptions.length} 条订阅，${enabledCount} 条启用，共 ${totalNodes} 个节点。`
            : "导入订阅链接，让代理内核读取节点、流量和有效期。"
        }
        actions={
          <Button variant="primary" icon={Plus} onClick={openAdd}>
            添加订阅
          </Button>
        }
      />

      {subscriptions.length === 0 ? (
        <Card className="subscription-empty-card">
          <EmptyState
            icon={Rss}
            title="从第一条订阅开始"
            description="把订阅链接粘贴进来，MP 会交给内置内核解析。支持 Clash/mihomo 配置与 Base64 编码的节点列表。"
            action={
              <Button variant="primary" icon={Plus} onClick={openAdd}>
                添加订阅
              </Button>
            }
          />
          <div className="subscription-empty-notes">
            <div>
              <span className="note-index">01</span>
              <span>订阅链接保存在本机，仅当前用户可读。</span>
            </div>
            <div>
              <span className="note-index">02</span>
              <span>节点完全由代理内核解析，应用不修改节点协议参数。</span>
            </div>
            <div>
              <span className="note-index">03</span>
              <span>更新订阅不会改变你手动选择的节点。</span>
            </div>
          </div>
        </Card>
      ) : (
        <div className="subscription-grid">
          {subscriptions.map((sub, index) => {
            const quota = quotaText(sub);
            const expiryDays = daysUntil(sub.expiresAt);
            const toggleBusy = busyKey === `toggle-${sub.id}`;
            const refreshBusy = busyKey === `refresh-${sub.id}`;
            const autoBusy = busyKey === `auto-${sub.id}`;
            const intervalMin = sub.updateIntervalMin ?? settings.subscriptionIntervalMin;
            return (
              <Card
                key={sub.id}
                className={cn("subscription-card", !sub.enabled && "is-disabled")}
              >
                <div className="sub-card-top">
                  <div className="sub-index">{String(index + 1).padStart(2, "0")}</div>
                  <div className="sub-title-block">
                    <div className="sub-title-line">
                      <h2>{sub.name}</h2>
                      {sub.enabled ? (
                        <Badge tone="success" dot>
                          已启用
                        </Badge>
                      ) : (
                        <Badge tone="neutral">已停用</Badge>
                      )}
                    </div>
                    <div className="sub-url" title={maskUrl(sub.url)}>
                      {hostFromUrl(sub.url)}
                      <span>·</span>
                      <span>链接已隐藏</span>
                    </div>
                  </div>
                  <Switch
                    checked={sub.enabled}
                    onChange={(next) =>
                      void runSubscriptionTask(
                        `toggle-${sub.id}`,
                        () => appCommands.setSubscriptionEnabled(sub.id, next),
                        next ? "订阅已启用" : "订阅已停用",
                        next ? "启用订阅失败" : "停用订阅失败",
                      )
                    }
                    busy={toggleBusy}
                    disabled={busyKey !== null && busyKey !== `toggle-${sub.id}`}
                    label={`${sub.name} 启用状态`}
                  />
                </div>

                <div className="sub-stats">
                  <div className="sub-stat">
                    <span className="sub-stat-icon">
                      <Server size={16} />
                    </span>
                    <div>
                      <div className="sub-stat-value">{sub.nodeCount ?? "—"}</div>
                      <div className="sub-stat-label">节点</div>
                    </div>
                  </div>
                  <div className="sub-stat">
                    <span className="sub-stat-icon">
                      <Calendar size={16} />
                    </span>
                    <div>
                      <div className="sub-stat-value">
                        {expiryDays === null
                          ? "长期"
                          : expiryDays <= 0
                            ? "已到期"
                            : `${expiryDays} 天`}
                      </div>
                      <div className="sub-stat-label">
                        {sub.expiresAt ? formatDate(sub.expiresAt) : "有效期"}
                      </div>
                    </div>
                  </div>
                  <div className="sub-stat">
                    <span className="sub-stat-icon">
                      <Clock size={16} />
                    </span>
                    <div>
                      <div className="sub-stat-value">{formatRelativeTime(sub.updatedAt)}</div>
                      <div className="sub-stat-label">最近更新</div>
                    </div>
                  </div>
                </div>

                <div className="sub-quota">
                  <div className="sub-quota-head">
                    <span>流量</span>
                    <span>
                      {quota.known ? (
                        <>
                          <b>{formatBytes(quota.used)}</b>
                          {quota.total > 0 ? ` / ${formatBytes(quota.total)}` : ""}
                        </>
                      ) : (
                        "未返回用量信息"
                      )}
                    </span>
                  </div>
                  <div className="sub-progress">
                    <span
                      className={cn(quota.ratio > 0.85 && "is-high")}
                      style={{ width: `${quota.total > 0 ? Math.max(2, Math.round(quota.ratio * 100)) : 0}%` }}
                    />
                  </div>
                  {quota.known && quota.total > 0 && (
                    <div className="sub-quota-foot">
                      <span>已用 {Math.round(quota.ratio * 100)}%</span>
                      <span>剩余 {formatBytes(Math.max(0, quota.total - quota.used))}</span>
                    </div>
                  )}
                </div>

                <div className="sub-divider" />

                <div className="sub-controls">
                  <div className="sub-auto">
                    <Switch
                      checked={sub.autoUpdate}
                      onChange={(next) =>
                        void runSubscriptionTask(
                          `auto-${sub.id}`,
                          () => appCommands.setSubscriptionAutoUpdate(sub.id, next),
                          next ? "已开启自动更新" : "已关闭自动更新",
                          "修改自动更新失败",
                        )
                      }
                      busy={autoBusy}
                      disabled={busyKey !== null && busyKey !== `auto-${sub.id}`}
                      label={`${sub.name} 自动更新`}
                    />
                    <div>
                      <div className="sub-auto-title">自动更新</div>
                      <div className="sub-auto-desc">
                        {sub.autoUpdate
                          ? `每 ${formatInterval(intervalMin)}更新${sub.updateIntervalMin == null ? "（跟随全局）" : ""}`
                          : "只在你手动点击时更新"}
                      </div>
                    </div>
                  </div>
                  <div className="sub-actions">
                    <button
                      type="button"
                      className="icon-btn"
                      onClick={() => void copyUrl(sub)}
                      aria-label="复制订阅链接"
                      title="复制订阅链接"
                    >
                      <Copy size={16} />
                    </button>
                    <Button
                      variant="secondary"
                      size="sm"
                      icon={RefreshCw}
                      loading={refreshBusy}
                      disabled={!running || (busyKey !== null && !refreshBusy)}
                      onClick={() =>
                        void runSubscriptionTask(
                          `refresh-${sub.id}`,
                          () => appCommands.refreshSubscription(sub.id),
                          "订阅已更新",
                          "更新订阅失败",
                        )
                      }
                    >
                      更新
                    </Button>
                    <button
                      type="button"
                      className="icon-btn"
                      onClick={() => openEdit(sub)}
                      aria-label={`编辑 ${sub.name}`}
                      title="编辑"
                    >
                      <Pencil size={16} />
                    </button>
                    <button
                      type="button"
                      className="icon-btn icon-btn-danger"
                      onClick={() => setDeleteTarget(sub)}
                      aria-label={`删除 ${sub.name}`}
                      title="删除"
                    >
                      <Trash2 size={16} />
                    </button>
                  </div>
                </div>
              </Card>
            );
          })}
        </div>
      )}

      <p className="privacy-note">
        <span className="privacy-dot" />
        订阅链接包含访问凭证。应用只在本机保存链接和内核缓存，不会上传到其他地方。
      </p>

      <Modal
        open={Boolean(editor)}
        onClose={closeEditor}
        title={editor?.mode === "edit" ? "编辑订阅" : "添加订阅"}
        description={
          editor?.mode === "edit"
            ? "修改后应用会校验配置并重启内核。"
            : "粘贴订阅链接，MP 会交给内置内核读取节点。"
        }
        footer={
          <>
            <Button variant="secondary" onClick={closeEditor} disabled={saving}>
              取消
            </Button>
            <Button variant="primary" icon={Check} loading={saving} onClick={() => void saveEditor()}>
              {editor?.mode === "edit" ? "保存并应用" : "添加订阅"}
            </Button>
          </>
        }
      >
        {editor && (
          <div className="form-stack">
            <Field label="订阅名称" hint="仅用于区分订阅，最多 40 个字符。">
              <Input
                value={editor.name}
                onChange={(event) => setEditor({ ...editor, name: event.target.value })}
                placeholder={editor.url ? hostFromUrl(editor.url) : "例如：默认订阅"}
                maxLength={40}
                autoFocus
              />
            </Field>
            <Field
              label="订阅链接"
              hint="支持 Clash/mihomo YAML 与 Base64 编码的节点链接列表。"
            >
              <Textarea
                value={editor.url}
                onChange={(event) => {
                  setEditor({ ...editor, url: event.target.value });
                  setPreview(null);
                  setPreviewError(null);
                }}
                placeholder="https://example.com/subscribe?token=…"
                rows={3}
                spellCheck={false}
              />
            </Field>
            <div className="link-check-row">
              <Button
                variant="soft"
                size="sm"
                icon={Rss}
                loading={checking}
                onClick={() => void checkLink()}
              >
                检测链接
              </Button>
              {preview && (
                <span className="link-check-ok">
                  <Check size={14} /> 链接可访问
                  {preview.total
                    ? ` · 流量 ${formatBytes((preview.upload ?? 0) + (preview.download ?? 0))} / ${formatBytes(preview.total)}`
                    : " · 未返回用量信息"}
                </span>
              )}
              {previewError && (
                <span className="link-check-error">
                  <TriangleAlert size={14} /> {previewError}
                </span>
              )}
            </div>
            {editor.mode === "edit" && (
              <div className="inline-switch-row">
                <div>
                  <div className="inline-switch-title">自动更新</div>
                  <div className="inline-switch-desc">关闭后仅在手动点击时同步。</div>
                </div>
                <Switch
                  checked={editor.autoUpdate}
                  onChange={(next) => setEditor({ ...editor, autoUpdate: next })}
                  label="自动更新"
                />
              </div>
            )}
            <div className="inline-switch-row">
              <div>
                <div className="inline-switch-title">自定义更新间隔</div>
                <div className="inline-switch-desc">
                  关闭时跟随全局周期（{formatInterval(settings.subscriptionIntervalMin)}）。
                </div>
              </div>
              <Switch
                checked={editor.updateIntervalMin !== null}
                onChange={(next) =>
                  setEditor({
                    ...editor,
                    updateIntervalMin: next ? settings.subscriptionIntervalMin : null,
                  })
                }
                label="自定义更新间隔"
              />
            </div>
            {editor.updateIntervalMin !== null && (
              <Field
                label="更新间隔"
                hint={`当前为 ${formatInterval(editor.updateIntervalMin)}，范围 15 到 10080 分钟。`}
              >
                <div className="input-unit">
                  <Input
                    type="number"
                    min={15}
                    max={10080}
                    value={
                      Number.isFinite(editor.updateIntervalMin)
                        ? editor.updateIntervalMin
                        : ""
                    }
                    onChange={(event) =>
                      setEditor({
                        ...editor,
                        updateIntervalMin:
                          event.target.value === "" ? Number.NaN : Number(event.target.value),
                      })
                    }
                  />
                  <span>分钟</span>
                </div>
              </Field>
            )}
            {formError && (
              <div className="form-error">
                <TriangleAlert size={16} />
                <span>{formError}</span>
              </div>
            )}
          </div>
        )}
      </Modal>

      <Modal
        open={Boolean(deleteTarget)}
        onClose={() => {
          if (!deleting) setDeleteTarget(null);
        }}
        title="删除订阅"
        description="这会移除本地订阅及其节点缓存。"
        closeOnBackdrop={!deleting}
        footer={
          <>
            <Button variant="secondary" onClick={() => setDeleteTarget(null)} disabled={deleting}>
              取消
            </Button>
            <Button variant="danger" icon={Trash2} loading={deleting} onClick={() => void removeSubscription()}>
              删除订阅
            </Button>
          </>
        }
      >
        {deleteTarget && (
          <div className="delete-confirm">
            <div className="delete-target">{deleteTarget.name}</div>
            <p>
              删除后，基于该订阅的节点会从代理组中移除，内核会按剩余配置重启。你可以在删除前
              <button
                type="button"
                className="inline-link"
                onClick={() => {
                  void copyUrl(deleteTarget);
                }}
              >
                复制订阅链接
              </button>
              。
            </p>
          </div>
        )}
      </Modal>
    </div>
  );
}
