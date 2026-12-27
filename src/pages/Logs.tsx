import { useEffect, useMemo, useRef, useState } from "react";
import {
  Copy,
  Pause,
  Play,
  ScrollText,
  Search,
  Trash2,
  X,
} from "lucide-react";
import { invokeCommand } from "../lib/bridge";
import { subscribeLogs } from "../lib/clash";
import type { LogEvent } from "../lib/types";
import { cn } from "../lib/utils";
import { useApp } from "../state/AppContext";
import {
  Badge,
  Button,
  Card,
  Input,
  PageHeader,
  Segmented,
  Spinner,
} from "../components/ui";

type LogLevel = "debug" | "info" | "warning" | "error";

interface LogLine {
  id: number;
  time: string;
  level: LogLevel;
  message: string;
  raw: string;
}

const LEVEL_OPTIONS: Array<{ value: LogLevel; label: string }> = [
  { value: "debug", label: "调试" },
  { value: "info", label: "信息" },
  { value: "warning", label: "警告" },
  { value: "error", label: "错误" },
];

const LEVEL_RANK: Record<LogLevel, number> = {
  debug: 0,
  info: 1,
  warning: 2,
  error: 3,
};

let nextLogId = 0;

function normalizeLevel(raw: string): LogLevel {
  const value = raw.toLowerCase();
  if (value.startsWith("warn")) return "warning";
  if (value.startsWith("err") || value === "fatal") return "error";
  if (value.startsWith("debug")) return "debug";
  return "info";
}

function parseLog(raw: string): LogLine {
  nextLogId += 1;
  const levelMatch = raw.match(/level=("?)([a-zA-Z]+)\1/);
  const level = normalizeLevel(levelMatch?.[2] ?? "info");
  const timeMatch = raw.match(/time="([^"]+)"/) ?? raw.match(/^(\d{4}-\d{2}-\d{2}[^ ]*)/);
  let time = "";
  if (timeMatch?.[1]) {
    const parsed = new Date(timeMatch[1]);
    time = Number.isNaN(parsed.getTime())
      ? timeMatch[1].slice(11, 19)
      : parsed.toLocaleTimeString("zh-CN", { hour12: false });
  } else {
    time = new Date().toLocaleTimeString("zh-CN", { hour12: false });
  }
  const msgMatch = raw.match(/msg="((?:[^"\\]|\\.)*)"/);
  const message = msgMatch?.[1]
    ? msgMatch[1].replace(/\\"/g, '"').replace(/\\n/g, " ")
    : raw.replace(/^time="[^"]+"\s*/, "").replace(/^level=\w+\s*/, "").replace(/^msg=/, "");
  return { id: nextLogId, time, level, message, raw };
}

export function LogsPage() {
  const { running, settings, core, notify } = useApp();
  const [level, setLevel] = useState<LogLevel>("info");
  const [query, setQuery] = useState("");
  const [logs, setLogs] = useState<LogLine[]>([]);
  const [connected, setConnected] = useState(false);
  const [paused, setPaused] = useState(false);
  const [pendingCount, setPendingCount] = useState(0);
  const [follow, setFollow] = useState(true);
  const pausedRef = useRef(false);
  const pendingRef = useRef<LogLine[]>([]);
  const viewportRef = useRef<HTMLDivElement | null>(null);
  const levelRef = useRef<LogLevel>(level);

  useEffect(() => {
    pausedRef.current = paused;
  }, [paused]);

  useEffect(() => {
    levelRef.current = level;
  }, [level]);

  const appendLogs = (incoming: LogLine[]) => {
    if (incoming.length === 0) return;
    setLogs((current) => [...current, ...incoming].slice(-1500));
  };

  useEffect(() => {
    if (!running) {
      setLogs([]);
      setConnected(false);
      return;
    }
    let cancelled = false;
    invokeCommand<string[]>("get_core_logs")
      .then((lines) => {
        if (cancelled || lines.length === 0) return;
        setLogs((current) => {
          if (current.length > 0) return current;
          return lines.map((line) => parseLog(line)).slice(-300);
        });
      })
      .catch(() => undefined);

    const unsubscribe = subscribeLogs(
      level,
      (event: LogEvent) => {
        const line = parseLog(event.payload);
        if (pausedRef.current) {
          pendingRef.current = [...pendingRef.current.slice(-1499), line];
          setPendingCount(pendingRef.current.length);
          return;
        }
        setLogs((current) => [...current, line].slice(-1500));
      },
      setConnected,
    );
    return () => {
      cancelled = true;
      unsubscribe();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [running, level, settings.controllerPort, settings.controllerSecret]);

  useEffect(() => {
    if (paused || pendingRef.current.length === 0) return;
    const pending = pendingRef.current;
    pendingRef.current = [];
    setPendingCount(0);
    appendLogs(pending);
  }, [paused]);

  const filteredLogs = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return logs.filter((line) => {
      if (LEVEL_RANK[line.level] < LEVEL_RANK[level]) return false;
      if (!needle) return true;
      return (
        line.message.toLowerCase().includes(needle) ||
        line.level.toLowerCase().includes(needle) ||
        line.raw.toLowerCase().includes(needle)
      );
    });
  }, [logs, level, query]);

  useEffect(() => {
    if (!follow || paused) return;
    const viewport = viewportRef.current;
    if (!viewport) return;
    viewport.scrollTop = viewport.scrollHeight;
  }, [filteredLogs, follow, paused]);

  const clearLogs = () => {
    pendingRef.current = [];
    setPendingCount(0);
    setLogs([]);
  };

  const copyLogs = async () => {
    try {
      await navigator.clipboard.writeText(filteredLogs.map((line) => line.raw).join("\n"));
      notify({
        tone: "success",
        title: "已复制当前显示的日志",
        detail: `${filteredLogs.length} 行`,
      });
    } catch {
      notify({ tone: "error", title: "无法复制日志", detail: "系统拒绝了剪贴板访问。" });
    }
  };

  const onViewportScroll = () => {
    const viewport = viewportRef.current;
    if (!viewport) return;
    const atBottom = viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight < 36;
    setFollow(atBottom);
  };

  return (
    <div className="page logs-page">
      <PageHeader
        kicker="运行日志"
        title="日志"
        subtitle="mihomo 内核的实时日志，用于排查规则、DNS 与节点问题。"
        actions={
          <>
            <Button
              variant="secondary"
              icon={Copy}
              onClick={() => void copyLogs()}
              disabled={filteredLogs.length === 0}
            >
              复制
            </Button>
            <Button
              variant="secondary"
              icon={Trash2}
              onClick={clearLogs}
              disabled={logs.length === 0}
            >
              清空
            </Button>
            <Button
              variant={paused ? "primary" : "secondary"}
              icon={paused ? Play : Pause}
              onClick={() => setPaused((current) => !current)}
            >
              {paused ? "继续" : "暂停"}
            </Button>
          </>
        }
      />

      <Card className="log-card" tone="dark">
        <div className="log-card-head">
          <div className="log-card-title">
            <span className="terminal-dots" aria-hidden="true">
              <i />
              <i />
              <i />
            </span>
            <span>mihomo</span>
            <span className="log-card-sep">/</span>
            <span className="log-card-level">{level}</span>
          </div>
          <div className="log-card-status">
            {paused ? (
              <Badge tone="warning" dot>
                已暂停{pendingCount > 0 ? ` · ${pendingCount} 条待显示` : ""}
              </Badge>
            ) : !running ? (
              <Badge tone="neutral" dot>
                内核未运行
              </Badge>
            ) : connected ? (
              <Badge tone="lime" dot>
                实时流已连接
              </Badge>
            ) : (
              <Badge tone="warning" dot>
                正在连接日志流
              </Badge>
            )}
          </div>
        </div>

        <div className="log-toolbar">
          <Segmented
            options={LEVEL_OPTIONS}
            value={level}
            onChange={(value) => setLevel(value)}
            ariaLabel="日志等级"
            className="log-level-tabs"
          />
          <div className="search-box log-search">
            <Search size={16} aria-hidden="true" />
            <Input
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder="筛选日志内容"
              aria-label="筛选日志"
            />
            {query && (
              <button
                type="button"
                className="search-clear"
                onClick={() => setQuery("")}
                aria-label="清空搜索"
              >
                <X size={14} />
              </button>
            )}
          </div>
        </div>

        <div
          className="log-viewport"
          ref={viewportRef}
          onScroll={onViewportScroll}
          tabIndex={0}
          aria-label="内核日志"
        >
          {!running && core.status !== "starting" ? (
            <div className="log-empty">
              <ScrollText size={28} />
              <div>代理内核没有运行</div>
              <span>启动内核后，日志会实时显示在这里。</span>
            </div>
          ) : filteredLogs.length === 0 ? (
            <div className="log-empty">
              {core.status === "starting" ? <Spinner size={24} /> : <ScrollText size={28} />}
              <div>{query ? "没有匹配的日志" : "暂无日志"}</div>
              <span>
                {query
                  ? "换一个关键词，或提高日志等级。"
                  : "访问网络，或切换节点与规则后，新的日志会立即出现。"}
              </span>
            </div>
          ) : (
            filteredLogs.map((line) => (
              <div className="log-line" key={line.id}>
                <span className="log-time">{line.time}</span>
                <span className={cn("log-level", `level-${line.level}`)}>
                  {line.level.toUpperCase()}
                </span>
                <span className="log-message">{line.message}</span>
              </div>
            ))
          )}
        </div>

        <div className="log-card-foot">
          <span>
            {filteredLogs.length} / {logs.length} 行
          </span>
          <span>
            {paused ? "新日志暂存中，继续后补上" : follow ? "自动跟随最新日志" : "已暂停滚动，滚到底部恢复跟随"}
          </span>
        </div>
      </Card>

      <div className="log-note">
        <span className="log-note-dot" />
        界面最多保留 1500 行日志。内核启动日志会写入数据目录中的 core.log，便于排查启动失败。
      </div>
    </div>
  );
}
