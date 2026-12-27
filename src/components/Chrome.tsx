import {
  CircleCheck,
  CircleX,
  Info,
  TriangleAlert,
  X,
} from "lucide-react";
import { useApp } from "../state/AppContext";
import type { PageId } from "../lib/types";
import { cn, modeLabel } from "../lib/utils";
import { Badge, Button, Modal } from "./ui";

const PAGE_TITLES: Record<PageId, string> = {
  dashboard: "总览",
  nodes: "节点",
  subscriptions: "订阅",
  rules: "规则",
  connections: "连接",
  logs: "日志",
  settings: "设置",
};

export function TopBar() {
  const { page, core, settings, connected, clashError } = useApp();
  const hasError = core.status === "error" || Boolean(clashError);
  return (
    <header className="topbar" data-tauri-drag-region>
      <div className="topbar-left" data-tauri-drag-region>
        <span className="topbar-page" data-tauri-drag-region>
          {PAGE_TITLES[page]}
        </span>
      </div>
      <div className="topbar-right">
        <span className="topbar-chip topbar-chip-quiet">{modeLabel(settings.mode)}</span>
        {hasError ? (
          <Badge tone="danger" dot>
            引擎异常
          </Badge>
        ) : core.status === "starting" ? (
          <Badge tone="warning" dot>
            正在启动
          </Badge>
        ) : connected ? (
          <Badge tone="lime" dot>
            {settings.tunEnabled ? "TUN 已接管" : "系统代理已接管"}
          </Badge>
        ) : (
          <Badge tone="outline" dot>
            待命
          </Badge>
        )}
      </div>
    </header>
  );
}

export function ToastStack() {
  const { toasts, dismissToast } = useApp();
  return (
    <div className="toast-stack" aria-live="polite">
      {toasts.map((toast) => {
        const Icon =
          toast.tone === "success"
            ? CircleCheck
            : toast.tone === "error"
              ? TriangleAlert
              : Info;
        return (
          <div key={toast.id} className={cn("toast", `toast-${toast.tone}`)}>
            <div className="toast-icon">
              <Icon size={18} />
            </div>
            <div className="toast-copy">
              <div className="toast-title">{toast.title}</div>
              {toast.detail && <div className="toast-detail">{toast.detail}</div>}
            </div>
            <button
              type="button"
              className="icon-btn toast-close"
              onClick={() => dismissToast(toast.id)}
              aria-label="关闭通知"
            >
              <X size={15} />
            </button>
          </div>
        );
      })}
    </div>
  );
}

export function ExitGuard() {
  const { exitError, dismissExitError, setPage } = useApp();
  return (
    <Modal
      open={Boolean(exitError)}
      onClose={dismissExitError}
      title="退出被中断"
      description="应用还不能安全退出。"
      footer={
        <>
          <Button variant="secondary" onClick={dismissExitError}>
            知道了
          </Button>
          <Button
            variant="primary"
            onClick={() => {
              dismissExitError();
              setPage("settings");
            }}
          >
            前往设置
          </Button>
        </>
      }
    >
      <div className="exit-block">
        <div className="exit-block-icon">
          <CircleX size={22} />
        </div>
        <p>{exitError}</p>
        <p className="exit-block-hint">
          {exitError?.includes("后台操作")
            ? "请等待订阅更新或内核启动完成后再退出。"
            : "请先在设置中关闭系统代理或 TUN 模式，或允许管理员授权，然后再次退出。"}
        </p>
      </div>
    </Modal>
  );
}
