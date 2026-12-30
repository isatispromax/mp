import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  disable as disableAutostart,
  enable as enableAutostart,
  isEnabled as autostartIsEnabled,
} from "@tauri-apps/plugin-autostart";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  mockExportBackup,
  mockGetAutoLaunch,
  mockImportBackup,
  mockInvoke,
  mockListen,
  mockSetAutoLaunch,
} from "./mock";
import type { AppSettings, BackupFile, Bootstrap, PageId } from "./types";
import { errorMessage } from "./utils";

const params = new URLSearchParams(window.location.search);
const hasTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
export const IS_MOCK = params.get("mock") === "1" || (params.get("mock") !== "0" && !hasTauri);

export async function invokeCommand<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  if (IS_MOCK) return (await mockInvoke(command, args)) as T;
  return invoke<T>(command, args);
}

export function onEvent<T>(
  name: string,
  handler: (payload: T) => void,
): Promise<() => void> {
  if (IS_MOCK) {
    const unlisten = mockListen(name, (payload) => handler(payload as T));
    return Promise.resolve(unlisten);
  }
  return listen<T>(name, (event) => handler(event.payload));
}

export const appCommands = {
  getBootstrap: () => invokeCommand<Bootstrap>("get_bootstrap"),
  getClashBridgePort: () => invokeCommand<number>("get_clash_bridge_port"),
  previewSubscription: (url: string) =>
    invokeCommand<{
      upload?: number | null;
      download?: number | null;
      total?: number | null;
      expiresAt?: number | null;
      updatedAt: number;
    }>("preview_subscription", { url }),
  addSubscription: (name: string, url: string, updateIntervalMin: number | null) =>
    invokeCommand<Bootstrap>("add_subscription", {
      name,
      url,
      updateIntervalMin,
    }),
  updateSubscription: (
    id: string,
    name: string,
    url: string,
    autoUpdate: boolean,
    updateIntervalMin: number | null,
  ) =>
    invokeCommand<Bootstrap>("update_subscription", {
      id,
      name,
      url,
      autoUpdate,
      updateIntervalMin,
    }),
  setSubscriptionEnabled: (id: string, enabled: boolean) =>
    invokeCommand<Bootstrap>("set_subscription_enabled", { id, enabled }),
  setSubscriptionAutoUpdate: (id: string, autoUpdate: boolean) =>
    invokeCommand<Bootstrap>("set_subscription_auto_update", { id, autoUpdate }),
  deleteSubscription: (id: string) =>
    invokeCommand<Bootstrap>("delete_subscription", { id }),
  refreshSubscription: (id: string) =>
    invokeCommand<Bootstrap>("refresh_subscription", { id }),
  syncSubscriptions: () => invokeCommand<Bootstrap>("sync_subscriptions"),
  updateSettings: (settings: AppSettings) =>
    invokeCommand<Bootstrap>("update_settings", { settings }),
  setMode: (mode: AppSettings["mode"]) =>
    invokeCommand<Bootstrap>("set_mode", { mode }),
  saveRules: (rules: string[]) => invokeCommand<Bootstrap>("save_rules", { rules }),
  setSystemProxy: (enabled: boolean) =>
    invokeCommand<Bootstrap>("set_system_proxy", { enabled }),
  setTunEnabled: (enabled: boolean) =>
    invokeCommand<Bootstrap>("set_tun_enabled", { enabled }),
  restartCore: () => invokeCommand<Bootstrap>("restart_core"),
  updateGeo: () => invokeCommand<null>("update_geo"),
  resetApp: () => invokeCommand<Bootstrap>("reset_app"),
  openDataDir: () => invokeCommand<null>("open_data_dir"),
};

export async function getAutoLaunch(): Promise<boolean> {
  if (IS_MOCK) return mockGetAutoLaunch();
  try {
    return await autostartIsEnabled();
  } catch {
    return false;
  }
}

export async function setAutoLaunch(enabled: boolean): Promise<boolean> {
  if (IS_MOCK) return mockSetAutoLaunch(enabled);
  try {
    if (enabled) await enableAutostart();
    else await disableAutostart();
    return await autostartIsEnabled();
  } catch (error) {
    throw new Error(`无法修改开机启动设置：${errorMessage(error)}`);
  }
}

function todayStamp(): string {
  return new Date().toISOString().slice(0, 10);
}

export async function exportBackup(): Promise<boolean> {
  if (IS_MOCK) {
    const backup = mockExportBackup();
    const blob = new Blob([JSON.stringify(backup, null, 2)], { type: "application/json" });
    const link = document.createElement("a");
    link.href = URL.createObjectURL(blob);
    link.download = `MP-backup-${todayStamp()}.json`;
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 1000);
    return true;
  }
  const path = await saveDialog({
    title: "导出 MP 备份",
    defaultPath: `MP-backup-${todayStamp()}.json`,
    filters: [{ name: "MP 备份", extensions: ["json"] }],
  });
  if (!path) return false;
  await invokeCommand<null>("export_backup", { path });
  return true;
}

function pickMockBackupFile(): Promise<BackupFile | null> {
  return new Promise((resolve, reject) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = "application/json,.json";
    input.style.display = "none";
    input.addEventListener("change", async () => {
      const file = input.files?.[0];
      input.remove();
      if (!file) {
        resolve(null);
        return;
      }
      try {
        resolve(JSON.parse(await file.text()) as BackupFile);
      } catch {
        reject(new Error("备份文件格式无效"));
      }
    });
    document.body.appendChild(input);
    input.click();
  });
}

export async function importBackup(): Promise<Bootstrap | null> {
  if (IS_MOCK) {
    const raw = await pickMockBackupFile();
    if (!raw) return null;
    return (await mockImportBackup(raw)) as Bootstrap;
  }
  const selected = await openDialog({
    title: "选择 MP 备份",
    multiple: false,
    directory: false,
    filters: [{ name: "MP 备份", extensions: ["json"] }],
  });
  if (!selected || Array.isArray(selected)) return null;
  return invokeCommand<Bootstrap>("import_backup", { path: selected });
}

export function subscribeNavigate(handler: (page: PageId) => void): Promise<() => void> {
  return onEvent<PageId>("navigate", handler);
}
