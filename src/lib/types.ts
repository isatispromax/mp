export type ThemePreference = "system" | "light" | "dark";
export type ProxyMode = "rule" | "global" | "direct";
export type CoreStatus = "stopped" | "starting" | "running" | "stopping" | "error";
export type PageId =
  | "dashboard"
  | "nodes"
  | "subscriptions"
  | "rules"
  | "connections"
  | "logs"
  | "settings";

export interface AppSettings {
  theme: ThemePreference;
  mixedPort: number;
  controllerPort: number;
  allowLan: boolean;
  ipv6: boolean;
  mode: ProxyMode;
  systemProxyEnabled: boolean;
  systemProxyBypass: string[];
  tunEnabled: boolean;
  tunStack: "gvisor" | "system" | "mixed";
  tunAutoRoute: boolean;
  tunAutoDetectInterface: boolean;
  tunStrictRoute: boolean;
  tunDnsHijack: boolean;
  tunMtu: number;
  dnsEnable: boolean;
  dnsMode: "fake-ip" | "redir-host";
  dnsIpv6: boolean;
  fakeIpRange: string;
  nameservers: string[];
  defaultNameservers: string[];
  testUrl: string;
  logLevel: "debug" | "info" | "warning" | "error" | "silent";
  sniffing: boolean;
  findProcess: boolean;
  closeToTray: boolean;
  autoLaunch: boolean;
  launchMinimized: boolean;
  customRules: string[];
  subscriptionIntervalMin: number;
  controllerSecret: string;
}

export interface Subscription {
  id: string;
  name: string;
  url: string;
  enabled: boolean;
  autoUpdate: boolean;
  updateIntervalMin?: number | null;
  createdAt: number;
  updatedAt?: number | null;
  nodeCount?: number | null;
  upload?: number | null;
  download?: number | null;
  total?: number | null;
  expiresAt?: number | null;
}

export interface AppStore {
  version: number;
  settings: AppSettings;
  subscriptions: Subscription[];
}

export interface CoreSnapshot {
  status: CoreStatus | string;
  version?: string | null;
  pid?: number | null;
  message?: string | null;
  privileged: boolean;
}

export interface Bootstrap {
  store: AppStore;
  core: CoreSnapshot;
  appVersion: string;
  dataDir: string;
  platform: string;
}

export interface SubscriptionPreview {
  upload?: number | null;
  download?: number | null;
  total?: number | null;
  expiresAt?: number | null;
  updatedAt: number;
}

export interface DelaySample {
  time: string;
  delay: number;
}

export interface ClashProxy {
  name: string;
  type: string;
  now?: string;
  all?: string[];
  history?: DelaySample[];
  alive?: boolean;
  udp?: boolean;
}

export interface ClashProvider {
  name?: string;
  vehicleType?: string;
  proxies?: ClashProxy[];
  updatedAt?: string;
  subscriptionInfo?: {
    Upload?: number;
    Download?: number;
    Total?: number;
    Expire?: number;
  };
}

export interface ClashRule {
  index: number;
  type: string;
  payload: string;
  proxy: string;
  size?: number;
  extra?: {
    disabled?: boolean;
    hitCount?: number;
    hitAt?: string;
    missCount?: number;
    missAt?: string;
  };
}

export interface ClashConnection {
  id: string;
  metadata: {
    network?: string;
    type?: string;
    host?: string;
    destinationIP?: string;
    destinationPort?: string;
    sourceIP?: string;
    sourcePort?: string;
    processPath?: string;
    process?: string;
    sniffHost?: string;
    rule?: string;
    rulePayload?: string;
  };
  upload: number;
  download: number;
  start: string;
  chains: string[];
  rule: string;
  rulePayload?: string;
}

export interface ConnectionsSnapshot {
  downloadTotal: number;
  uploadTotal: number;
  connections: ClashConnection[];
  memory?: number;
}

export interface TrafficSample {
  up: number;
  down: number;
  upTotal?: number;
  downTotal?: number;
}

export interface LogEvent {
  type?: string;
  payload: string;
}

export interface NodeItem {
  name: string;
  displayName: string;
  sourceName: string;
  protocol: string;
  protocolLabel: string;
  delay: number | null;
  alive: boolean;
  providerId: string;
  raw: ClashProxy;
}

export interface ToastMessage {
  id: number;
  tone: "success" | "error" | "info";
  title: string;
  detail?: string;
}

export interface BackupFile {
  app: "MP";
  version: number;
  store: AppStore;
}
