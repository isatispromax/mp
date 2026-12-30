import {
  Cable,
  LayoutDashboard,
  Rss,
  ScrollText,
  Settings2,
  Waypoints,
  GitBranch,
  type LucideIcon,
} from "lucide-react";
import { useApp } from "../state/AppContext";
import type { PageId } from "../lib/types";
import { cn, coreLabel } from "../lib/utils";
import { BrandMark } from "./Brand";

interface NavItem {
  id: PageId;
  label: string;
  icon: LucideIcon;
  badge?: string | number;
}

const NAV_GROUPS: Array<{ label: string; items: NavItem[] }> = [
  {
    label: "工作台",
    items: [
      { id: "dashboard", label: "总览", icon: LayoutDashboard },
      { id: "nodes", label: "节点", icon: Waypoints },
    ],
  },
  {
    label: "配置",
    items: [
      { id: "subscriptions", label: "订阅", icon: Rss },
      { id: "rules", label: "规则", icon: GitBranch },
    ],
  },
  {
    label: "观测",
    items: [
      { id: "connections", label: "连接", icon: Cable },
      { id: "logs", label: "日志", icon: ScrollText },
    ],
  },
];

export function Sidebar() {
  const {
    bootstrap,
    settings,
    subscriptions,
    nodes,
    core,
    connected,
    page,
    setPage,
  } = useApp();

  const statusTone =
    core.status === "running"
      ? "online"
      : core.status === "starting" || core.status === "stopping"
        ? "pending"
        : "offline";
  const statusLabel =
    core.status === "running"
      ? "内核运行中"
      : core.status === "starting"
        ? "内核启动中"
        : core.status === "stopping"
          ? "内核停止中"
          : core.status === "error"
            ? "内核异常"
            : "内核未运行";
  const takeoverLabel = connected ? coreLabel(settings) : "等待连接";
  const version = core.version?.replace(/^v/, "") ?? "—";

  return (
    <aside className="sidebar">
      <div className="sidebar-drag" data-tauri-drag-region />
      <div className="sidebar-brand" data-tauri-drag-region="deep">
        <BrandMark size={38} />
        <div>
          <div className="brand-name">MP</div>
          <div className="brand-caption">代理控制台</div>
        </div>
      </div>

      <nav className="sidebar-nav" aria-label="主导航">
        {NAV_GROUPS.map((group) => (
          <div className="nav-group" key={group.label}>
            <div className="nav-label">{group.label}</div>
            {group.items.map((item) => {
              const Icon = item.icon;
              const active = page === item.id;
              const count =
                item.id === "subscriptions"
                  ? subscriptions.length
                  : item.id === "nodes"
                    ? nodes.length
                    : undefined;
              return (
                <button
                  type="button"
                  key={item.id}
                  className={cn("nav-item", active && "is-active")}
                  onClick={() => setPage(item.id)}
                  aria-current={active ? "page" : undefined}
                >
                  <Icon size={18} strokeWidth={1.9} aria-hidden="true" />
                  <span className="nav-text">{item.label}</span>
                  {count !== undefined && count > 0 && (
                    <span className="nav-count">{count}</span>
                  )}
                  {active && <span className="nav-active-dot" aria-hidden="true" />}
                </button>
              );
            })}
          </div>
        ))}
      </nav>

      <div className="sidebar-bottom">
        <button
          type="button"
          className={cn("nav-item", page === "settings" && "is-active")}
          onClick={() => setPage("settings")}
          aria-current={page === "settings" ? "page" : undefined}
        >
          <Settings2 size={18} strokeWidth={1.9} aria-hidden="true" />
          <span className="nav-text">设置</span>
          {page === "settings" && <span className="nav-active-dot" aria-hidden="true" />}
        </button>

        <div className={cn("engine-card", `tone-${statusTone}`)}>
          <div className="engine-top">
            <span className={cn("status-dot", `dot-${statusTone}`)} />
            <span className="engine-title">{statusLabel}</span>
            <span className="engine-version">v{version}</span>
          </div>
          <div className="engine-sub">{takeoverLabel}</div>
          <div className="engine-foot">
            <span>{bootstrap.appVersion ? `MP ${bootstrap.appVersion}` : "MP"}</span>
            <span>本地</span>
          </div>
        </div>
      </div>
    </aside>
  );
}
