import { useEffect, useState } from "react";
import { subscribeConnections } from "./clash";
import type { ConnectionsSnapshot } from "./types";

export function useConnections(enabled: boolean, intervalMs = 1500) {
  const [snapshot, setSnapshot] = useState<ConnectionsSnapshot | null>(null);
  const [connected, setConnected] = useState(false);

  useEffect(() => {
    if (!enabled) {
      setSnapshot(null);
      setConnected(false);
      return;
    }
    const unsubscribe = subscribeConnections(setSnapshot, intervalMs, setConnected);
    return unsubscribe;
  }, [enabled, intervalMs]);

  return { snapshot, connected };
}
