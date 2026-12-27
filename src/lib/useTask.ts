import { useCallback, useState } from "react";
import { useApp } from "../state/AppContext";
import type { Bootstrap } from "./types";
import { errorMessage } from "./utils";

interface TaskOptions<T> {
  success?: string;
  errorTitle?: string;
  onSuccess?: (result: T) => void;
  silentSuccess?: boolean;
}

function isBootstrap(value: unknown): value is Bootstrap {
  return Boolean(
    value &&
      typeof value === "object" &&
      "store" in value &&
      "core" in value,
  );
}

export function useTask() {
  const { applyBootstrap, notify } = useApp();
  const [busy, setBusy] = useState<string | null>(null);

  const run = useCallback(
    async <T,>(
      key: string,
      task: () => Promise<T>,
      options: TaskOptions<T> = {},
    ): Promise<T | undefined> => {
      setBusy(key);
      try {
        const result = await task();
        if (isBootstrap(result)) applyBootstrap(result);
        options.onSuccess?.(result);
        if (options.success && !options.silentSuccess) {
          notify({ tone: "success", title: options.success });
        }
        return result;
      } catch (error) {
        notify({
          tone: "error",
          title: options.errorTitle ?? "操作未完成",
          detail: errorMessage(error),
        });
        return undefined;
      } finally {
        setBusy((current) => (current === key ? null : current));
      }
    },
    [applyBootstrap, notify],
  );

  return { busy, run };
}
