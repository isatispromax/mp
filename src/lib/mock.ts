import type {
  AppSettings,
  AppStore,
  Bootstrap,
  ClashConnection,
  ClashProvider,
  ClashProxy,
  ClashRule,
  ConnectionsSnapshot,
  CoreSnapshot,
  LogEvent,
  Subscription,
  SubscriptionPreview,
  TrafficSample,
} from "./types";
import { isHttpUrl } from "./utils";

export const INITIAL_SUB_ID = "sub_demo01";
const DEMO_CORE_VERSION = "v1.19.36";
const DAY = 86_400;
const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value)) as T;

export const DEFAULT_SETTINGS: AppSettings = {
  theme: "system",
  mixedPort: 7897,
  controllerPort: 19090,
  allowLan: false,
  ipv6: true,
  mode: "rule",
  systemProxyEnabled: false,
  systemProxyBypass: [
    "localhost",
    "127.0.0.1",
    "*.local",
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "<local>",
  ],
  tunEnabled: false,
  tunStack: "gvisor",
  tunAutoRoute: true,
  tunAutoDetectInterface: true,
  tunStrictRoute: false,
  tunDnsHijack: true,
  tunMtu: 9000,
  dnsEnable: true,
  dnsMode: "fake-ip",
  dnsIpv6: false,
  fakeIpRange: "198.18.0.1/16",
  nameservers: ["https://dns.alidns.com/dns-query", "https://doh.pub/dns-query"],
  defaultNameservers: ["223.5.5.5", "119.29.29.29"],
  testUrl: "https://www.gstatic.com/generate_204",
  logLevel: "info",
  sniffing: true,
  findProcess: true,
  closeToTray: true,
  autoLaunch: false,
  launchMinimized: false,
  customRules: [],
  subscriptionIntervalMin: 720,
  controllerSecret: "mock-controller-secret",
};

function initialStore(): AppStore {
  const now = Math.floor(Date.now() / 1000);
  const demo: Subscription = {
    id: INITIAL_SUB_ID,
    name: "默认订阅",
    url: "https://example.com/api/v1/subscribe?token=demo",
    enabled: true,
    autoUpdate: true,
    createdAt: now - 5 * DAY,
    updatedAt: now - 180,
    nodeCount: 6,
    upload: 1_930_000_000,
    download: 5_610_000_000,
    total: 100 * 1024 ** 3,
    expiresAt: now + 27 * DAY,
  };
  const backup: Subscription = {
    id: "sub_backup",
    name: "备用线路",
    url: "https://example.com/api/v1/backup?token=demo",
    enabled: false,
    autoUpdate: false,
    createdAt: now - 30 * DAY,
    updatedAt: now - 4 * DAY,
    nodeCount: 4,
    upload: 204_000_000,
    download: 912_000_000,
    total: 50 * 1024 ** 3,
    expiresAt: now + 80 * DAY,
  };
  return {
    version: 1,
    settings: clone(DEFAULT_SETTINGS),
    subscriptions: [demo, backup],
  };
}

interface MockRuntime {
  store: AppStore;
  core: CoreSnapshot;
  proxyNow: string;
  autoLaunch: boolean;
  sessionStartedAt: number;
}

const runtime: MockRuntime = {
  store: initialStore(),
  core: {
    status: "running",
    version: DEMO_CORE_VERSION,
    pid: 6420,
    message: null,
    privileged: false,
  },
  proxyNow: "[默认订阅] c62s2",
  autoLaunch: false,
  sessionStartedAt: Date.now(),
};

type EventHandler = (payload: unknown) => void;
const eventHandlers = new Map<string, Set<EventHandler>>();

export function mockListen(name: string, handler: (payload: unknown) => void): () => void {
  const set = eventHandlers.get(name) ?? new Set<EventHandler>();
  set.add(handler);
  eventHandlers.set(name, set);
  return () => {
    set.delete(handler);
  };
}

function emitMock(name: string, payload: unknown) {
  for (const handler of eventHandlers.get(name) ?? []) handler(clone(payload));
}

export function mockEmit(name: string, payload: unknown) {
  emitMock(name, payload);
}

function emitState() {
  emitMock("state-changed", bootstrap());
}

export function bootstrap(): Bootstrap {
  return {
    store: clone(runtime.store),
    core: clone(runtime.core),
    appVersion: "0.1.0",
    dataDir: "~/Library/Application Support/com.myproxy.desktop",
    platform: "macos",
  };
}

function wait(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function randomId(): string {
  return `sub_${Math.random().toString(16).slice(2, 10).padEnd(8, "0")}`;
}

const BASE_NODES: Array<{ suffix: string; type: string; delay: number }> = [
  { suffix: "c62s1", type: "Shadowsocks", delay: 42 },
  { suffix: "c62s2", type: "Vless", delay: 76 },
  { suffix: "c62s3", type: "Vless", delay: 121 },
  { suffix: "c62s4", type: "Vless", delay: 58 },
  { suffix: "c62s5", type: "Vless", delay: 0 },
  { suffix: "c62s801", type: "Vless", delay: 186 },
];

const BACKUP_NODES: Array<{ name: string; type: string; delay: number }> = [
  { name: "tokyo-01", type: "Trojan", delay: 92 },
  { name: "singapore-02", type: "Vless", delay: 138 },
  { name: "los-angeles-01", type: "Hysteria2", delay: 212 },
  { name: "frankfurt-03", type: "Tuic", delay: 0 },
];

function nodesForSubscription(sub: Subscription): ClashProxy[] {
  const nowIso = new Date().toISOString();
  if (sub.id === INITIAL_SUB_ID) {
    return BASE_NODES.map((node) => ({
      name: `[${sub.name}] ${node.suffix}`,
      type: node.type,
      alive: node.delay > 0,
      udp: true,
      history: [{ time: nowIso, delay: node.delay }],
    }));
  }
  if (sub.id === "sub_backup") {
    return BACKUP_NODES.map((node) => ({
      name: `[${sub.name}] ${node.name}`,
      type: node.type,
      alive: node.delay > 0,
      udp: true,
      history: [{ time: nowIso, delay: node.delay }],
    }));
  }
  return ["hk-01", "jp-01", "sg-01", "us-01"].map((suffix, index) => {
    const delay = index === 3 ? 0 : 68 + index * 47;
    return {
      name: `[${sub.name}] ${suffix}`,
      type: index % 2 === 0 ? "Vless" : "Trojan",
      alive: delay > 0,
      udp: true,
      history: [{ time: nowIso, delay }],
    };
  });
}

function enabledNodes(): ClashProxy[] {
  return runtime.store.subscriptions
    .filter((sub) => sub.enabled)
    .flatMap((sub) => nodesForSubscription(sub));
}

export function mockProviders(): Record<string, ClashProvider> {
  const result: Record<string, ClashProvider> = {};
  for (const sub of runtime.store.subscriptions) {
    if (!sub.enabled) continue;
    result[sub.id] = {
      name: sub.id,
      vehicleType: "HTTP",
      proxies: nodesForSubscription(sub),
      updatedAt: new Date((sub.updatedAt ?? Math.floor(Date.now() / 1000)) * 1000).toISOString(),
      subscriptionInfo: {
        Upload: sub.upload ?? 0,
        Download: sub.download ?? 0,
        Total: sub.total ?? 0,
        Expire: sub.expiresAt ?? 0,
      },
    };
  }
  return result;
}

export function mockProxies(): Record<string, ClashProxy> {
  const nodes = enabledNodes();
  const all = nodes.map((node) => node.name);
  const alive = nodes
    .filter((node) => node.alive && (node.history?.at(-1)?.delay ?? 0) > 0)
    .sort((a, b) => (a.history?.at(-1)?.delay ?? 0) - (b.history?.at(-1)?.delay ?? 0));
  const best = alive[0]?.name ?? "DIRECT";
  const proxyAll = ["Auto", "Fallback", "Balance", ...all];
  const selected = proxyAll.includes(runtime.proxyNow) ? runtime.proxyNow : best;
  const single = (name: string, delay: number) => ({
    name,
    type: "Vless",
    alive: delay > 0,
    history: [{ time: new Date().toISOString(), delay }],
  });
  const proxies: Record<string, ClashProxy> = {
    DIRECT: { name: "DIRECT", type: "Direct" },
    REJECT: { name: "REJECT", type: "Reject" },
    GLOBAL: {
      name: "GLOBAL",
      type: "Selector",
      now: "Proxy",
      all: ["DIRECT", "REJECT", "Proxy", "Auto", "Fallback", "Balance"],
    },
    Proxy: { name: "Proxy", type: "Selector", now: selected, all: proxyAll },
    Auto: {
      name: "Auto",
      type: "URLTest",
      now: best,
      all,
      history: single("Auto", alive[0]?.history?.at(-1)?.delay ?? 0).history,
    },
    Fallback: {
      name: "Fallback",
      type: "Fallback",
      now: best,
      all,
      history: single("Fallback", alive[0]?.history?.at(-1)?.delay ?? 0).history,
    },
    Balance: { name: "Balance", type: "LoadBalance", now: "", all, history: [] },
  };
  return proxies;
}

function buildRules(): ClashRule[] {
  const lines = [
    "DOMAIN-SUFFIX,local,DIRECT",
    "DOMAIN,localhost,DIRECT",
    "IP-CIDR,127.0.0.0/8,DIRECT,no-resolve",
    "IP-CIDR,10.0.0.0/8,DIRECT,no-resolve",
    "IP-CIDR,172.16.0.0/12,DIRECT,no-resolve",
    "IP-CIDR,192.168.0.0/16,DIRECT,no-resolve",
    "IP-CIDR,100.64.0.0/10,DIRECT,no-resolve",
    "IP-CIDR,169.254.0.0/16,DIRECT,no-resolve",
    "IP-CIDR6,::1/128,DIRECT,no-resolve",
    "GEOSITE,private,DIRECT",
    ...runtime.store.settings.customRules,
    "GEOSITE,cn,DIRECT",
    "GEOIP,CN,DIRECT",
    enabledNodes().length > 0 ? "MATCH,Proxy" : "MATCH,DIRECT",
  ];
  const typeMap: Record<string, string> = {
    "DOMAIN-SUFFIX": "DomainSuffix",
    DOMAIN: "Domain",
    "IP-CIDR": "IPCIDR",
    "IP-CIDR6": "IPCIDR",
    GEOSITE: "GeoSite",
    GEOIP: "GeoIP",
    MATCH: "Match",
    "PROCESS-NAME": "ProcessName",
    "RULE-SET": "RuleSet",
  };
  return lines.map((line, index) => {
    const [kind, payload = "", proxy = ""] = line.split(",");
    const base: ClashRule = {
      index,
      type: typeMap[kind.toUpperCase()] ?? kind,
      payload: kind.toUpperCase() === "MATCH" ? "" : payload,
      proxy,
      size: ["GEOSITE", "GEOIP"].includes(kind.toUpperCase()) ? 42 + index * 137 : -1,
      extra: {
        disabled: false,
        hitCount: index < 7 ? Math.floor((index * 37 + 11) % 90) : 0,
      },
    };
    return base;
  });
}

const CONNECTIONS: Array<{
  id: string;
  host: string;
  ip: string;
  port: string;
  network: "tcp" | "udp";
  process: string;
  processPath: string;
  chains: string[];
  rule: string;
  rulePayload: string;
  uploadRate: number;
  downloadRate: number;
}> = [
  {
    id: "c-7d11",
    host: "api.github.com",
    ip: "140.82.112.6",
    port: "443",
    network: "tcp",
    process: "Arc",
    processPath: "/Applications/Arc.app/Contents/MacOS/Arc",
    chains: ["Proxy", "Auto", "[默认订阅] c62s2"],
    rule: "Match",
    rulePayload: "",
    uploadRate: 23_000,
    downloadRate: 640_000,
  },
  {
    id: "c-91a2",
    host: "chatgpt.com",
    ip: "104.18.32.47",
    port: "443",
    network: "tcp",
    process: "Google Chrome",
    processPath: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    chains: ["Proxy", "Auto", "[默认订阅] c62s2"],
    rule: "Match",
    rulePayload: "",
    uploadRate: 11_000,
    downloadRate: 88_000,
  },
  {
    id: "c-32f4",
    host: "update.googleapis.com",
    ip: "142.250.196.206",
    port: "443",
    network: "tcp",
    process: "Google Chrome",
    processPath: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    chains: ["DIRECT"],
    rule: "GeoSite",
    rulePayload: "cn",
    uploadRate: 2_400,
    downloadRate: 14_000,
  },
  {
    id: "c-a0e8",
    host: "music.163.com",
    ip: "59.111.181.38",
    port: "443",
    network: "tcp",
    process: "NeteaseMusic",
    processPath: "/Applications/NeteaseMusic.app/Contents/MacOS/NeteaseMusic",
    chains: ["DIRECT"],
    rule: "GEOIP",
    rulePayload: "CN",
    uploadRate: 1_800,
    downloadRate: 196_000,
  },
  {
    id: "c-5b63",
    host: "gateway.icloud.com",
    ip: "17.248.128.75",
    port: "443",
    network: "tcp",
    process: "apsd",
    processPath: "/System/Library/PrivateFrameworks/ApplePushService.framework/apsd",
    chains: ["DIRECT"],
    rule: "RuleSet",
    rulePayload: "apple-cn",
    uploadRate: 900,
    downloadRate: 2_100,
  },
];

export function mockConnectionsSnapshot(): ConnectionsSnapshot {
  const elapsed = Math.max(0, (Date.now() - runtime.sessionStartedAt) / 1000);
  const connections: ClashConnection[] = CONNECTIONS.map((entry) => {
    const start = new Date(runtime.sessionStartedAt).toISOString();
    return {
      id: entry.id,
      metadata: {
        network: entry.network,
        type: entry.host.includes("googleapis") ? "HTTPS" : "TLS",
        host: entry.host,
        destinationIP: entry.ip,
        destinationPort: entry.port,
        sourceIP: "127.0.0.1",
        sourcePort: String(51000 + Number.parseInt(entry.id.slice(-2), 16) % 9000),
        process: entry.process,
        processPath: entry.processPath,
        sniffHost: entry.host,
        rule: entry.rule,
        rulePayload: entry.rulePayload,
      },
      upload: Math.floor(42_000 + entry.uploadRate * elapsed),
      download: Math.floor(860_000 + entry.downloadRate * elapsed),
      start,
      chains: entry.chains,
      rule: entry.rule,
      rulePayload: entry.rulePayload,
    };
  });
  return {
    downloadTotal: connections.reduce((sum, conn) => sum + conn.download, 0),
    uploadTotal: connections.reduce((sum, conn) => sum + conn.upload, 0),
    connections,
    memory: 84_000_000,
  };
}

export function mockSelectProxy(group: string, name: string) {
  if (group === "Proxy") runtime.proxyNow = name;
}

export function mockDelayTest(providerId: string) {
  const nowIso = new Date().toISOString();
  for (const node of mockProviders()[providerId]?.proxies ?? []) {
    const previous = node.history?.at(-1)?.delay ?? 0;
    const next = previous > 0 ? Math.max(18, previous + Math.round((Math.random() - 0.5) * 14)) : 0;
    node.history = [{ time: nowIso, delay: next }];
  }
}

export async function mockClashRequest(
  method: string,
  path: string,
  body?: unknown,
): Promise<unknown> {
  const cleanPath = path.split("?")[0];
  const upper = method.toUpperCase();
  if (upper === "GET" && cleanPath === "/proxies") {
    return { proxies: mockProxies() };
  }
  if (upper === "GET" && cleanPath === "/providers/proxies") {
    return { providers: mockProviders() };
  }
  if (upper === "GET" && cleanPath === "/rules") {
    return { rules: buildRules() };
  }
  if (upper === "GET" && cleanPath === "/connections") {
    return mockConnectionsSnapshot();
  }
  if (upper === "GET" && /^\/providers\/proxies\/[^/]+\/healthcheck$/.test(cleanPath)) {
    await wait(520);
    return null;
  }
  if (upper === "PUT" && /^\/providers\/proxies\/[^/]+$/.test(cleanPath)) {
    await wait(360);
    return null;
  }
  if (upper === "PUT" && cleanPath === "/proxies/Proxy") {
    const name = (body as { name?: string } | undefined)?.name;
    if (name) mockSelectProxy("Proxy", name);
    return null;
  }
  if (upper === "PATCH" && cleanPath === "/configs") {
    return null;
  }
  if (upper === "DELETE" && cleanPath.startsWith("/connections")) {
    return null;
  }
  return null;
}

const trafficListeners = new Set<(sample: TrafficSample) => void>();
let trafficTimer: number | null = null;
let trafficTick = 0;
let trafficUpTotal = 231_400_000;
let trafficDownTotal = 1_486_000_000;

function ensureTrafficTimer() {
  if (trafficTimer !== null) return;
  trafficTimer = window.setInterval(() => {
    trafficTick += 1;
    const wave = Math.sin(trafficTick / 3.1) * 0.34 + Math.sin(trafficTick / 7.3) * 0.22;
    const down = Math.max(15_000, 2_350_000 + wave * 2_400_000 + Math.random() * 240_000);
    const up = Math.max(4_000, 240_000 + Math.sin(trafficTick / 4.2) * 130_000 + Math.random() * 38_000);
    trafficUpTotal += up;
    trafficDownTotal += down;
    const sample: TrafficSample = {
      up: Math.round(up),
      down: Math.round(down),
      upTotal: trafficUpTotal,
      downTotal: trafficDownTotal,
    };
    for (const listener of trafficListeners) listener(sample);
  }, 1000);
}

export function mockSubscribeTraffic(cb: (sample: TrafficSample) => void): () => void {
  trafficListeners.add(cb);
  ensureTrafficTimer();
  cb({ up: 0, down: 0, upTotal: trafficUpTotal, downTotal: trafficDownTotal });
  return () => {
    trafficListeners.delete(cb);
  };
}

const LOG_MESSAGES = [
  'level=debug msg="[Rule] use default rules"',
  'level=info msg="[TCP] api.github.com:443 --> [默认订阅] c62s2 using Auto"',
  'level=info msg="[TCP] music.163.com:443 --> DIRECT using GeoSite(cn)"',
  'level=debug msg="[DNS] cache hit chatgpt.com --> 104.18.32.47"',
  'level=warning msg="[Provider] backup health check timed out"',
  'level=info msg="[TCP] gateway.icloud.com:443 --> DIRECT using RuleSet(apple-cn)"',
  'level=debug msg="[Sniffer] override destination for chatgpt.com:443 with TLS"',
];
const logListeners = new Set<(event: LogEvent) => void>();
let logTimer: number | null = null;
let logIndex = 0;
let mockLogHistory: string[] = [];

function makeLogLine(message: string): string {
  const stamp = new Date().toISOString();
  return `time="${stamp}" ${message}`;
}

function ensureLogTimer() {
  if (logTimer !== null) return;
  logTimer = window.setInterval(() => {
    const line = makeLogLine(LOG_MESSAGES[logIndex % LOG_MESSAGES.length]);
    logIndex += 1;
    mockLogHistory = [...mockLogHistory.slice(-180), line];
    for (const listener of logListeners) listener({ type: "log", payload: line });
  }, 1400);
}

export function mockSubscribeLogs(cb: (event: LogEvent) => void): () => void {
  logListeners.add(cb);
  if (mockLogHistory.length === 0) {
    mockLogHistory = LOG_MESSAGES.map((message) => makeLogLine(message));
  }
  for (const line of mockLogHistory.slice(-14)) cb({ type: "log", payload: line });
  ensureLogTimer();
  return () => {
    logListeners.delete(cb);
  };
}

const connectionListeners = new Set<(snapshot: ConnectionsSnapshot) => void>();
let connectionTimer: number | null = null;

function ensureConnectionTimer() {
  if (connectionTimer !== null) return;
  connectionTimer = window.setInterval(() => {
    const snapshot = mockConnectionsSnapshot();
    for (const listener of connectionListeners) listener(snapshot);
  }, 1500);
}

export function mockSubscribeConnections(
  cb: (snapshot: ConnectionsSnapshot) => void,
): () => void {
  connectionListeners.add(cb);
  cb(mockConnectionsSnapshot());
  ensureConnectionTimer();
  return () => {
    connectionListeners.delete(cb);
  };
}

export function mockCoreLogs(): string[] {
  return mockLogHistory.slice(-40);
}

export function mockSetAutoLaunch(enabled: boolean): boolean {
  runtime.autoLaunch = enabled;
  runtime.store.settings.autoLaunch = enabled;
  return enabled;
}

export function mockGetAutoLaunch(): boolean {
  return runtime.autoLaunch;
}

export function mockExportBackup() {
  return {
    app: "MP" as const,
    version: 1,
    store: clone(runtime.store),
  };
}

export async function mockImportBackup(input: { app?: string; version?: number; store?: AppStore }) {
  if ((input.app !== "MP" && input.app !== "MyProxy") || input.version !== 1 || !input.store) {
    throw new Error("这不是可识别的 MP 备份文件");
  }
  if (runtime.store.settings.systemProxyEnabled || runtime.store.settings.tunEnabled) {
    throw new Error("导入配置前请先断开连接");
  }
  const next = clone(input.store);
  next.settings.systemProxyEnabled = false;
  next.settings.tunEnabled = false;
  runtime.store = next;
  emitState();
  return bootstrap();
}

function requireSubscription(id: string): Subscription {
  const sub = runtime.store.subscriptions.find((item) => item.id === id);
  if (!sub) throw new Error("订阅不存在");
  return sub;
}

type CommandArgs = Record<string, unknown> | undefined;

export async function mockInvoke(command: string, args?: CommandArgs): Promise<unknown> {
  const a = (args ?? {}) as Record<string, any>;
  switch (command) {
    case "get_bootstrap":
      return bootstrap();
    case "get_clash_bridge_port":
      return runtime.store.settings.controllerPort;
    case "get_core_logs":
      return mockCoreLogs();
    case "preview_subscription": {
      if (!isHttpUrl(String(a.url ?? ""))) throw new Error("订阅链接格式无效");
      await wait(420);
      const used = 400 * 1024 ** 2 + Math.random() * 800 * 1024 ** 2;
      const total = 80 * 1024 ** 3;
      return {
        upload: Math.floor(used * 0.14),
        download: Math.floor(used * 0.86),
        total,
        expiresAt: Math.floor(Date.now() / 1000) + 45 * DAY,
        updatedAt: Math.floor(Date.now() / 1000),
      } satisfies SubscriptionPreview;
    }
    case "add_subscription": {
      await wait(380);
      const url = String(a.url ?? "").trim();
      const name = String(a.name ?? "").trim();
      if (!name) throw new Error("订阅名称不能为空");
      if (!isHttpUrl(url)) throw new Error("订阅链接格式无效");
      if (runtime.store.subscriptions.some((sub) => sub.url === url)) {
        throw new Error("这条订阅已存在");
      }
      const updateIntervalMin =
        a.updateIntervalMin === null || a.updateIntervalMin === undefined
          ? null
          : Number(a.updateIntervalMin);
      if (
        updateIntervalMin !== null &&
        (!Number.isInteger(updateIntervalMin) ||
          updateIntervalMin < 15 ||
          updateIntervalMin > 10080)
      ) {
        throw new Error("订阅更新间隔必须在 15 到 10080 分钟之间");
      }
      const now = Math.floor(Date.now() / 1000);
      runtime.store.subscriptions.push({
        id: randomId(),
        name,
        url,
        enabled: true,
        autoUpdate: true,
        updateIntervalMin,
        createdAt: now,
        updatedAt: now,
        nodeCount: 4,
        upload: 128_000_000,
        download: 462_000_000,
        total: 80 * 1024 ** 3,
        expiresAt: now + 45 * DAY,
      });
      emitState();
      return bootstrap();
    }
    case "update_subscription": {
      await wait(300);
      const sub = requireSubscription(String(a.id));
      const name = String(a.name ?? "").trim();
      const url = String(a.url ?? "").trim();
      if (!name) throw new Error("订阅名称不能为空");
      if (!isHttpUrl(url)) throw new Error("订阅链接格式无效");
      if (sub.url !== url) {
        sub.updatedAt = null;
        sub.nodeCount = null;
        sub.upload = null;
        sub.download = null;
        sub.total = null;
        sub.expiresAt = null;
      }
      sub.name = name;
      sub.url = url;
      sub.autoUpdate = Boolean(a.autoUpdate);
      const updateIntervalMin =
        a.updateIntervalMin === null || a.updateIntervalMin === undefined
          ? null
          : Number(a.updateIntervalMin);
      if (
        updateIntervalMin !== null &&
        (!Number.isInteger(updateIntervalMin) ||
          updateIntervalMin < 15 ||
          updateIntervalMin > 10080)
      ) {
        throw new Error("订阅更新间隔必须在 15 到 10080 分钟之间");
      }
      sub.updateIntervalMin = updateIntervalMin;
      emitState();
      return bootstrap();
    }
    case "set_subscription_enabled": {
      await wait(260);
      const sub = requireSubscription(String(a.id));
      sub.enabled = Boolean(a.enabled);
      if (!sub.enabled && runtime.proxyNow.startsWith(`[${sub.name}]`)) {
        runtime.proxyNow = "Auto";
      }
      emitState();
      return bootstrap();
    }
    case "set_subscription_auto_update": {
      await wait(180);
      const sub = requireSubscription(String(a.id));
      sub.autoUpdate = Boolean(a.autoUpdate);
      emitState();
      return bootstrap();
    }
    case "delete_subscription": {
      await wait(300);
      requireSubscription(String(a.id));
      runtime.store.subscriptions = runtime.store.subscriptions.filter(
        (sub) => sub.id !== a.id,
      );
      emitState();
      return bootstrap();
    }
    case "refresh_subscription": {
      await wait(620);
      const sub = requireSubscription(String(a.id));
      const now = Math.floor(Date.now() / 1000);
      sub.updatedAt = now;
      sub.nodeCount = nodesForSubscription(sub).length;
      sub.upload = (sub.upload ?? 131_000_000) + 8_400_000;
      sub.download = (sub.download ?? 864_000_000) + 24_600_000;
      emitState();
      return bootstrap();
    }
    case "sync_subscriptions":
      return bootstrap();
    case "update_settings": {
      await wait(380);
      const incoming = clone(a.settings as AppSettings);
      const old = runtime.store.settings;
      incoming.systemProxyEnabled = old.systemProxyEnabled;
      incoming.tunEnabled = old.tunEnabled;
      incoming.controllerSecret = old.controllerSecret;
      if (incoming.mixedPort === incoming.controllerPort) {
        throw new Error("混合端口不能与控制端口相同");
      }
      if (incoming.mixedPort < 1024 || incoming.mixedPort > 65535) {
        throw new Error("混合端口必须在 1024 到 65535 之间");
      }
      if (incoming.tunEnabled && !incoming.dnsEnable) {
        throw new Error("TUN 模式需要开启 DNS");
      }
      runtime.store.settings = incoming;
      emitState();
      return bootstrap();
    }
    case "set_mode": {
      await wait(140);
      const mode = String(a.mode);
      if (!["rule", "global", "direct"].includes(mode)) throw new Error("未知的代理模式");
      runtime.store.settings.mode = mode as AppSettings["mode"];
      emitState();
      return bootstrap();
    }
    case "save_rules": {
      await wait(360);
      const rules = (a.rules as string[])
        .flatMap((line) => line.split(/\r?\n/))
        .map((line) => line.trim())
        .filter((line) => line.length > 0 && !line.startsWith("#"));
      for (const line of rules) {
        if (line.toUpperCase().startsWith("MATCH,")) {
          throw new Error("自定义规则不能包含 MATCH，最终兜底规则由应用维护");
        }
        if (!line.includes(",")) throw new Error(`规则格式无效：${line}`);
      }
      runtime.store.settings.customRules = rules;
      emitState();
      return bootstrap();
    }
    case "set_system_proxy": {
      const enabled = Boolean(a.enabled);
      if (enabled && runtime.store.settings.tunEnabled) {
        throw new Error("TUN 模式已接管流量，请先关闭 TUN 模式");
      }
      if (enabled && !runtime.store.subscriptions.some((sub) => sub.enabled)) {
        throw new Error("请先添加并启用至少一条订阅");
      }
      await wait(300);
      runtime.store.settings.systemProxyEnabled = enabled;
      emitState();
      return bootstrap();
    }
    case "set_tun_enabled": {
      const enabled = Boolean(a.enabled);
      if (enabled && runtime.store.settings.systemProxyEnabled) {
        throw new Error("系统代理已开启，请先关闭系统代理，再开启 TUN 模式");
      }
      if (enabled && !runtime.store.subscriptions.some((sub) => sub.enabled)) {
        throw new Error("请先添加并启用至少一条订阅");
      }
      if (enabled) runtime.core.status = "starting";
      emitState();
      await wait(620);
      runtime.store.settings.tunEnabled = enabled;
      runtime.core = {
        status: "running",
        version: DEMO_CORE_VERSION,
        pid: 6420,
        message: null,
        privileged: enabled,
      };
      emitState();
      return bootstrap();
    }
    case "restart_core": {
      runtime.core.status = "starting";
      emitState();
      await wait(460);
      runtime.core.status = "running";
      runtime.core.message = null;
      runtime.core.version = DEMO_CORE_VERSION;
      emitState();
      return bootstrap();
    }
    case "update_geo":
      await wait(620);
      return null;
    case "export_backup":
      return null;
    case "import_backup":
      throw new Error("此环境不支持从路径导入");
    case "reset_app": {
      await wait(400);
      if (runtime.store.settings.systemProxyEnabled || runtime.store.settings.tunEnabled) {
        throw new Error("请先断开连接，再重置应用");
      }
      runtime.store = {
        version: 1,
        settings: clone(DEFAULT_SETTINGS),
        subscriptions: [],
      };
      runtime.proxyNow = "Auto";
      emitState();
      return bootstrap();
    }
    case "open_data_dir":
      return null;
    default:
      throw new Error(`未知命令：${command}`);
  }
}
