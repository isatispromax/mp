import { useEffect, useMemo, useState, type ReactNode } from "react";
import {
  Database,
  Download,
  FolderOpen,
  Globe,
  Info,
  Monitor,
  Moon,
  Network,
  Radio,
  RefreshCw,
  RotateCcw,
  Save,
  Server,
  SlidersHorizontal,
  Sun,
  Trash2,
  TriangleAlert,
  Upload,
} from "lucide-react";
import {
  appCommands,
  exportBackup,
  importBackup,
} from "../lib/bridge";
import type { AppSettings } from "../lib/types";
import { useTask } from "../lib/useTask";
import {
  cn,
  errorMessage,
  formatTime,
  isHttpUrl,
} from "../lib/utils";
import { useApp } from "../state/AppContext";
import {
  Badge,
  Button,
  Card,
  Field,
  Input,
  Modal,
  PageHeader,
  Segmented,
  Select,
  Switch,
  Textarea,
} from "../components/ui";

type SectionId = "general" | "network" | "proxy" | "tun" | "dns" | "data" | "about";

const SECTIONS: Array<{ id: SectionId; label: string; icon: typeof SlidersHorizontal }> = [
  { id: "general", label: "通用", icon: SlidersHorizontal },
  { id: "network", label: "网络与端口", icon: Network },
  { id: "proxy", label: "系统代理", icon: Globe },
  { id: "tun", label: "TUN 模式", icon: Radio },
  { id: "dns", label: "DNS", icon: Server },
  { id: "data", label: "数据与备份", icon: Database },
  { id: "about", label: "关于内核", icon: Info },
];

const THEME_OPTIONS: Array<{
  value: AppSettings["theme"];
  label: string;
  icon: typeof Monitor;
}> = [
  { value: "system", label: "跟随系统", icon: Monitor },
  { value: "light", label: "晨雾浅色", icon: Sun },
  { value: "dark", label: "夜航深色", icon: Moon },
];

function normalizeForCompare(settings: AppSettings): string {
  return JSON.stringify({
    ...settings,
    systemProxyEnabled: false,
    tunEnabled: false,
    autoLaunch: false,
  });
}

function splitList(text: string): string[] {
  return text.split(/\r?\n/);
}

function validateDraft(settings: AppSettings): string | null {
  if (!Number.isInteger(settings.mixedPort) || settings.mixedPort < 1024 || settings.mixedPort > 65535) {
    return "混合端口必须是 1024 到 65535 之间的整数。";
  }
  if (!Number.isInteger(settings.controllerPort) || settings.controllerPort < 1024 || settings.controllerPort > 65535) {
    return "控制端口必须是 1024 到 65535 之间的整数。";
  }
  if (settings.mixedPort === settings.controllerPort) {
    return "混合端口与控制端口不能相同。";
  }
  if (!isHttpUrl(settings.testUrl)) {
    return "延迟测试地址必须以 http:// 或 https:// 开头。";
  }
  if (!Number.isInteger(settings.tunMtu) || settings.tunMtu < 1280 || settings.tunMtu > 9000) {
    return "TUN MTU 必须是 1280 到 9000 之间的整数。";
  }
  if (!Number.isInteger(settings.subscriptionIntervalMin) || settings.subscriptionIntervalMin < 15 || settings.subscriptionIntervalMin > 10080) {
    return "订阅更新间隔必须是 15 到 10080 之间的整数。";
  }
  if (settings.dnsEnable) {
    const nameservers = settings.nameservers.map((item) => item.trim()).filter(Boolean);
    const defaults = settings.defaultNameservers.map((item) => item.trim()).filter(Boolean);
    if (nameservers.length === 0) return "至少需要一个 DNS 服务器。";
    if (defaults.length === 0) return "至少需要一个默认 DNS 服务器。";
    if (settings.dnsMode === "fake-ip" && !/^(\d{1,3}\.){3}\d{1,3}\/\d{1,2}$/.test(settings.fakeIpRange.trim())) {
      return "Fake IP 范围必须是有效的 IPv4 CIDR，例如 198.18.0.1/16。";
    }
  }
  return null;
}

function SectionIntro({ title, description }: { title: string; description: string }) {
  return (
    <div className="settings-section-intro">
      <h2>{title}</h2>
      <p>{description}</p>
    </div>
  );
}

function SettingRow({
  title,
  description,
  control,
  stacked = false,
}: {
  title: ReactNode;
  description?: ReactNode;
  control: ReactNode;
  stacked?: boolean;
}) {
  return (
    <div className={cn("setting-row", stacked && "is-stacked")}>
      <div className="setting-copy">
        <div className="setting-title">{title}</div>
        {description && <div className="setting-description">{description}</div>}
      </div>
      <div className="setting-control">{control}</div>
    </div>
  );
}

export function SettingsPage() {
  const {
    bootstrap,
    settings,
    subscriptions,
    core,
    running,
    connected,
    autoLaunch,
    updateAutoLaunch,
    applyBootstrap,
    refreshClash,
    notify,
    resolvedTheme,
  } = useApp();
  const isWindows = bootstrap.platform === "windows";
  const trayLabel = isWindows ? "系统托盘" : "菜单栏";
  const closeButtonPosition = isWindows ? "右上角" : "左上角";
  const platformLabel =
    bootstrap.platform === "windows"
      ? "Windows"
      : bootstrap.platform === "macos"
        ? "macOS"
        : bootstrap.platform;
  const { busy, run } = useTask();
  const [section, setSection] = useState<SectionId>("general");
  const [draft, setDraft] = useState<AppSettings>(settings);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [launchBusy, setLaunchBusy] = useState(false);
  const [backupBusy, setBackupBusy] = useState<"export" | "import" | null>(null);
  const [resetOpen, setResetOpen] = useState(false);
  const [resetting, setResetting] = useState(false);

  const savedSignature = useMemo(() => normalizeForCompare(settings), [settings]);
  const dirty = normalizeForCompare(draft) !== savedSignature;

  useEffect(() => {
    setDraft(settings);
    setSaveError(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [savedSignature]);

  useEffect(() => {
    const preference = dirty ? draft.theme : settings.theme;
    const applied =
      preference === "system"
        ? window.matchMedia("(prefers-color-scheme: dark)").matches
          ? "dark"
          : "light"
        : preference;
    document.documentElement.dataset.theme = applied;
    document.documentElement.style.colorScheme = applied;
  }, [draft.theme, dirty, settings.theme, resolvedTheme]);

  const patch = (partial: Partial<AppSettings>) => {
    setDraft((current) => ({ ...current, ...partial }));
    setSaveError(null);
  };

  const restoreDraft = () => {
    setDraft(settings);
    setSaveError(null);
  };

  const save = async () => {
    const validation = validateDraft(draft);
    if (validation) {
      setSaveError(validation);
      notify({ tone: "error", title: "设置未保存", detail: validation });
      return;
    }
    setSaving(true);
    setSaveError(null);
    try {
      const result = await appCommands.updateSettings({ ...draft, autoLaunch });
      applyBootstrap(result);
      setDraft(result.store.settings);
      notify({ tone: "success", title: "设置已保存并应用" });
      window.setTimeout(() => void refreshClash(), 600);
    } catch (error) {
      const message = errorMessage(error);
      setSaveError(message);
      notify({ tone: "error", title: "设置未保存", detail: message });
    } finally {
      setSaving(false);
    }
  };

  const toggleSystemProxy = async (next: boolean) =>
    run(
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

  const toggleTun = async (next: boolean) =>
    run(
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
        onSuccess: () => {
          window.setTimeout(() => void refreshClash(), 1200);
        },
      },
    );

  const toggleAutoLaunch = async (next: boolean) => {
    setLaunchBusy(true);
    try {
      const actual = await updateAutoLaunch(next);
      notify({
        tone: "success",
        title: actual ? "已开启开机自动启动" : "已关闭开机自动启动",
        detail: actual ? `登录 ${isWindows ? "Windows" : "macOS"} 后会在后台启动 MP。` : undefined,
      });
    } catch (error) {
      notify({ tone: "error", title: "修改开机启动失败", detail: errorMessage(error) });
    } finally {
      setLaunchBusy(false);
    }
  };

  const doExport = async () => {
    setBackupBusy("export");
    try {
      const done = await exportBackup();
      if (done) {
        notify({
          tone: "success",
          title: "备份已导出",
          detail: "文件包含订阅链接与配置，请妥善保管。",
        });
      }
    } catch (error) {
      notify({ tone: "error", title: "导出备份失败", detail: errorMessage(error) });
    } finally {
      setBackupBusy(null);
    }
  };

  const doImport = async () => {
    setBackupBusy("import");
    try {
      const result = await importBackup();
      if (result) {
        applyBootstrap(result);
        setDraft(result.store.settings);
        notify({ tone: "success", title: "备份已导入并应用" });
        window.setTimeout(() => void refreshClash(), 1400);
      }
    } catch (error) {
      notify({ tone: "error", title: "导入备份失败", detail: errorMessage(error) });
    } finally {
      setBackupBusy(null);
    }
  };

  const doReset = async () => {
    setResetting(true);
    try {
      const result = await appCommands.resetApp();
      applyBootstrap(result);
      setDraft(result.store.settings);
      setResetOpen(false);
      notify({ tone: "success", title: "应用已重置" });
      window.setTimeout(() => void refreshClash(), 1400);
    } catch (error) {
      notify({ tone: "error", title: "重置应用失败", detail: errorMessage(error) });
    } finally {
      setResetting(false);
    }
  };

  return (
    <div className="page settings-page">
      <PageHeader
        kicker="应用偏好"
        title="设置"
        subtitle="调整端口、接管方式、DNS 与数据。网络相关修改保存后会自动校验并应用。"
        actions={
          <>
            {dirty && (
              <span className="dirty-badge">
                <span className="dirty-dot" />
                有未保存的修改
              </span>
            )}
            <Button
              variant="secondary"
              icon={RotateCcw}
              disabled={!dirty || saving}
              onClick={restoreDraft}
            >
              还原
            </Button>
            <Button
              variant="primary"
              icon={Save}
              loading={saving}
              disabled={!dirty}
              onClick={() => void save()}
            >
              保存并应用
            </Button>
          </>
        }
      />

      {saveError && (
        <div className="banner banner-danger">
          <div className="banner-icon">
            <TriangleAlert size={18} />
          </div>
          <div className="banner-copy">
            <div className="banner-title">设置没有生效</div>
            <div className="banner-detail">{saveError}</div>
          </div>
        </div>
      )}

      <div className="settings-layout">
        <nav className="settings-nav" aria-label="设置分组">
          {SECTIONS.map((item) => {
            const Icon = item.icon;
            return (
              <button
                key={item.id}
                type="button"
                className={cn("settings-nav-item", section === item.id && "is-active")}
                onClick={() => setSection(item.id)}
              >
                <Icon size={17} />
                <span>{item.label}</span>
                {section === item.id && <span className="nav-active-dot" />}
              </button>
            );
          })}
          <div className="settings-nav-note">
            <div className="settings-nav-note-title">修改何时生效</div>
            <p>外观、{trayLabel}等界面偏好立即保存；端口、DNS、TUN 等内核配置需要点击“保存并应用”。</p>
          </div>
        </nav>

        <div className="settings-content">
          {section === "general" && (
            <div className="settings-section">
              <SectionIntro title="通用" description="外观、启动习惯与订阅更新周期。" />

              <Card className="settings-card">
                <div className="settings-card-head">
                  <h3>外观主题</h3>
                  <span>立即预览，保存后持久化。</span>
                </div>
                <div className="theme-grid" role="radiogroup" aria-label="外观主题">
                  {THEME_OPTIONS.map((option) => {
                    const Icon = option.icon;
                    const active = draft.theme === option.value;
                    const preview =
                      option.value === "system"
                        ? resolvedTheme
                        : option.value === "light"
                          ? "light"
                          : "dark";
                    return (
                      <button
                        key={option.value}
                        type="button"
                        role="radio"
                        aria-checked={active}
                        className={cn("theme-choice", active && "is-active")}
                        onClick={() => patch({ theme: option.value })}
                      >
                        <span className={cn("theme-preview", `preview-${preview}`)}>
                          <span className="theme-preview-side" />
                          <span className="theme-preview-main">
                            <i />
                            <i />
                            <i />
                          </span>
                        </span>
                        <span className="theme-choice-foot">
                          <Icon size={15} />
                          <span>{option.label}</span>
                          {active && <span className="theme-check">✓</span>}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </Card>

              <Card className="settings-card">
                <div className="settings-card-head">
                  <h3>启动与{trayLabel}</h3>
                  <span>开机启动由 {isWindows ? "Windows 当前用户的启动项" : "macOS 登录项"}管理。</span>
                </div>
                <div className="settings-rows">
                  <SettingRow
                    title={`关闭窗口时保留在${trayLabel}`}
                    description={`点击窗口${closeButtonPosition}关闭按钮时隐藏窗口，代理继续运行。使用${trayLabel}菜单中的“退出”才会真正退出。`}
                    control={
                      <Switch
                        checked={draft.closeToTray}
                        onChange={(next) => patch({ closeToTray: next })}
                        label={`关闭窗口时保留在${trayLabel}`}
                      />
                    }
                  />
                  <SettingRow
                    title="开机自动启动"
                    description={`登录 ${isWindows ? "Windows" : "macOS"} 后自动启动 MP。立即生效，无需点击保存。`}
                    control={
                      <Switch
                        checked={autoLaunch}
                        onChange={(next) => void toggleAutoLaunch(next)}
                        busy={launchBusy}
                        label="开机自动启动"
                      />
                    }
                  />
                  <SettingRow
                    title={`启动时最小化到${trayLabel}`}
                    description={
                      autoLaunch
                        ? "仅开机自动启动时生效，手动打开应用仍会显示窗口。"
                        : "先开启开机自动启动，此选项才会生效。"
                    }
                    control={
                      <Switch
                        checked={draft.launchMinimized}
                        onChange={(next) => patch({ launchMinimized: next })}
                        disabled={!autoLaunch}
                        label={`启动时最小化到${trayLabel}`}
                      />
                    }
                  />
                </div>
              </Card>

              <Card className="settings-card">
                <div className="settings-card-head">
                  <h3>订阅与日志</h3>
                  <span>全局更新周期会应用到所有开启自动更新的订阅。</span>
                </div>
                <div className="settings-form-grid">
                  <Field
                    label="订阅自动更新周期"
                    hint="全局默认周期，范围 15 到 10080 分钟。可在订阅编辑中为单条订阅单独设置。"
                  >
                    <div className="input-unit">
                      <Input
                        type="number"
                        min={15}
                        max={10080}
                        value={Number.isFinite(draft.subscriptionIntervalMin) ? draft.subscriptionIntervalMin : ""}
                        onChange={(event) =>
                          patch({
                            subscriptionIntervalMin:
                              event.target.value === "" ? Number.NaN : Number(event.target.value),
                          })
                        }
                      />
                      <span>分钟</span>
                    </div>
                  </Field>
                  <Field label="内核日志等级" hint="调试等级日志最多，排查问题时使用。">
                    <Select
                      value={draft.logLevel}
                      onChange={(event) => patch({ logLevel: event.target.value as AppSettings["logLevel"] })}
                    >
                      <option value="debug">调试（debug）</option>
                      <option value="info">信息（info）</option>
                      <option value="warning">警告（warning）</option>
                      <option value="error">错误（error）</option>
                      <option value="silent">静默（silent）</option>
                    </Select>
                  </Field>
                </div>
              </Card>
            </div>
          )}

          {section === "network" && (
            <div className="settings-section">
              <SectionIntro
                title="网络与端口"
                description="混合端口同时提供 HTTP 与 SOCKS5 入站；修改端口后内核会短暂重启。"
              />
              <Card className="settings-card">
                <div className="settings-card-head">
                  <h3>监听端口</h3>
                  <span>端口范围 1024 到 65535。</span>
                </div>
                <div className="settings-form-grid">
                  <Field
                    label="混合端口（HTTP + SOCKS5）"
                    hint={
                      settings.systemProxyEnabled
                        ? "系统代理正在接管，关闭系统代理后才能修改混合端口。"
                        : "应用、终端或脚本可以手动指向 127.0.0.1 的这个端口。"
                    }
                  >
                    <Input
                      type="number"
                      min={1024}
                      max={65535}
                      disabled={settings.systemProxyEnabled}
                      value={Number.isFinite(draft.mixedPort) ? draft.mixedPort : ""}
                      onChange={(event) =>
                        patch({ mixedPort: event.target.value === "" ? Number.NaN : Number(event.target.value) })
                      }
                    />
                  </Field>
                  <Field
                    label="控制端口"
                    hint="只监听 127.0.0.1，用于界面读取节点、规则与连接。"
                  >
                    <Input
                      type="number"
                      min={1024}
                      max={65535}
                      value={Number.isFinite(draft.controllerPort) ? draft.controllerPort : ""}
                      onChange={(event) =>
                        patch({
                          controllerPort: event.target.value === "" ? Number.NaN : Number(event.target.value),
                        })
                      }
                    />
                  </Field>
                </div>
                <div className="settings-code-inline">
                  <span>当前代理地址</span>
                  <code>
                    {draft.allowLan ? "0.0.0.0" : "127.0.0.1"}:{Number.isFinite(draft.mixedPort) ? draft.mixedPort : "—"}
                  </code>
                </div>
              </Card>

              <Card className="settings-card">
                <div className="settings-card-head">
                  <h3>入站与解析</h3>
                  <span>保存后应用。</span>
                </div>
                <div className="settings-rows">
                  <SettingRow
                    title="允许局域网连接"
                    description="将混合端口监听在 0.0.0.0，同一局域网设备可把本机设为代理。请只在可信网络开启。"
                    control={
                      <Switch
                        checked={draft.allowLan}
                        onChange={(next) => patch({ allowLan: next })}
                        label="允许局域网连接"
                      />
                    }
                  />
                  <SettingRow
                    title="启用 IPv6"
                    description="允许内核解析并连接 IPv6 目标。部分节点或网络对 IPv6 支持不完整。"
                    control={
                      <Switch
                        checked={draft.ipv6}
                        onChange={(next) => patch({ ipv6: next })}
                        label="启用 IPv6"
                      />
                    }
                  />
                  <SettingRow
                    title="嗅探流量协议"
                    description="从 HTTP、TLS 与 QUIC 握手中识别真实域名，让 IP 连接也能命中域名规则。"
                    control={
                      <Switch
                        checked={draft.sniffing}
                        onChange={(next) => patch({ sniffing: next })}
                        label="嗅探流量协议"
                      />
                    }
                  />
                  <SettingRow
                    title="识别发起连接的进程"
                    description="在连接页显示应用名称与路径。关闭后连接仍会工作，但不再显示进程信息。"
                    control={
                      <Switch
                        checked={draft.findProcess}
                        onChange={(next) => patch({ findProcess: next })}
                        label="识别发起连接的进程"
                      />
                    }
                  />
                </div>
              </Card>

              <Card className="settings-card">
                <div className="settings-card-head">
                  <h3>延迟测试</h3>
                  <span>节点测速与策略组健康检查共用这个地址。</span>
                </div>
                <Field
                  label="测试地址"
                  hint="使用返回 204 的小文件地址，通常为 https://www.gstatic.com/generate_204。"
                >
                  <Input
                    value={draft.testUrl}
                    onChange={(event) => patch({ testUrl: event.target.value })}
                    spellCheck={false}
                    placeholder="https://www.gstatic.com/generate_204"
                  />
                </Field>
              </Card>
            </div>
          )}

          {section === "proxy" && (
            <div className="settings-section">
              <SectionIntro
                title="系统代理"
                description={
                  isWindows
                    ? "由当前用户的 Windows 代理设置接管 HTTP、HTTPS 与 SOCKS 流量，无需管理员权限。浏览器与大多数桌面应用会自动遵循该设置。"
                    : "由 macOS 网络服务接管 HTTP、HTTPS 与 SOCKS 流量。首次启用会请求一次管理员授权安装特权助手，之后开关无需再输入密码。"
                }
              />
              <Card className="settings-card status-card">
                <div className="status-card-main">
                  <div className={cn("status-card-icon", settings.systemProxyEnabled && "is-on")}>
                    <Globe size={24} />
                  </div>
                  <div>
                    <div className="status-card-title">
                      {settings.systemProxyEnabled ? "系统代理正在接管" : "系统代理已关闭"}
                    </div>
                    <div className="status-card-desc">
                      {settings.systemProxyEnabled
                        ? `HTTP、HTTPS 与 SOCKS 已指向 127.0.0.1:${settings.mixedPort}。`
                        : isWindows
                          ? "开启后会写入当前用户的 Windows 代理设置，并保存原始设置用于退出时恢复。"
                          : "开启后会为已启用的物理网络服务设置代理，并保存原始设置用于退出时恢复。首次使用只需授权安装一次助手。"}
                    </div>
                  </div>
                  <div className="status-card-action">
                    {busy === "system" && <span className="inline-busy">正在应用…</span>}
                    <Switch
                      checked={settings.systemProxyEnabled}
                      onChange={(next) => void toggleSystemProxy(next)}
                      disabled={
                        (!running && !settings.systemProxyEnabled) ||
                        busy === "tun"
                      }
                      busy={busy === "system"}
                      label="系统代理"
                    />
                  </div>
                </div>
                <div className="status-card-facts">
                  <span>
                    <i className={cn("fact-dot", running ? "is-green" : "is-red")} />
                    代理内核 {running ? "运行中" : core.status === "starting" ? "启动中" : "未运行"}
                  </span>
                  <span>
                    <i className={cn("fact-dot", settings.tunEnabled ? "is-amber" : "is-gray")} />
                    TUN 模式{settings.tunEnabled ? "已开启，系统代理已禁用" : "未开启"}
                  </span>
                  <span>当前端口 {settings.mixedPort}</span>
                </div>
              </Card>

              <Card className="settings-card">
                <div className="settings-card-head">
                  <h3>代理绕过列表</h3>
                  <span>只影响系统代理；TUN 模式使用分流规则。</span>
                </div>
                <Field
                  label="不经过代理的域名与网段"
                  hint={
                    isWindows
                      ? "每行一条。WinINet 支持 localhost、*.local、IP 地址与 <local>；条目不能包含分号，CIDR 写法（如 10.0.0.0/8）可能被 WinINet 忽略。保存后，需要在总览重新开关一次系统代理才会写入 Windows。"
                      : "每行一条。支持 localhost、*.local、10.0.0.0/8 与 <local>。保存后，需要在总览重新开关一次系统代理才会把新列表写入 macOS。"
                  }
                >
                  <Textarea
                    rows={7}
                    value={draft.systemProxyBypass.join("\n")}
                    onChange={(event) => patch({ systemProxyBypass: splitList(event.target.value) })}
                    spellCheck={false}
                  />
                </Field>
              </Card>

              <div className="settings-hint-card">
                <Info size={17} />
                <p>
                  {isWindows
                    ? "关闭系统代理或退出应用时，MP 会按启用前保存的快照恢复当前用户的 Windows 代理设置，包括代理服务器、绕过列表、自动配置脚本与自动检测开关。"
                    : "关闭系统代理、退出应用或导入配置时，MP 会按启用前保存的快照恢复各网络服务的原始代理。若原代理开启认证，macOS 不提供密码，恢复时该代理会被关闭。"}
                </p>
              </div>
            </div>
          )}

          {section === "tun" && (
            <div className="settings-section">
              <SectionIntro
                title="TUN 模式"
                description={
                  isWindows
                    ? "通过 Wintun 虚拟网卡接管本机 TCP 与 UDP 流量，适合不遵循系统代理的应用。首次启用需通过 UAC 授权启动特权助手；同一次应用运行期间开关 TUN 无需再次授权。"
                    : "创建虚拟网卡并接管本机 TCP 与 UDP 流量，适合不遵循系统代理的应用。首次启用需授权安装一次特权助手，之后开关 TUN 无需密码。"
                }
              />
              <Card className="settings-card status-card">
                <div className="status-card-main">
                  <div className={cn("status-card-icon", settings.tunEnabled && "is-on")}>
                    <Radio size={24} />
                  </div>
                  <div>
                    <div className="status-card-title">
                      {settings.tunEnabled ? "TUN 模式正在接管" : "TUN 模式已关闭"}
                    </div>
                    <div className="status-card-desc">
                      {settings.tunEnabled
                        ? `虚拟网卡以管理员权限运行，协议栈为 ${settings.tunStack}，MTU ${settings.tunMtu}。`
                        : isWindows
                          ? "启用后由管理员权限的特权助手托管独立内核进程。首次启用会弹出 UAC 授权，同一次应用运行期间再次开关不再询问。开启 TUN 时会自动关闭系统代理。"
                          : "启用后由特权助手托管独立内核进程。首次启用需安装助手，之后开关不再询问密码。开启 TUN 时会自动关闭系统代理。"}
                    </div>
                  </div>
                  <div className="status-card-action">
                    {busy === "tun" && <span className="inline-busy">正在切换…</span>}
                    <Switch
                      checked={settings.tunEnabled}
                      onChange={(next) => void toggleTun(next)}
                      disabled={
                        busy === "system"
                      }
                      busy={busy === "tun"}
                      label="TUN 模式"
                    />
                  </div>
                </div>
                <div className="status-card-facts">
                  <span>{isWindows ? "首次启用需 UAC 授权" : "首次授权安装助手"}</span>
                  <span>开启时自动切换接管方式</span>
                  <span>保存下方选项后生效</span>
                </div>
              </Card>

              <Card className="settings-card">
                <div className="settings-card-head">
                  <h3>虚拟网卡选项</h3>
                  <span>修改后点击“保存并应用”。</span>
                </div>
                <div className="settings-rows">
                  <SettingRow
                    title="自动配置路由"
                    description="把本机默认流量导入虚拟网卡。关闭后需要自行添加路由，通常保持开启。"
                    control={
                      <Switch
                        checked={draft.tunAutoRoute}
                        onChange={(next) => patch({ tunAutoRoute: next })}
                        label="自动配置路由"
                      />
                    }
                  />
                  <SettingRow
                    title="自动识别出口网卡"
                    description="自动避开代理自身的出口，减少回环风险。"
                    control={
                      <Switch
                        checked={draft.tunAutoDetectInterface}
                        onChange={(next) => patch({ tunAutoDetectInterface: next })}
                        label="自动识别出口网卡"
                      />
                    }
                  />
                  <SettingRow
                    title="严格路由"
                    description="将所有连接强制导入 TUN，设备将无法被局域网其他设备访问。排查泄漏时使用。"
                    control={
                      <Switch
                        checked={draft.tunStrictRoute}
                        onChange={(next) => patch({ tunStrictRoute: next })}
                        label="严格路由"
                      />
                    }
                  />
                  <SettingRow
                    title="劫持 DNS 查询"
                    description="让系统 DNS 指向虚拟网卡并拦截 53 端口查询，使域名规则在 TUN 模式下可靠生效。"
                    control={
                      <Switch
                        checked={draft.tunDnsHijack}
                        onChange={(next) => patch({ tunDnsHijack: next })}
                        label="劫持 DNS 查询"
                      />
                    }
                  />
                </div>
                <div className="settings-form-grid tun-grid">
                  <Field label="协议栈" hint="gVisor 兼容性最好；System 使用系统协议栈；Mixed 自动选择。">
                    <Select
                      value={draft.tunStack}
                      onChange={(event) => patch({ tunStack: event.target.value as AppSettings["tunStack"] })}
                    >
                      <option value="gvisor">gVisor（通用）</option>
                      <option value="system">System（系统）</option>
                      <option value="mixed">Mixed（混合）</option>
                    </Select>
                  </Field>
                  <Field label="MTU" hint="范围 1280 到 9000，通常使用 9000。">
                    <Input
                      type="number"
                      min={1280}
                      max={9000}
                      value={Number.isFinite(draft.tunMtu) ? draft.tunMtu : ""}
                      onChange={(event) =>
                        patch({ tunMtu: event.target.value === "" ? Number.NaN : Number(event.target.value) })
                      }
                    />
                  </Field>
                </div>
              </Card>

              <div className="settings-hint-card is-warning">
                <TriangleAlert size={17} />
                <p>
                  {isWindows
                    ? "首次开启 TUN 时，Windows 会请求一次管理员授权（UAC）来启动 MP 特权助手。助手会把内核与 Wintun 驱动复制到管理员保护的目录；同一次应用运行期间开启、关闭 TUN 与退出清理都通过该助手完成，不再弹出授权窗口，应用退出后助手随之结束。若授权被取消，应用会保留当前状态并提示原因。TUN 模式需要开启 DNS。"
                    : "首次开启 TUN 或系统代理时，macOS 会请求一次管理员授权来安装 MP 特权助手。之后开启、关闭 TUN、开关系统代理与退出清理都通过该助手完成，不再弹出密码窗口。若首次授权被取消，应用会保留当前状态并提示原因。TUN 模式需要开启 DNS。"}
                </p>
              </div>
            </div>
          )}

          {section === "dns" && (
            <div className="settings-section">
              <SectionIntro
                title="DNS"
                description="内核使用独立 DNS 解析域名，用于规则匹配、代理节点与 TUN 模式。"
              />
              <Card className="settings-card">
                <div className="settings-card-head">
                  <h3>解析策略</h3>
                  <span>建议保持 DNS 开启。</span>
                </div>
                <div className="settings-rows">
                  <SettingRow
                    title="启用内核 DNS"
                    description="关闭后由系统或代理节点负责解析，TUN 模式要求 DNS 开启，因此关闭后将无法启用 TUN。"
                    control={
                      <Switch
                        checked={draft.dnsEnable}
                        onChange={(next) => patch({ dnsEnable: next })}
                        label="启用内核 DNS"
                      />
                    }
                  />
                  <SettingRow
                    title="解析 IPv6 记录"
                    description="允许 DNS 查询 AAAA 记录。若节点或网络 IPv6 不完整，建议关闭以减少连接超时。"
                    control={
                      <Switch
                        checked={draft.dnsIpv6}
                        onChange={(next) => patch({ dnsIpv6: next })}
                        disabled={!draft.dnsEnable}
                        label="解析 IPv6 记录"
                      />
                    }
                  />
                  <SettingRow
                    stacked
                    title="增强模式"
                    description="fake-ip 返回临时地址并在连接时还原域名，延迟更低；redir-host 返回真实解析结果，兼容性更直接。"
                    control={
                      <Segmented
                        options={[
                          { value: "fake-ip", label: "Fake IP" },
                          { value: "redir-host", label: "Redir Host" },
                        ]}
                        value={draft.dnsMode}
                        onChange={(value) => patch({ dnsMode: value as AppSettings["dnsMode"] })}
                        ariaLabel="DNS 增强模式"
                      />
                    }
                  />
                </div>
                {draft.dnsMode === "fake-ip" && (
                  <div className="settings-form-grid">
                    <Field label="Fake IP 范围" hint="使用保留的私有网段，常规保持 198.18.0.1/16。">
                      <Input
                        value={draft.fakeIpRange}
                        onChange={(event) => patch({ fakeIpRange: event.target.value })}
                        disabled={!draft.dnsEnable}
                        spellCheck={false}
                      />
                    </Field>
                  </div>
                )}
              </Card>

              <Card className="settings-card">
                <div className="settings-card-head">
                  <h3>上游 DNS 服务器</h3>
                  <span>每行一个地址，按顺序使用。</span>
                </div>
                <div className="settings-form-grid">
                  <Field
                    label="默认 DNS 服务器"
                    hint="必须是 IP 地址，用于解析 DoH 域名与代理节点域名。"
                  >
                    <Textarea
                      rows={4}
                      value={draft.defaultNameservers.join("\n")}
                      onChange={(event) => patch({ defaultNameservers: splitList(event.target.value) })}
                      disabled={!draft.dnsEnable}
                      spellCheck={false}
                      placeholder={"223.5.5.5\n119.29.29.29"}
                    />
                  </Field>
                  <Field
                    label="业务 DNS 服务器"
                    hint="支持 IP、udp://、tcp://、tls://、https:// 与 quic://。"
                  >
                    <Textarea
                      rows={4}
                      value={draft.nameservers.join("\n")}
                      onChange={(event) => patch({ nameservers: splitList(event.target.value) })}
                      disabled={!draft.dnsEnable}
                      spellCheck={false}
                      placeholder={"https://dns.alidns.com/dns-query\nhttps://doh.pub/dns-query"}
                    />
                  </Field>
                </div>
                <div className="settings-inline-actions">
                  <Button
                    variant="ghost"
                    size="sm"
                    icon={RotateCcw}
                    onClick={() =>
                      patch({
                        dnsEnable: true,
                        dnsMode: "fake-ip",
                        dnsIpv6: false,
                        fakeIpRange: "198.18.0.1/16",
                        defaultNameservers: ["223.5.5.5", "119.29.29.29"],
                        nameservers: [
                          "https://dns.alidns.com/dns-query",
                          "https://doh.pub/dns-query",
                        ],
                      })
                    }
                  >
                    恢复默认 DNS
                  </Button>
                </div>
              </Card>
            </div>
          )}

          {section === "data" && (
            <div className="settings-section">
              <SectionIntro
                title="数据与备份"
                description="备份包含全部设置、订阅链接与自定义规则。导入前需要先断开系统代理和 TUN。"
              />
              <Card className="settings-card">
                <div className="settings-card-head">
                  <h3>备份与恢复</h3>
                  <span>备份文件未加密，包含订阅访问凭证。</span>
                </div>
                <div className="data-actions">
                  <div className="data-action">
                    <div className="data-action-icon">
                      <Download size={20} />
                    </div>
                    <div className="data-action-copy">
                      <div className="data-action-title">导出备份</div>
                      <div className="data-action-desc">
                        保存为 JSON 文件。包含 {subscriptions.length} 条订阅、当前设置与 {draft.customRules.length} 条自定义规则。
                      </div>
                    </div>
                    <Button
                      variant="secondary"
                      icon={Download}
                      loading={backupBusy === "export"}
                      onClick={() => void doExport()}
                    >
                      选择位置
                    </Button>
                  </div>
                  <div className="data-action">
                    <div className="data-action-icon">
                      <Upload size={20} />
                    </div>
                    <div className="data-action-copy">
                      <div className="data-action-title">导入备份</div>
                      <div className="data-action-desc">
                        {connected
                          ? "请先在总览断开系统代理或 TUN，再导入备份。"
                          : "读取 MP 导出的 JSON 备份，替换当前设置与订阅。"}
                      </div>
                    </div>
                    <Button
                      variant="secondary"
                      icon={Upload}
                      loading={backupBusy === "import"}
                      disabled={connected}
                      onClick={() => void doImport()}
                    >
                      选择文件
                    </Button>
                  </div>
                  <div className="data-action">
                    <div className="data-action-icon">
                      <FolderOpen size={20} />
                    </div>
                    <div className="data-action-copy">
                      <div className="data-action-title">打开数据目录</div>
                      <div className="data-action-desc">
                        配置、系统代理快照、内核缓存与启动日志都保存在本机。
                      </div>
                    </div>
                    <Button variant="ghost" icon={FolderOpen} onClick={() => void appCommands.openDataDir()}>
                      {isWindows ? "在资源管理器中显示" : "在访达中显示"}
                    </Button>
                  </div>
                </div>
                <div className="data-path">
                  <span>数据目录</span>
                  <code>{bootstrap.dataDir}</code>
                </div>
              </Card>

              <Card className="settings-card danger-card">
                <div className="settings-card-head">
                  <h3>重置应用</h3>
                  <span>不会删除内核二进制与 Geo 数据。</span>
                </div>
                <div className="data-action">
                  <div className="data-action-icon is-danger">
                    <Trash2 size={20} />
                  </div>
                  <div className="data-action-copy">
                    <div className="data-action-title">清除全部本地配置</div>
                    <div className="data-action-desc">
                      删除订阅、规则、端口与 DNS 设置，并恢复初始状态。此操作不可撤销。
                    </div>
                  </div>
                  <Button
                    variant="danger"
                    icon={Trash2}
                    disabled={connected}
                    onClick={() => setResetOpen(true)}
                  >
                    重置应用
                  </Button>
                </div>
                {connected && <div className="danger-note">请先在总览断开连接后再重置。</div>}
              </Card>
            </div>
          )}

          {section === "about" && (
            <div className="settings-section">
              <SectionIntro
                title="关于内核"
                description="MP 使用独立运行的 mihomo 内核处理订阅、代理协议、分流与 TUN。"
              />
              <Card className="settings-card about-card">
                <div className="about-top">
                  <div className="about-logo">
                    <img src="/app-icon.png" alt="" width={64} height={64} />
                  </div>
                  <div className="about-title">
                    <h2>MP</h2>
                    <p>版本 {bootstrap.appVersion}</p>
                  </div>
                  <Badge tone={core.status === "running" ? "success" : core.status === "error" ? "danger" : "neutral"} dot>
                    {core.status === "running"
                      ? "内核运行中"
                      : core.status === "starting"
                        ? "内核启动中"
                        : core.status === "error"
                          ? "内核异常"
                          : "内核未运行"}
                  </Badge>
                </div>
                <div className="about-facts">
                  <div className="about-fact">
                    <span>内核</span>
                    <b>mihomo {core.version ?? "—"}</b>
                  </div>
                  <div className="about-fact">
                    <span>运行方式</span>
                    <b>{core.privileged ? "管理员进程（TUN）" : "普通用户进程"}</b>
                  </div>
                  <div className="about-fact">
                    <span>进程 PID</span>
                    <b>{core.pid ?? "—"}</b>
                  </div>
                  <div className="about-fact">
                    <span>最近配置校验</span>
                    <b>{core.status === "error" ? "未通过" : "通过"}</b>
                  </div>
                  <div className="about-fact">
                    <span>平台</span>
                    <b>{platformLabel}</b>
                  </div>
                  <div className="about-fact">
                    <span>系统代理</span>
                    <b>{settings.systemProxyEnabled ? "已接管" : "未开启"}</b>
                  </div>
                </div>
                <div className="about-actions">
                  <Button
                    variant="secondary"
                    icon={RefreshCw}
                    loading={busy === "restart"}
                    onClick={() =>
                      void run("restart", () => appCommands.restartCore(), {
                        success: "代理内核已重新启动",
                        errorTitle: "重新启动失败",
                      })
                    }
                  >
                    重启内核
                  </Button>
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
                  <Button
                    variant="ghost"
                    icon={FolderOpen}
                    onClick={() => void appCommands.openDataDir()}
                  >
                    打开数据目录
                  </Button>
                </div>
              </Card>

              <div className="settings-hint-card">
                <Info size={17} />
                <p>
                  mihomo 以 GPL-3.0 许可发布，完整源码位于 github.com/MetaCubeX/mihomo。MP 通过配置文件与本地控制接口调用它，没有修改代理协议实现。
                </p>
              </div>
            </div>
          )}
        </div>
      </div>

      <Modal
        open={resetOpen}
        onClose={() => {
          if (!resetting) setResetOpen(false);
        }}
        title="重置 MP"
        description="这会删除当前全部订阅与本地设置。"
        closeOnBackdrop={!resetting}
        footer={
          <>
            <Button variant="secondary" onClick={() => setResetOpen(false)} disabled={resetting}>
              取消
            </Button>
            <Button variant="danger" icon={Trash2} loading={resetting} onClick={() => void doReset()}>
              确认重置
            </Button>
          </>
        }
      >
        <div className="reset-summary">
          <div className="reset-row">
            <span>订阅</span>
            <b>{subscriptions.length} 条</b>
          </div>
          <div className="reset-row">
            <span>自定义规则</span>
            <b>{settings.customRules.length} 条</b>
          </div>
          <div className="reset-row">
            <span>最后更新</span>
            <b>{formatTime(Math.max(0, ...subscriptions.map((sub) => sub.updatedAt ?? 0))) || "—"}</b>
          </div>
          <p>重置后所有订阅链接都会被删除，需要重新添加。应用会以默认端口 7897 和控制端口 19090 重新启动。</p>
        </div>
      </Modal>
    </div>
  );
}
