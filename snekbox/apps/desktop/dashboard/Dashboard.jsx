import React, { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { createRoot } from "react-dom/client";
import { motion, AnimatePresence, MotionConfig } from "framer-motion";
import {
  Server,
  Database,
  CodeXml,
  Mail,
  Layers,
  Box,
  Copy,
  Check,
  RotateCw,
  Ellipsis,
  Terminal,
  LayoutGrid,
  List,
  ChevronDown,
  ArrowDown,
  Trash2,
  SlidersHorizontal,
  Power,
  ExternalLink,
  AlertCircle,
  RefreshCw,
} from "lucide-react";
import {
  serviceState,
  portOf,
  secondaryPortOf,
  configKeyOf,
  selectDashboardServices,
  countServiceScope,
  computeCpuPercent,
  parseLogLine,
  buildLogTabs,
} from "./helpers.js";

const stack = window.SnekBox;
const api = window.api;
const spring = { type: "spring", stiffness: 400, damping: 30 };
const labels = {
  running: "Đang chạy",
  stopped: "Đã dừng",
  starting: "Đang bật",
  stopping: "Đang dừng",
  restarting: "Đang khởi động lại",
  error: "Lỗi",
  missing: "Chưa cài",
  runtime: "Runtime",
};
const levelLabels = {
  info: "INFO",
  warn: "WARN",
  error: "ERROR",
};

function ActionButton({ label, children, ...props }) {
  return (
    <motion.button
      type="button"
      title={label}
      aria-label={label}
      whileTap={{ scale: 0.98 }}
      {...props}
    >
      {children}
    </motion.button>
  );
}

function Sparkline({ points }) {
  if (!Array.isArray(points) || points.length < 2) return null;
  const max = Math.max(10, ...points);
  const coords = points
    .map((val, idx) => {
      const x = (idx / (points.length - 1)) * 64;
      const y = 18 - (Math.max(0, Math.min(max, val)) / max) * 14;
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");
  return (
    <svg
      className="dt-sparkline"
      viewBox="0 0 64 20"
      aria-hidden="true"
      focusable="false"
    >
      <polyline className="dt-sparkline__line" points={coords} />
    </svg>
  );
}

function ServiceIcon({ service }) {
  const Icon =
    service.id === "mailpit"
      ? Mail
      : service.id === "redis"
        ? Layers
        : service.id === "mysql" || service.id === "mariadb"
          ? Database
          : service.type === "runtime"
            ? CodeXml
            : service.kind === "server" ||
                service.id === "nginx" ||
                service.id === "apache"
              ? Server
              : Box;
  return <Icon className="dt-icon__glyph" size={18} strokeWidth={1.75} />;
}

function openRuntimeInfo(service, port) {
  const rows = [
    { label: "Tên", value: service.name },
    { label: "ID", value: service.id },
    { label: "Phiên bản", value: service.version || "—" },
    {
      label: "Trạng thái",
      value: service.installed ? "Đã cài đặt" : "Chưa cài đặt",
    },
    { label: "Loại", value: service.kind || service.type },
  ];
  if (port) rows.push({ label: "Cổng", value: `localhost:${port}` });
  if (stack.modal?.openDetailReport) {
    stack.modal.openDetailReport({
      title: service.name,
      rows,
      logText:
        "Runtime cục bộ dùng để chạy dự án; không có tiến trình daemon riêng trong danh sách dịch vụ.",
    });
  } else {
    stack.showView("services");
  }
}

function Card({
  service: s,
  settings,
  metrics,
  sparkPoints,
  list,
  selected,
  select,
  run,
  pending,
  blocked,
}) {
  const [menu, setMenu] = useState(false);
  const [copied, setCopied] = useState(false);
  const menuRef = useRef(null);
  const menuBtnRef = useRef(null);

  useEffect(() => {
    if (!menu) return;
    const closeOnPointer = (e) => {
      if (!menuRef.current?.contains(e.target)) setMenu(false);
    };
    const closeOnKey = (e) => {
      if (e.key === "Escape") {
        setMenu(false);
        menuBtnRef.current?.focus();
      }
    };
    document.addEventListener("pointerdown", closeOnPointer);
    document.addEventListener("keydown", closeOnKey);
    return () => {
      document.removeEventListener("pointerdown", closeOnPointer);
      document.removeEventListener("keydown", closeOnKey);
    };
  }, [menu]);

  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), 1400);
    return () => clearTimeout(t);
  }, [copied]);

  const state = pending || serviceState(s);
  const running = s.state === "running";
  const isRunnable = s.type === "service";
  const isUnselectedDb =
    (s.id === "mysql" || s.id === "mariadb") && s.id !== settings.databaseServer;
  const switchDisabled = blocked || (isUnselectedDb && !running);
  const port = portOf(s, settings);
  const secondaryPort = secondaryPortOf(s);
  const configKey = configKeyOf(s, settings);
  const address = port ? "localhost:" + port : "";
  const canOpenBrowser =
    running && port && ["apache", "nginx", "mailpit"].includes(s.id);
  const showVersion = s.version && !String(s.name || "").includes(s.version);

  const copyAddress = async () => {
    if (!address) return;
    try {
      await navigator.clipboard.writeText(address);
      setCopied(true);
    } catch {
      if (stack.modal?.promptText) {
        stack.modal.promptText({
          title: "Sao chép địa chỉ",
          label: "Trình duyệt chặn clipboard tự động. Nhấn Ctrl+C để sao chép.",
          defaultValue: address,
          confirmLabel: "Đóng",
          onSubmit: () => {},
        });
      } else {
        window.prompt("Sao chép địa chỉ", address);
      }
    }
  };

  const handleCardSelect = () => {
    if (s.type === "runtime") {
      openRuntimeInfo(s, port);
      return;
    }
    select(s);
  };

  const cpuText =
    running && metrics?.cpu != null ? metrics.cpu.toFixed(1) + "%" : "—";
  const ramText =
    running && metrics?.ram != null
      ? Math.round(metrics.ram / 1048576) + " MB"
      : "—";

  const portControl = address ? (
    <span className="dt-port-group">
      <ActionButton
        label={copied ? "Đã sao chép " + address : "Sao chép " + address}
        className={"dt-port " + (copied ? "dt-port--copied" : "")}
        onClick={copyAddress}
      >
        <span className="dt-port__text">{copied ? "Đã sao chép" : address}</span>
        {copied ? (
          <Check className="dt-port__icon dt-port__icon--done" size={11} />
        ) : (
          <Copy className="dt-port__icon" size={11} />
        )}
      </ActionButton>
      {secondaryPort && (
        <span className="dt-port-meta" title="Cổng SMTP nhận thư cục bộ">
          {secondaryPort}
        </span>
      )}
    </span>
  ) : (
    <span className="dt-port-empty">
      {s.type === "runtime" ? "Runtime cục bộ" : "—"}
    </span>
  );

  const actionsControl = (
    <div className="dt-actions" ref={menuRef} onClick={(e) => e.stopPropagation()}>
      {list && isRunnable && s.installed && (
        <ActionButton
          label={(running ? "Dừng " : "Chạy ") + s.name}
          className={"dt-switch " + (running ? "dt-switch--on" : "")}
          role="switch"
          aria-checked={running}
          disabled={switchDisabled}
          onClick={() => run(running ? "stop" : "start", s)}
        >
          <span className="dt-switch__thumb" />
        </ActionButton>
      )}
      {isRunnable && (
        <ActionButton
          className="dt-tool"
          label={"Khởi động lại " + s.name}
          disabled={!running || blocked}
          onClick={() => {
            select(s);
            run("restart", s);
          }}
        >
          <RotateCw
            className={
              "dt-tool__icon " + (pending === "restarting" ? "dt-spin" : "")
            }
            size={14}
          />
        </ActionButton>
      )}
      <ActionButton
        ref={menuBtnRef}
        className="dt-tool"
        label={"Tùy chọn " + s.name}
        aria-haspopup="menu"
        aria-expanded={menu}
        onClick={() => setMenu((v) => !v)}
      >
        <Ellipsis className="dt-tool__icon" size={16} />
      </ActionButton>
      {menu && (
        <div className="dt-menu" role="menu">
          {isRunnable && (
            <ActionButton
              role="menuitem"
              className="dt-option"
              label="Xem log"
              onClick={() => {
                setMenu(false);
                select(s);
              }}
            >
              Xem log
            </ActionButton>
          )}
          {isRunnable && (
            <ActionButton
              role="menuitem"
              className="dt-option"
              label="Mở màn Nhật ký"
              onClick={() => {
                setMenu(false);
                stack.modules.logs?.openFor?.(s.id);
              }}
            >
              Mở màn Nhật ký
            </ActionButton>
          )}
          {configKey && (
            <ActionButton
              role="menuitem"
              className="dt-option"
              label={"Sửa cấu hình " + configKey}
              onClick={() => {
                setMenu(false);
                stack.modules.services?.openConfigEditor?.(configKey);
              }}
            >
              {"Sửa cấu hình (" + configKey + ")"}
            </ActionButton>
          )}
          {canOpenBrowser && (
            <ActionButton
              role="menuitem"
              className="dt-option"
              label="Mở trình duyệt"
              onClick={() => {
                setMenu(false);
                stack.request(() => api.openUrl("http://" + address));
              }}
            >
              Mở trình duyệt
            </ActionButton>
          )}
          {s.type === "runtime" && (
            <ActionButton
              role="menuitem"
              className="dt-option"
              label="Thông tin phiên bản"
              onClick={() => {
                setMenu(false);
                openRuntimeInfo(s, port);
              }}
            >
              Thông tin phiên bản
            </ActionButton>
          )}
          <ActionButton
            role="menuitem"
            className="dt-option"
            label="Quản lý dịch vụ"
            onClick={() => {
              setMenu(false);
              stack.showView("services");
            }}
          >
            Quản lý dịch vụ
          </ActionButton>
        </div>
      )}
    </div>
  );

  const handlePointerMove = (e) => {
    const r = e.currentTarget.getBoundingClientRect();
    e.currentTarget.style.setProperty(
      "--spot",
      e.clientX - r.left + "px " + (e.clientY - r.top) + "px",
    );
  };

  if (list) {
    return (
      <motion.article layout="position" layoutId={"service-" + s.id} initial={{ opacity: 0, filter: "blur(4px)" }} animate={{ opacity: 1, filter: "blur(0px)" }} exit={{ opacity: 0, filter: "blur(4px)" }}
        className={
          "dt-card dt-row " +
          (selected ? "dt-card--selected " : "") +
          (state === "missing" ? "dt-card--missing" : "")
        }
        onPointerMove={handlePointerMove}
        onClick={handleCardSelect}
      >
        <div className="dt-row__name">
          <span className="dt-icon dt-icon--compact">
            <ServiceIcon service={s} />
          </span>
          <span className="dt-row__title-wrap">
            <button
              type="button"
              className="dt-name"
              onClick={(e) => {
                e.stopPropagation();
                handleCardSelect();
              }}
            >
              {s.name}
            </button>
            {showVersion && <span className="dt-version">{s.version}</span>}
          </span>
        </div>
        <span className={"dt-status dt-status--" + state}>
          <span className="dt-dot" aria-hidden="true" />
          <span className="dt-status__label">{labels[state] || state}</span>
          {isUnselectedDb && running && (
            <span className="dt-scope-tag">Ngoài phạm vi</span>
          )}
        </span>
        <div className="dt-row__port" onClick={(e) => e.stopPropagation()}>
          {portControl}
        </div>
        <span className="dt-value dt-value--cpu">{cpuText}</span>
        <span className="dt-value dt-value--ram">{ramText}</span>
        {actionsControl}
      </motion.article>
    );
  }

  return (
    <motion.article layout="position" layoutId={"service-" + s.id} initial={{ opacity: 0, filter: "blur(4px)" }} animate={{ opacity: 1, filter: "blur(0px)" }} exit={{ opacity: 0, filter: "blur(4px)" }}
      className={
        "dt-card " +
        (selected ? "dt-card--selected " : "") +
        (state === "missing" ? "dt-card--missing" : "")
      }
      onPointerMove={handlePointerMove}
      onClick={handleCardSelect}
    >
      <div className="dt-card__head">
        <span className="dt-icon">
          <ServiceIcon service={s} />
        </span>
        <div className="dt-card__identity">
          <div className="dt-card__title-line">
            <button
              type="button"
              className="dt-name"
              onClick={(e) => {
                e.stopPropagation();
                handleCardSelect();
              }}
            >
              {s.name}
            </button>
            {showVersion && <span className="dt-version">{s.version}</span>}
          </div>
          <span className={"dt-status dt-status--" + state}>
            <span className="dt-dot" aria-hidden="true" />
            <span className="dt-status__label">{labels[state] || state}</span>
            {isUnselectedDb && running && (
              <span className="dt-scope-tag">Ngoài phạm vi</span>
            )}
          </span>
        </div>
        {isRunnable && s.installed && (
          <ActionButton
            label={(running ? "Dừng " : "Chạy ") + s.name}
            className={"dt-switch " + (running ? "dt-switch--on" : "")}
            role="switch"
            aria-checked={running}
            disabled={switchDisabled}
            onClick={(e) => {
              e.stopPropagation();
              run(running ? "stop" : "start", s);
            }}
          >
            <span className="dt-switch__thumb" />
          </ActionButton>
        )}
      </div>
      <div className="dt-metrics">
        <span className="dt-metric">
          <span className="dt-metric__label">CPU</span>
          <span className="dt-value dt-value--cpu">{cpuText}</span>
        </span>
        <span className="dt-metric">
          <span className="dt-metric__label">RAM</span>
          <span className="dt-value dt-value--ram">{ramText}</span>
        </span>
        {running && <Sparkline points={sparkPoints} />}
        {running && metrics?.uptime != null && (
          <span className="dt-uptime" title="Thời gian hoạt động">
            {stack.formatUptime(metrics.uptime)}
          </span>
        )}
      </div>
      <div className="dt-card__foot" onClick={(e) => e.stopPropagation()}>
        {portControl}
        {actionsControl}
      </div>
    </motion.article>
  );
}

function ErrorState({ message, onRetry }) {
  return (
    <MotionConfig reducedMotion="user" transition={spring}>
      <div className="dt-console dt-console--error">
        <header className="dt-heading">
          <div className="dt-heading__copy">
            <h1 className="dt-title" id="title-dashboard">
              Local Services
            </h1>
          </div>
        </header>
        <div className="dt-error-card" role="alert">
          <div className="dt-error-card__head">
            <AlertCircle className="dt-error-card__icon" size={20} />
            <h2 className="dt-error-card__title">
              Không thể tải trạng thái dịch vụ
            </h2>
          </div>
          <p className="dt-error-card__message">{message}</p>
          <ActionButton
            className="dt-primary"
            label="Thử kết nối lại"
            onClick={onRetry}
          >
            <RefreshCw className="dt-btn__icon" size={14} />
            <span className="dt-btn__label">Thử lại</span>
          </ActionButton>
        </div>
      </div>
    </MotionConfig>
  );
}

function Dashboard({ data }) {
  const settings = data.settings || {};
  const services = selectDashboardServices(data.services || [], settings);
  const runnable = services.filter((s) => s.type === "service");

  const [filter, setFilter] = useState("all");
  const [list, setList] = useState(false);
  const [source, setSource] = useState("all");
  const [open, setOpen] = useState(true);
  const [follow, setFollow] = useState(true);
  const [pending, setPending] = useState(null);
  const [metrics, setMetrics] = useState({});
  const [sparkMap, setSparkMap] = useState({});
  const [lines, setLines] = useState([]);
  const [readError, setReadError] = useState("");
  const [readAt, setReadAt] = useState(0);
  const [toolbarSlot, setToolbarSlot] = useState(() =>
    document.getElementById("devtool-toolbar"),
  );
  const [actionSlot, setActionSlot] = useState(() =>
    document.getElementById("devtool-toolbar-action"),
  );

  const cursors = useRef(new Map());
  const seq = useRef(0);
  const well = useRef(null);
  const scrollPosRef = useRef(0);
  const samples = useRef({});
  const sparkHistory = useRef({});
  const lock = useRef(false);
  const pollers = useRef(null);
  const epochRef = useRef(0);

  useEffect(() => {
    setToolbarSlot(document.getElementById("devtool-toolbar"));
    setActionSlot(document.getElementById("devtool-toolbar-action"));
  }, []);

  const installedIds = runnable
    .filter((s) => s.installed)
    .map((s) => s.id)
    .join(",");

  const select = useCallback((s) => {
    if (!s) return;
    if (s.type === "runtime") {
      openRuntimeInfo(s, portOf(s, settings));
      return;
    }
    epochRef.current += 1;
    setSource(s.id);
    setOpen(true);
    setFollow(true);
  }, [settings]);

  useEffect(() => {
    const onSelect = (e) => {
      const target = (data.services || []).find((s) => s.id === e.detail);
      if (target) select(target);
    };
    window.addEventListener("devtool-select", onSelect);
    return () => window.removeEventListener("devtool-select", onSelect);
  }, [data.services, select]);

  const pollOptions = useRef(null);
  const hasRunningServices = runnable.some(service => ["running", "starting", "stopping"].includes(service.state));
  pollOptions.current = { installedIds, open, source, hasRunningServices };

  useEffect(() => {
    let disposed = false;
    const active = () => stack.isWindowVisible() && stack.state.activeView === "dashboard";
    const metricsPoller = stack.createPoller(async () => {
      const telemetry = await api.telemetryServices().catch(() => null);
      if (disposed || !active() || !pollOptions.current.hasRunningServices || !telemetry?.ok) return;
      const now = performance.now();
      const nextMetrics = {};
      const nextSpark = {};
      for (const [id, m] of Object.entries(telemetry?.data || {})) {
        const prev = samples.current[id];
        const cpu = computeCpuPercent(
          m,
          prev,
          now,
          navigator.hardwareConcurrency || 1,
        );
        nextMetrics[id] = {
          cpu,
          ram: m.ramBytes ?? m.memoryBytes,
          uptime: m.uptimeSec ?? m.uptimeSeconds,
          pid: m.pid,
        };
        samples.current[id] = { ...m, now };
        if (!m.pid || (prev?.pid && prev.pid !== m.pid)) {
          sparkHistory.current[id] = [];
        }
        if (cpu != null) {
          const prevPts = sparkHistory.current[id] || [];
          const updatedPts = [...prevPts, cpu].slice(-12);
          sparkHistory.current[id] = updatedPts;
          nextSpark[id] = updatedPts;
        } else {
          nextSpark[id] = sparkHistory.current[id] || [];
        }
      }
      setMetrics(nextMetrics);
      setSparkMap(nextSpark);
    }, 2500);
    const logsPoller = stack.createPoller(async () => {
      const options = pollOptions.current;
      const epoch = epochRef.current;
      const allIds = options.installedIds.split(",").filter(Boolean);
      const ids = ["all", "errors"].includes(options.source)
        ? allIds : allIds.filter(id => id === options.source);
      const results = await Promise.all(ids.map(async id => {
        const cursor = cursors.current.get(id);
        const res = await api.logsSince(id, cursor, cursor ? 800 : 500).catch(() => null);
        return [id, res];
      }));
      const current = pollOptions.current;
      if (disposed || !active() || epoch !== epochRef.current || !current.open ||
          current.source !== options.source || current.installedIds !== options.installedIds) return;

      const added = [];
      const errors = [];
      const resetSources = new Set();
      for (const [id, res] of results) {
        if (!res?.ok) {
          errors.push(id + " · " + (res?.error || "Không đọc được log."));
          continue;
        }
        cursors.current.set(id, res.data.cursor);
        if (res.data.reset) resetSources.add(id);
        for (const raw of res.data.lines) {
          const parsed = parseLogLine(raw);
          added.push({ id, time: parsed.time, level: parsed.level, body: parsed.body, key: ++seq.current });
        }
        if (res.data.skipped) {
          added.push({ id, time: "—", level: "warn", body: "Đã bỏ qua phần log vượt giới hạn đọc.", key: ++seq.current });
        }
      }
      setReadError(errors.join(" · "));
      if (added.length || resetSources.size) {
        setLines(old => [...old.filter(line => !resetSources.has(line.id)), ...added].slice(-800));
      }
    }, 2500);
    const sync = () => {
      const options = pollOptions.current;
      metricsPoller.setEnabled(active() && options.hasRunningServices);
      logsPoller.setEnabled(active() && options.open && Boolean(options.installedIds));
    };
    pollers.current = { sync, metricsPoller, logsPoller, options: pollOptions.current };
    const events = ["snekbox-view-change", "snekbox-window-visibility"];
    for (const event of events) window.addEventListener(event, sync);
    document.addEventListener("visibilitychange", sync);
    sync();
    return () => {
      disposed = true;
      metricsPoller.setEnabled(false);
      logsPoller.setEnabled(false);
      for (const event of events) window.removeEventListener(event, sync);
      document.removeEventListener("visibilitychange", sync);
      pollers.current = null;
    };
  }, []);

  useEffect(() => {
    const polling = pollers.current;
    if (!polling) return;
    const previous = polling.options;
    polling.options = pollOptions.current;
    polling.sync();
    if (!hasRunningServices && previous.hasRunningServices) {
      samples.current = {};
      sparkHistory.current = {};
      setMetrics({});
      setSparkMap({});
    }
    if (open && previous.open && (previous.source !== source || previous.installedIds !== installedIds)) {
      polling.logsPoller.wake();
    }
  }, [installedIds, open, source, hasRunningServices]);

  const visibleLine = useCallback(
    (l) =>
      source === "all" ||
      source === l.id ||
      (source === "errors" && l.level === "error"),
    [source],
  );

  useEffect(() => {
    if (!open || !well.current) return;
    if (follow) {
      well.current.scrollTop = well.current.scrollHeight;
    } else if (scrollPosRef.current > 0) {
      well.current.scrollTop = scrollPosRef.current;
    }
  }, [lines, source, open, follow]);

  const toggleLogs = () => {
    if (open && well.current) {
      scrollPosRef.current = well.current.scrollTop;
    }
    epochRef.current += 1;
    setOpen((v) => !v);
  };

  const run = async (action, s) => {
    if (lock.current || data.busy) return;
    lock.current = true;
    setPending({ id: s?.id || null, action });
    try {
      const result = await stack.mutate(() =>
        s ? api[action](s.id) : api[action](),
      );
      if (result === null) {
        const fresh = await api.state().catch(() => null);
        if (fresh?.ok) stack.renderAll(fresh.data);
      }
    } finally {
      lock.current = false;
      setPending(null);
      epochRef.current += 1;
      pollers.current?.metricsPoller.wake();
      pollers.current?.logsPoller.wake();
    }
  };

  const { running, total } = countServiceScope(runnable, settings);
  function metricTotal(key, divisor, unit) {
    const values = runnable.filter((service) => service.state === "running").map((service) => metrics[service.id]?.[key]);
    if (!values.length) return "0" + unit;
    if (!values.every(Number.isFinite)) return "—";
    const totalValue = values.reduce((sum, value) => sum + value, 0) / divisor;
    return totalValue.toLocaleString("vi-VN", { maximumFractionDigits: key === "cpu" ? 1 : 0 }) + unit;
  }

  const tabs = buildLogTabs(runnable, settings, source);
  const filtered = services.filter(
    (s) => filter === "all" || serviceState(s) === filter,
  );
  const unreadCount = !follow
    ? lines.filter((l) => l.key > readAt && visibleLine(l)).length
    : 0;
  const signalClass = readError
    ? "dt-log__signal--error"
    : !open
      ? "dt-log__signal--paused"
      : "dt-log__signal--live";

  const handleOpenFullLogs = () => {
    if (source !== "all" && source !== "errors") {
      stack.modules.logs?.openFor?.(source);
    } else {
      stack.showView("logs");
    }
  };

  return (
    <MotionConfig reducedMotion="user" transition={spring}>
      <div className="dt-console">
        {toolbarSlot &&
          createPortal(
            <div className="dt-toolbar">
              <span className="dt-brand">
                <Terminal className="dt-brand__icon" size={14} />
                <span className="dt-brand__text">DEVTOOL</span>
              </span>
              <span className="dt-count">
                <span
                  className={"dt-dot " + (running > 0 ? "dt-live" : "")}
                  aria-hidden="true"
                />
                <span className="dt-count__text">
                  {running}/{total} đang chạy
                </span>
              </span>
            </div>,
            toolbarSlot,
          )}
        {actionSlot &&
          createPortal(
            <ActionButton
              className={
                "dt-primary " + (running > 0 ? "dt-primary--stop" : "")
              }
              label={running > 0 ? "Dừng tất cả" : "Chạy tất cả"}
              disabled={!!pending || data.busy || !total}
              onClick={() => run(running > 0 ? "stopAll" : "startAll")}
            >
              <Power className="dt-btn__icon" size={13} />
              <span className="dt-btn__label">
                {running > 0 ? "Dừng tất cả" : "Chạy tất cả"}
              </span>
            </ActionButton>,
            actionSlot,
          )}

        <section className="dt-overview" aria-labelledby="title-dashboard">
          <header className="dt-overview__hero">
            <div className="dt-overview__copy">
              <span className="dt-overview__host"><Terminal className="dt-overview__host-icon" size={13} /> localhost</span>
              <h1 className="dt-overview__title" id="title-dashboard">Local Services</h1>
              <div className="dt-overview__metrics">
                <span className="dt-overview__metric">CPU <strong className="dt-overview__value">{metricTotal("cpu", 1, "%")}</strong></span>
                <span className="dt-overview__metric">RAM <strong className="dt-overview__value">{metricTotal("ram", 1048576, " MiB")}</strong></span>
              </div>
            </div>
            <div className="dt-machine" aria-hidden="true">
              <div className="dt-machine__stack">
                {[0, 1, 2].map((layer) => <span key={layer} className="dt-machine__plate" style={{ "--layer": layer }} />)}
                <Terminal className="dt-machine__glyph" size={34} />
              </div>
            </div>
          </header>
          <div className="dt-capacity">
            <span className="dt-capacity__label"><Server className="dt-capacity__icon" size={15} /> Dịch vụ đang chạy</span>
            <strong className="dt-capacity__number">{running}<span className="dt-capacity__total"> / {total}</span></strong>
            <div className="dt-capacity__meter" aria-hidden="true">
              {Array.from({ length: 32 }, (_, i) => <span key={i} className={"dt-capacity__tick" + (i < Math.round(32 * running / (total || 1)) ? " dt-capacity__tick--active" : "")} />)}
            </div>
          </div>
        </section>

        <h2 className="dt-services-title">Dịch vụ <span className="dt-services-title__count">{filtered.length}</span></h2>
        <div className="dt-controls">
          <label className="dt-filter">
            <SlidersHorizontal className="dt-filter__icon" size={13} />
            <select
              className="dt-select"
              aria-label="Lọc dịch vụ"
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
            >
              {[["all", "Mọi trạng thái"], ...Object.entries(labels)].map(
                ([val, lbl]) => (
                  <option className="dt-select__option" key={val} value={val}>
                    {lbl}
                  </option>
                ),
              )}
            </select>
          </label>
          <div className="dt-view" role="group" aria-label="Chế độ hiển thị">
            {[
              [false, LayoutGrid, "Thẻ"],
              [true, List, "Danh sách"],
            ].map(([isList, ViewIcon, lbl]) => (
              <ActionButton
                key={lbl}
                label={lbl}
                aria-pressed={list === isList}
                className="dt-tool"
                onClick={() => setList(isList)}
              >
                <ViewIcon className="dt-tool__icon" size={15} />
              </ActionButton>
            ))}
          </div>
        </div>

        {services.length > 0 && (
          <div className={"dt-grid " + (list ? "dt-grid--list" : "")}>
            <AnimatePresence initial={false}>
            {filtered.map((s) => (
              <Card
                key={s.id}
                service={s}
                settings={settings}
                metrics={metrics[s.id]}
                sparkPoints={sparkMap[s.id]}
                list={list}
                selected={source === s.id}
                select={select}
                run={run}
                blocked={!!pending || data.busy}
                pending={
                  pending?.id === s.id
                    ? {
                        start: "starting",
                        stop: "stopping",
                        restart: "restarting",
                      }[pending.action]
                    : null
                }
              />
            ))}
            </AnimatePresence>
          </div>
        )}
        {filtered.length === 0 && (
          <div className="dt-empty-card">
            <p className="dt-empty-card__text">
              {services.length
                ? "Không có dịch vụ phù hợp với bộ lọc hiện tại."
                : "Chưa có dịch vụ nào được cài đặt."}
            </p>
            <ActionButton
              className="dt-option dt-option--bordered"
              label={services.length ? "Bỏ lọc" : "Mở Dịch vụ"}
              onClick={() =>
                services.length ? setFilter("all") : stack.showView("services")
              }
            >
              {services.length ? "Bỏ lọc" : "Đi tới Dịch vụ để cài đặt"}
            </ActionButton>
          </div>
        )}

        <section className="dt-log" aria-label="Nhật ký trực tiếp">
          <div className="dt-log__bar">
            <ActionButton
              className="dt-log__title"
              label={open ? "Thu gọn nhật ký" : "Mở rộng nhật ký"}
              aria-expanded={open}
              onClick={toggleLogs}
            >
              <Terminal className="dt-log__icon" size={15} />
              <span className="dt-log__name">Live Logs</span>
              <span
                className={"dt-log__signal " + signalClass}
                aria-hidden="true"
              />
              <ChevronDown
                className="dt-log__chevron"
                size={14}
                style={{ transform: open ? "rotate(0deg)" : "rotate(-90deg)" }}
              />
            </ActionButton>
            <div className="dt-tabs" role="tablist" aria-label="Nguồn nhật ký">
              {tabs.map(([val, lbl]) => (
                <ActionButton
                  key={val}
                  role="tab"
                  className="dt-tab"
                  label={"Log " + lbl}
                  aria-selected={source === val}
                  onClick={() => {
                    epochRef.current += 1;
                    setSource(val);
                    setOpen(true);
                    setReadAt(seq.current);
                  }}
                >
                  {source === val && (
                    <motion.span
                      className="dt-tab__bg"
                      layoutId="log-tab"
                      transition={{
                        type: "spring",
                        stiffness: 400,
                        damping: 30,
                      }}
                    />
                  )}
                  <span className="dt-tab__label">{lbl}</span>
                </ActionButton>
              ))}
            </div>
            <div className="dt-log__actions">
              <ActionButton
                className={"dt-tool " + (follow ? "dt-tool--active" : "")}
                label="Tự cuộn xuống dòng mới"
                aria-pressed={follow}
                onClick={() => {
                  setFollow((v) => !v);
                  setReadAt(seq.current);
                }}
              >
                <ArrowDown className="dt-tool__icon" size={14} />
                <span className="dt-tool__text">Auto-scroll</span>
                {unreadCount > 0 && (
                  <span className="dt-unread-badge">{"+" + unreadCount}</span>
                )}
              </ActionButton>
              <ActionButton
                className="dt-tool"
                label="Dọn các dòng đang hiển thị trên Dashboard"
                onClick={() => {
                  setLines((old) => old.filter((l) => !visibleLine(l)));
                  setReadAt(seq.current);
                }}
              >
                <Trash2 className="dt-tool__icon" size={13} />
                <span className="dt-tool__text">Clear</span>
              </ActionButton>
              <ActionButton
                className="dt-tool"
                label="Mở màn Nhật ký đầy đủ"
                onClick={handleOpenFullLogs}
              >
                <ExternalLink className="dt-tool__icon" size={13} />
              </ActionButton>
            </div>
          </div>
          <AnimatePresence initial={false}>
            {open && (
              <motion.div
                className="dt-log__body"
                initial={{ height: 0, opacity: 0.7 }}
                animate={{ height: "auto", opacity: 1 }}
                exit={{ height: 0, opacity: 0.7 }}
                transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
              >
                <div
                  className="dt-well"
                  tabIndex={0}
                  ref={well}
                  onScroll={(e) => {
                    const el = e.currentTarget;
                    scrollPosRef.current = el.scrollTop;
                    const atBottom =
                      el.scrollTop + el.clientHeight >= el.scrollHeight - 8;
                    if (follow && !atBottom) {
                      setFollow(false);
                      setReadAt(seq.current);
                    } else if (!follow && atBottom) {
                      setFollow(true);
                      setReadAt(seq.current);
                    }
                  }}
                >
                  {readError && (
                    <p className="dt-line-error" role="alert">
                      {readError}
                    </p>
                  )}
                  {lines.filter(visibleLine).map((l) => (
                    <div
                      className={"dt-line dt-line--" + l.level}
                      key={l.key}
                    >
                      <span className="dt-line__time">{l.time}</span>
                      <span className="dt-line__meta">
                        <span className="dt-line__source">{l.id}</span>
                        <span
                          className={
                            "dt-line__level dt-line__level--" + l.level
                          }
                        >
                          {levelLabels[l.level] || "INFO"}
                        </span>
                      </span>
                      <span className="dt-line__body">{l.body}</span>
                    </div>
                  ))}
                  {!lines.some(visibleLine) && !readError && (
                    <p className="dt-empty">Đang chờ nhật ký…</p>
                  )}
                </div>
              </motion.div>
            )}
          </AnimatePresence>
        </section>
      </div>
    </MotionConfig>
  );
}

function WorkspaceTabIndicators() {
  const [tabs, setTabs] = useState([]);

  useEffect(() => {
    const groups = Array.from(document.querySelectorAll(".tab-view .sub-tabs"));
    function syncTabs() {
      const next = groups.map(group => group.querySelector(".sub-tab--active"));
      setTabs(previous => previous.length === next.length && previous.every((tab, index) => tab === next[index]) ? previous : next);
    }
    const observer = new MutationObserver(syncTabs);
    groups.forEach(group => observer.observe(group, { subtree: true, attributes: true, attributeFilter: ["class"], childList: true }));
    syncTabs();
    return () => observer.disconnect();
  }, []);

  return (
    <MotionConfig reducedMotion="user" transition={spring}>
      {tabs.map((tab, index) => tab && createPortal(
        <motion.span className="sub-tab__indicator" layoutId={"workspace-tab-" + index} aria-hidden="true" />,
        tab,
        "workspace-tab-" + index,
      ))}
    </MotionConfig>
  );
}

const mountNode = document.getElementById("devtool-dashboard");
const root = mountNode ? createRoot(mountNode) : null;

window.devtoolDashboard = {
  render: (data) => {
    if (root && data) root.render(<><WorkspaceTabIndicators /><Dashboard data={data} /></>);
  },
  renderError: (message, onRetry) => {
    if (root) {
      root.render(
        <ErrorState
          message={message || "Không thể kết nối backend Tauri."}
          onRetry={onRetry}
        />,
      );
    }
  },
  portOf,
};
