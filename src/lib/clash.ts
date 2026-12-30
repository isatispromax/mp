import { IS_MOCK } from "./bridge";
import {
  mockClashRequest,
  mockSubscribeConnections,
  mockSubscribeLogs,
  mockSubscribeTraffic,
} from "./mock";
import type {
  AppSettings,
  ClashConnection,
  ClashProvider,
  ClashProxy,
  ClashRule,
  ConnectionsSnapshot,
  LogEvent,
  TrafficSample,
} from "./types";

let httpBase = "";
let wsBase = "";
let controllerSecret = "";
let mockMode = IS_MOCK;

export function configureClash(settings: AppSettings, bridgePort?: number): void {
  if (bridgePort && bridgePort > 0) {
    httpBase = `http://127.0.0.1:${bridgePort}`;
    wsBase = `ws://127.0.0.1:${bridgePort}`;
  } else {
    httpBase = "";
    wsBase = "";
  }
  controllerSecret = settings.controllerSecret;
  mockMode = IS_MOCK;
}

interface RequestOptions {
  method?: string;
  body?: unknown;
  timeoutMs?: number;
}

async function clashRequest<T>(path: string, options: RequestOptions = {}): Promise<T> {
  const method = options.method ?? "GET";
  if (mockMode) {
    return (await mockClashRequest(method, path, options.body)) as T;
  }
  if (!httpBase) throw new Error("内核控制桥尚未就绪");
  const controller = new AbortController();
  const timeout = window.setTimeout(() => controller.abort(), options.timeoutMs ?? 15_000);
  try {
    const response = await fetch(`${httpBase}${path}`, {
      method,
      headers: {
        Authorization: `Bearer ${controllerSecret}`,
        ...(options.body !== undefined ? { "Content-Type": "application/json" } : {}),
      },
      body: options.body !== undefined ? JSON.stringify(options.body) : undefined,
      signal: controller.signal,
    });
    if (!response.ok) {
      let detail = "";
      try {
        const json = (await response.json()) as { message?: string };
        detail = json.message ?? "";
      } catch {
        detail = "";
      }
      throw new Error(`内核接口返回 ${response.status}${detail ? `：${detail}` : ""}`);
    }
    if (response.status === 204) return undefined as T;
    const text = await response.text();
    return (text ? JSON.parse(text) : undefined) as T;
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") {
      throw new Error("内核控制接口请求超时");
    }
    if (error instanceof Error && (error.message.startsWith("内核接口返回") || error.message.includes("解析"))) {
      throw error;
    }
    throw new Error("内核控制接口暂时不可用");
  } finally {
    window.clearTimeout(timeout);
  }
}

export const clashApi = {
  async getProxies(): Promise<Record<string, ClashProxy>> {
    const response = await clashRequest<{ proxies: Record<string, ClashProxy> }>("/proxies");
    return response.proxies;
  },
  async getProviders(): Promise<Record<string, ClashProvider>> {
    const response = await clashRequest<{ providers: Record<string, ClashProvider> }>(
      "/providers/proxies",
    );
    return response.providers;
  },
  async getRules(): Promise<ClashRule[]> {
    const response = await clashRequest<{ rules: ClashRule[] }>("/rules");
    return response.rules ?? [];
  },
  async getConnections(): Promise<ConnectionsSnapshot> {
    return clashRequest<ConnectionsSnapshot>("/connections");
  },
  async selectProxy(group: string, name: string): Promise<void> {
    await clashRequest<void>(`/proxies/${encodeURIComponent(group)}`, {
      method: "PUT",
      body: { name },
    });
  },
  async testProvider(providerId: string, testUrl: string, timeout = 5000): Promise<void> {
    await clashRequest<void>(
      `/providers/proxies/${encodeURIComponent(providerId)}/healthcheck?url=${encodeURIComponent(testUrl)}&timeout=${timeout}`,
      { method: "GET", timeoutMs: 25_000 },
    );
  },
  async closeConnection(id: string): Promise<void> {
    await clashRequest<void>(`/connections/${encodeURIComponent(id)}`, { method: "DELETE" });
  },
  async closeAllConnections(): Promise<void> {
    await clashRequest<void>("/connections", { method: "DELETE" });
  },
  async patchConfig(patch: Record<string, unknown>): Promise<void> {
    await clashRequest<void>("/configs", { method: "PATCH", body: patch });
  },
};

function buildWebSocketUrl(path: string): string {
  const separator = path.includes("?") ? "&" : "?";
  return `${wsBase}${path}${separator}token=${encodeURIComponent(controllerSecret)}`;
}

function connectStream(
  path: string,
  onMessage: (data: unknown) => void,
  onStatus?: (connected: boolean) => void,
): () => void {
  if (!wsBase) {
    onStatus?.(false);
    return () => {};
  }
  let stopped = false;
  let socket: WebSocket | null = null;
  let retryTimer: number | undefined;
  const connect = () => {
    if (stopped) return;
    try {
      socket = new WebSocket(buildWebSocketUrl(path));
    } catch {
      onStatus?.(false);
      retryTimer = window.setTimeout(connect, 1500);
      return;
    }
    socket.onopen = () => onStatus?.(true);
    socket.onmessage = (event) => {
      try {
        onMessage(JSON.parse(String(event.data)));
      } catch {
        // Ignore malformed frames; the next snapshot will resync the view.
      }
    };
    socket.onerror = () => socket?.close();
    socket.onclose = () => {
      onStatus?.(false);
      if (!stopped) retryTimer = window.setTimeout(connect, 1500);
    };
  };
  connect();
  return () => {
    stopped = true;
    if (retryTimer !== undefined) window.clearTimeout(retryTimer);
    socket?.close();
  };
}

export function subscribeTraffic(
  onSample: (sample: TrafficSample) => void,
  onStatus?: (connected: boolean) => void,
): () => void {
  if (mockMode) {
    onStatus?.(true);
    return mockSubscribeTraffic(onSample);
  }
  return connectStream("/traffic", (data) => {
    const sample = data as TrafficSample;
    if (typeof sample.down === "number" && typeof sample.up === "number") onSample(sample);
  }, onStatus);
}

export function subscribeLogs(
  level: string,
  onEvent: (event: LogEvent) => void,
  onStatus?: (connected: boolean) => void,
): () => void {
  if (mockMode) {
    onStatus?.(true);
    return mockSubscribeLogs(onEvent);
  }
  return connectStream(`/logs?level=${encodeURIComponent(level)}`, (data) => {
    const event = data as LogEvent;
    if (typeof event.payload === "string") onEvent(event);
  }, onStatus);
}

export function subscribeConnections(
  onSnapshot: (snapshot: ConnectionsSnapshot) => void,
  intervalMs = 1500,
  onStatus?: (connected: boolean) => void,
): () => void {
  if (mockMode) {
    onStatus?.(true);
    return mockSubscribeConnections(onSnapshot);
  }
  return connectStream(`/connections?interval=${intervalMs}`, (data) => {
    const snapshot = data as ConnectionsSnapshot;
    if (snapshot && typeof snapshot === "object" && "downloadTotal" in snapshot) {
      onSnapshot({
        ...snapshot,
        connections: Array.isArray(snapshot.connections) ? snapshot.connections : [],
      });
    }
  }, onStatus);
}

export type { ClashConnection };
