import type {
  AppSettings,
  ClashProxy,
  ClashProvider,
  NodeItem,
  ProxyMode,
  Subscription,
} from "./types";

export function cn(...parts: Array<string | false | null | undefined>): string {
  return parts.filter(Boolean).join(" ");
}

export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

export function formatBytes(bytes: number | null | undefined, digits = 1): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return "—";
  if (bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB", "PB"];
  const exponent = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / 1024 ** exponent;
  const precision = exponent === 0 ? 0 : value >= 100 ? 0 : digits;
  return `${value.toFixed(precision)} ${units[exponent]}`;
}

export function formatSpeed(bytesPerSecond: number | null | undefined): string {
  if (bytesPerSecond === null || bytesPerSecond === undefined) return "0 KB/s";
  return `${formatBytes(Math.max(0, bytesPerSecond), 1)}/s`;
}

export function formatNumber(value: number | null | undefined): string {
  if (value === null || value === undefined) return "—";
  return new Intl.NumberFormat("zh-CN").format(value);
}

export function formatDate(unixSeconds: number | null | undefined): string {
  if (!unixSeconds) return "长期有效";
  return new Intl.DateTimeFormat("zh-CN", {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  }).format(new Date(unixSeconds * 1000));
}

export function formatTime(timestamp: number | null | undefined): string {
  if (!timestamp) return "尚未同步";
  return new Intl.DateTimeFormat("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  }).format(new Date(timestamp * 1000));
}

export function formatDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return "00:00";
  const total = Math.floor(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

export function formatRelativeTime(unixSeconds: number | null | undefined): string {
  if (!unixSeconds) return "尚未同步";
  const delta = Math.max(0, Math.floor(Date.now() / 1000) - unixSeconds);
  if (delta < 60) return "刚刚";
  if (delta < 3600) return `${Math.floor(delta / 60)} 分钟前`;
  if (delta < 86400) return `${Math.floor(delta / 3600)} 小时前`;
  return `${Math.floor(delta / 86400)} 天前`;
}

export function formatInterval(minutes: number | null | undefined): string {
  if (!minutes || !Number.isFinite(minutes) || minutes <= 0) return "—";
  if (minutes % 1440 === 0) return `${minutes / 1440} 天`;
  if (minutes % 60 === 0) return `${minutes / 60} 小时`;
  return `${minutes} 分钟`;
}

export function daysUntil(unixSeconds: number | null | undefined): number | null {
  if (!unixSeconds) return null;
  return Math.ceil((unixSeconds * 1000 - Date.now()) / 86_400_000);
}

export function splitNodeName(fullName: string): { name: string; source: string } {
  const prefixed = fullName.match(/^\[([^\]]+)\]\s*(.+)$/);
  if (prefixed) {
    return { source: prefixed[1].trim(), name: prefixed[2].trim() };
  }
  const atIndex = fullName.indexOf("@");
  if (atIndex >= 0 && atIndex < fullName.length - 1) {
    const after = fullName.slice(atIndex + 1);
    const host = after.split("/")[0].split(":")[0];
    const firstLabel = host.split(".")[0];
    const looksLikeHost = host.includes(".") && firstLabel.length > 0;
    if (looksLikeHost) return { source: "", name: firstLabel };
  }
  return { source: "", name: fullName };
}

const PROTOCOL_LABELS: Record<string, string> = {
  Shadowsocks: "Shadowsocks",
  Vless: "VLESS",
  Vmess: "VMess",
  Trojan: "Trojan",
  Hysteria: "Hysteria",
  Hysteria2: "Hysteria2",
  Tuic: "TUIC",
  WireGuard: "WireGuard",
  Socks5: "SOCKS5",
  Http: "HTTP",
  Snell: "Snell",
  AnyTLS: "AnyTLS",
  Mieru: "Mieru",
  Sudoku: "Sudoku",
  Ssh: "SSH",
  Direct: "直连",
  Reject: "拒绝",
};

export function protocolLabel(type: string): string {
  return PROTOCOL_LABELS[type] ?? type.replace(/^Vless$/i, "VLESS");
}

export function nodeDelay(node: ClashProxy | undefined): number | null {
  if (!node) return null;
  const history = node.history ?? [];
  const last = history.length > 0 ? history[history.length - 1] : undefined;
  if (!last || !last.delay || last.delay <= 0) return null;
  return last.delay;
}

export function delayTone(delay: number | null): "fast" | "good" | "fair" | "slow" | "none" {
  if (delay === null) return "none";
  if (delay <= 120) return "fast";
  if (delay <= 280) return "good";
  if (delay <= 500) return "fair";
  return "slow";
}

export function modeLabel(mode: ProxyMode | string): string {
  if (mode === "global") return "全局模式";
  if (mode === "direct") return "直连模式";
  return "规则模式";
}

export function groupLabel(name: string): string {
  const labels: Record<string, string> = {
    Proxy: "手动选择",
    Auto: "自动优选",
    Fallback: "故障转移",
    Balance: "负载均衡",
    GLOBAL: "全局出口",
  };
  return labels[name] ?? name;
}

export function groupNames(): string[] {
  return ["Proxy", "Auto", "Fallback", "Balance"];
}

export function resolveExit(proxies: Record<string, ClashProxy>): string | null {
  let current = "Proxy";
  const visited = new Set<string>();
  while (!visited.has(current)) {
    visited.add(current);
    const entry = proxies[current];
    if (!entry || !entry.now) return current === "Proxy" ? null : current;
    current = entry.now;
  }
  return current;
}

export function shortExitName(exit: string | null, proxies: Record<string, ClashProxy>): string {
  if (!exit) return "尚未选择";
  if (exit === "DIRECT") return "直接连接";
  if (exit === "REJECT") return "拒绝连接";
  if (proxies[exit] && proxies[exit].type === "Direct") return "直接连接";
  return splitNodeName(exit).name;
}

export function deriveNodes(
  providers: Record<string, ClashProvider>,
  subscriptions: Subscription[],
): NodeItem[] {
  const subscriptionById = new Map(subscriptions.map((sub) => [sub.id, sub]));
  const nodes: NodeItem[] = [];
  for (const [providerId, provider] of Object.entries(providers)) {
    if (!subscriptionById.has(providerId)) continue;
    for (const raw of provider.proxies ?? []) {
      const { name, source } = splitNodeName(raw.name);
      const subscription = subscriptionById.get(providerId);
      nodes.push({
        name: raw.name,
        displayName: name,
        sourceName: source || subscription?.name || "订阅节点",
        protocol: raw.type,
        protocolLabel: protocolLabel(raw.type),
        delay: nodeDelay(raw),
        alive: raw.alive !== false && nodeDelay(raw) !== null,
        providerId,
        raw,
      });
    }
  }
  return nodes;
}

export function subscriptionUsage(subscription: Subscription): {
  used: number;
  total: number;
  ratio: number;
} {
  const used = (subscription.upload ?? 0) + (subscription.download ?? 0);
  const total = subscription.total ?? 0;
  return { used, total, ratio: total > 0 ? clamp(used / total, 0, 1) : 0 };
}

export function maskUrl(url: string): string {
  try {
    const parsed = new URL(url);
    return `${parsed.protocol}//${parsed.host}/…`;
  } catch {
    return url;
  }
}

export function hostFromUrl(url: string): string {
  try {
    return new URL(url).hostname;
  } catch {
    return "新订阅";
  }
}

export function errorMessage(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  if (error && typeof error === "object" && "message" in error) {
    return String((error as { message: unknown }).message);
  }
  return "操作失败，请稍后重试";
}

export function isHttpUrl(value: string): boolean {
  try {
    const parsed = new URL(value);
    return (parsed.protocol === "http:" || parsed.protocol === "https:") && Boolean(parsed.hostname);
  } catch {
    return false;
  }
}

export function pickTrafficUrl(testUrl: string): string {
  return testUrl || "https://www.gstatic.com/generate_204";
}

export function inputPort(value: string): number | null {
  if (!/^\d{1,5}$/.test(value.trim())) return null;
  const port = Number(value);
  if (port < 1 || port > 65535) return null;
  return port;
}

export function coreLabel(settings: AppSettings): string {
  if (settings.tunEnabled) return "TUN 接管";
  if (settings.systemProxyEnabled) return "系统代理";
  return "待命";
}

export const NODE_TYPES = ["all", "Shadowsocks", "Vless", "Vmess", "Trojan", "Hysteria2"];

export function displayResolver(proxies: Record<string, ClashProxy>, groups: string[] = groupNames()): string {
  for (const group of groups) {
    const candidate = proxies[group]?.now;
    if (candidate && !["Auto", "Fallback", "Balance", "DIRECT", "REJECT"].includes(candidate)) {
      return candidate;
    }
  }
  return proxies.Proxy?.now ?? proxies.Auto?.now ?? "Auto";
}
