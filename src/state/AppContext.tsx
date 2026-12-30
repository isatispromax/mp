import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { appCommands, getAutoLaunch, onEvent, setAutoLaunch } from "../lib/bridge";
import { clashApi, configureClash, subscribeTraffic } from "../lib/clash";
import type {
  AppSettings,
  Bootstrap,
  ClashProvider,
  ClashProxy,
  CoreSnapshot,
  NodeItem,
  PageId,
  Subscription,
  ToastMessage,
  TrafficSample,
} from "../lib/types";
import { deriveNodes, errorMessage, resolveExit } from "../lib/utils";
import { BrandMark } from "../components/Brand";

interface AppContextValue {
  bootstrap: Bootstrap;
  settings: AppSettings;
  subscriptions: Subscription[];
  core: CoreSnapshot;
  running: boolean;
  connected: boolean;
  resolvedTheme: "light" | "dark";
  page: PageId;
  setPage: (page: PageId) => void;
  proxies: Record<string, ClashProxy>;
  providers: Record<string, ClashProvider>;
  nodes: NodeItem[];
  exitNode: string | null;
  clashError: string | null;
  refreshClash: () => Promise<void>;
  trafficSamples: TrafficSample[];
  trafficLatest: TrafficSample | null;
  trafficConnected: boolean;
  autoLaunch: boolean;
  updateAutoLaunch: (enabled: boolean) => Promise<boolean>;
  applyBootstrap: (next: Bootstrap) => void;
  notify: (toast: Omit<ToastMessage, "id">) => void;
  toasts: ToastMessage[];
  dismissToast: (id: number) => void;
  exitError: string | null;
  dismissExitError: () => void;
}

const AppContext = createContext<AppContextValue | null>(null);

export function useApp(): AppContextValue {
  const value = useContext(AppContext);
  if (!value) throw new Error("useApp must be used inside AppProvider");
  return value;
}

function BootScreen({
  error,
  onRetry,
}: {
  error?: string;
  onRetry?: () => void;
}) {
  return (
    <div className="boot-screen">
      <div className="boot-card">
        <div className="boot-mark">
          <BrandMark size={72} />
        </div>
        <div className="boot-title">MP</div>
        {error ? (
          <>
            <p className="boot-error">{error}</p>
            <button type="button" className="btn btn-primary" onClick={onRetry}>
              重新加载
            </button>
          </>
        ) : (
          <div className="boot-loading">
            <span className="spinner" />
            <span>正在准备代理引擎…</span>
          </div>
        )}
      </div>
    </div>
  );
}

let toastCounter = 0;

export function AppProvider({ children }: { children: ReactNode }) {
  const [bootstrap, setBootstrap] = useState<Bootstrap | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [page, setPageState] = useState<PageId>("dashboard");
  const [proxies, setProxies] = useState<Record<string, ClashProxy>>({});
  const [providers, setProviders] = useState<Record<string, ClashProvider>>({});
  const [clashError, setClashError] = useState<string | null>(null);
  const [trafficSamples, setTrafficSamples] = useState<TrafficSample[]>([]);
  const [trafficLatest, setTrafficLatest] = useState<TrafficSample | null>(null);
  const [trafficConnected, setTrafficConnected] = useState(false);
  const [toasts, setToasts] = useState<ToastMessage[]>([]);
  const [exitError, setExitError] = useState<string | null>(null);
  const [autoLaunch, setAutoLaunchState] = useState(false);
  const [systemDark, setSystemDark] = useState(
    () => window.matchMedia("(prefers-color-scheme: dark)").matches,
  );
  const toastTimers = useRef<number[]>([]);
  const bridgePortRef = useRef<number | null>(null);

  const applyBootstrap = useCallback((next: Bootstrap) => {
    if (bridgePortRef.current === null) return;
    configureClash(next.store.settings, bridgePortRef.current ?? undefined);
    setBootstrap(next);
    setLoadError(null);
  }, []);

  const dismissToast = useCallback((id: number) => {
    setToasts((current) => current.filter((toast) => toast.id !== id));
  }, []);

  const notify = useCallback(
    (toast: Omit<ToastMessage, "id">) => {
      toastCounter += 1;
      const id = toastCounter;
      setToasts((current) => [...current.slice(-3), { ...toast, id }]);
      const timer = window.setTimeout(
        () => setToasts((current) => current.filter((item) => item.id !== id)),
        toast.tone === "error" ? 8000 : 4500,
      );
      toastTimers.current.push(timer);
    },
    [],
  );

  const loadBootstrap = useCallback(async () => {
    try {
      const [next, port] = await Promise.all([
        appCommands.getBootstrap(),
        appCommands.getClashBridgePort(),
      ]);
      bridgePortRef.current = port;
      applyBootstrap(next);
      const auto = await getAutoLaunch();
      setAutoLaunchState(auto);
    } catch (error) {
      setLoadError(errorMessage(error));
    }
  }, [applyBootstrap]);

  useEffect(() => {
    void loadBootstrap();
  }, [loadBootstrap]);

  useEffect(() => {
    const unlisteners: Array<() => void> = [];
    let stopped = false;
    const register = async () => {
      const entries = await Promise.all([
        onEvent<Bootstrap>("state-changed", (next) => applyBootstrap(next)),
        onEvent<PageId>("navigate", (nextPage) => setPageState(nextPage)),
        onEvent<string>("action-error", (message) =>
          notify({ tone: "error", title: "操作未完成", detail: message }),
        ),
        onEvent<string>("exit-blocked", (message) => setExitError(message)),
      ]);
      if (stopped) entries.forEach((unlisten) => unlisten());
      else unlisteners.push(...entries);
    };
    void register();
    return () => {
      stopped = true;
      unlisteners.forEach((unlisten) => unlisten());
    };
  }, [applyBootstrap, notify]);

  useEffect(
    () => () => {
      toastTimers.current.forEach((timer) => window.clearTimeout(timer));
    },
    [],
  );

  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = (event: MediaQueryListEvent) => setSystemDark(event.matches);
    media.addEventListener("change", onChange);
    return () => media.removeEventListener("change", onChange);
  }, []);

  const preference = bootstrap?.store.settings.theme ?? "system";
  const resolvedTheme: "light" | "dark" =
    preference === "system" ? (systemDark ? "dark" : "light") : preference;
  useEffect(() => {
    document.documentElement.dataset.theme = resolvedTheme;
    document.documentElement.style.colorScheme = resolvedTheme;
  }, [resolvedTheme]);

  const running = bootstrap?.core.status === "running";
  const settings = bootstrap?.store.settings;
  const controllerPort = settings?.controllerPort;
  const controllerSecret = settings?.controllerSecret;

  const refreshClash = useCallback(async () => {
    if (!running) return;
    try {
      const [nextProxies, nextProviders] = await Promise.all([
        clashApi.getProxies(),
        clashApi.getProviders(),
      ]);
      setProxies(nextProxies);
      setProviders(nextProviders);
      setClashError(null);
    } catch (error) {
      setClashError(errorMessage(error));
    }
  }, [running]);

  useEffect(() => {
    if (!running) {
      setProxies({});
      setProviders({});
      setClashError(null);
      return;
    }
    let cancelled = false;
    let inFlight = false;
    const tick = async () => {
      if (inFlight || cancelled) return;
      inFlight = true;
      try {
        const [nextProxies, nextProviders] = await Promise.all([
          clashApi.getProxies(),
          clashApi.getProviders(),
        ]);
        if (cancelled) return;
        setProxies(nextProxies);
        setProviders(nextProviders);
        setClashError(null);
      } catch (error) {
        if (!cancelled) setClashError(errorMessage(error));
      } finally {
        inFlight = false;
      }
    };
    void tick();
    const interval = window.setInterval(() => void tick(), 3000);
    return () => {
      cancelled = true;
      window.clearInterval(interval);
    };
  }, [running, controllerPort, controllerSecret]);

  useEffect(() => {
    if (!running) {
      setTrafficConnected(false);
      setTrafficSamples([]);
      setTrafficLatest(null);
      return;
    }
    setTrafficSamples([]);
    setTrafficLatest(null);
    const unsubscribe = subscribeTraffic(
      (sample) => {
        setTrafficLatest(sample);
        setTrafficSamples((current) => [...current.slice(-59), sample]);
      },
      setTrafficConnected,
    );
    return unsubscribe;
  }, [running, controllerPort, controllerSecret]);

  const enabledCount = bootstrap?.store.subscriptions.filter((sub) => sub.enabled).length ?? 0;
  useEffect(() => {
    if (!running || enabledCount === 0) return;
    let cancelled = false;
    const sync = async () => {
      try {
        const next = await appCommands.syncSubscriptions();
        if (!cancelled) applyBootstrap(next);
      } catch {
        // Usage metadata is optional; node operations do not depend on it.
      }
    };
    const first = window.setTimeout(() => void sync(), 2800);
    const interval = window.setInterval(() => void sync(), 60_000);
    return () => {
      cancelled = true;
      window.clearTimeout(first);
      window.clearInterval(interval);
    };
  }, [running, enabledCount, applyBootstrap]);

  const updateAutoLaunch = useCallback(
    async (enabled: boolean) => {
      const actual = await setAutoLaunch(enabled);
      setAutoLaunchState(actual);
      return actual;
    },
    [],
  );

  const nodes = useMemo(
    () => deriveNodes(providers, bootstrap?.store.subscriptions ?? []),
    [providers, bootstrap?.store.subscriptions],
  );
  const exitNode = useMemo(
    () => (settings?.mode === "direct" ? "DIRECT" : resolveExit(proxies)),
    [proxies, settings?.mode],
  );
  const connected = Boolean(settings?.systemProxyEnabled || settings?.tunEnabled);

  const setPage = useCallback((next: PageId) => {
    setPageState(next);
  }, []);

  const dismissExitError = useCallback(() => setExitError(null), []);

  const value = useMemo<AppContextValue | null>(() => {
    if (!bootstrap) return null;
    return {
      bootstrap,
      settings: bootstrap.store.settings,
      subscriptions: bootstrap.store.subscriptions,
      core: bootstrap.core,
      running,
      connected,
      resolvedTheme,
      page,
      setPage,
      proxies,
      providers,
      nodes,
      exitNode,
      clashError,
      refreshClash,
      trafficSamples,
      trafficLatest,
      trafficConnected,
      autoLaunch,
      updateAutoLaunch,
      applyBootstrap,
      notify,
      toasts,
      dismissToast,
      exitError,
      dismissExitError,
    };
  }, [
    bootstrap,
    running,
    connected,
    resolvedTheme,
    page,
    setPage,
    proxies,
    providers,
    nodes,
    exitNode,
    clashError,
    refreshClash,
    trafficSamples,
    trafficLatest,
    trafficConnected,
    autoLaunch,
    updateAutoLaunch,
    applyBootstrap,
    notify,
    toasts,
    dismissToast,
    exitError,
    dismissExitError,
  ]);

  if (!value) {
    return <BootScreen error={loadError ?? undefined} onRetry={() => void loadBootstrap()} />;
  }

  return (
    <AppContext.Provider value={value}>
      {children}
    </AppContext.Provider>
  );
}
