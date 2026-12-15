import { api, errorText } from "./api";
import {
  el,
  formatClock,
  icon,
  spinner,
  type Child,
  type IconName,
} from "./dom";
import { translate, type MessageKey } from "./i18n";
import {
  createInspector3D,
  supportsWebGl,
  uiNodeKind,
  type Inspector3DController,
  type Inspector3DView,
} from "./inspector3d";
import {
  DEFAULT_SETTINGS,
  hasStoredSettings,
  loadLocale,
  loadSelection,
  loadSerial,
  loadSettings,
  saveLocale,
  saveSelection,
  saveSerial,
  saveSettings,
} from "./storage";
import type {
  AppInfo,
  Device,
  DeviceDetails,
  LoadStatus,
  Locale,
  LogEntry,
  LogLevel,
  PerfBatteryInfo,
  PerfGfxInfo,
  PerfLaunchMetrics,
  PerfPowerInfo,
  PerfRawSample,
  PerfSessionInfo,
  PlayerInfo,
  Route,
  Settings,
  Toast,
  ToastKind,
  UiNode,
  UiSource,
} from "./types";

type State = {
  route: Route;
  locale: Locale;
  devices: Device[];
  devicesStatus: LoadStatus;
  devicesError: string | null;
  serial: string | null;
  packages: AppInfo[];
  packagesStatus: LoadStatus;
  packagesError: string | null;
  packagesThirdParty: boolean;
  search: string;
  selectedApps: string[];
  focusPackage: string;
  sessions: PlayerInfo[];
  sessionsStatus: LoadStatus;
  sessionsError: string | null;
  sessionsUpdatedAt: Date | null;
  pendingPids: Set<number>;
  desktopPid: number | null;
  launchingDesktop: boolean;
  settings: Settings;
  log: LogEntry[];
  probing: boolean;
  probeOpen: boolean;
  probePackage: string;
  probeFrames: number;
  toasts: Toast[];
  deviceInfo: DeviceDetails | null;
  deviceInfoStatus: LoadStatus;
  deviceInfoError: string | null;
  logcatText: string;
  logcatStatus: LoadStatus;
  logcatError: string | null;
  logcatPackage: string;
  logcatLevel: string;
  logcatLines: number;
  logcatAuto: boolean;
  wirelessHost: string;
  wirelessPort: string;
  wirelessPairPort: string;
  wirelessPairCode: string;
  wirelessBusy: boolean;
  wirelessMessage: string | null;
  toolPackage: string;
  toolBusy: string | null;
  toolOutput: string;
  apkPath: string;
  confirmClearPackage: string | null;
  inspector: InspectorState;
  perf: PerfState;
};

type InspectorState = {
  status: LoadStatus;
  error: string | null;
  root: UiNode | null;
  nodes: UiNode[];
  selectedId: number | null;
  treeQuery: string;
  explode: number;
  rotX: number;
  rotZ: number;
  zoom: number;
  fitScale: number;
  updatedAt: Date | null;
  contentUrl: string | null;
  showContent: boolean;
  source: UiSource | null;
  focusMode: "all" | "focus" | "subtree";
};

type PerfSampleRow = {
  seq: number;
  elapsedSec: number;
  timestamp: number;
  windowSec: number;
  fps: number | null;
  displayFps: number | null;
  refreshHz: number | null;
  presentFrames: number | null;
  presentLayer: string | null;
  presentLatestNs: number | null;
  framesDelta: number;
  jankWindowPercent: number | null;
  jankyDelta: number;
  gfxJankPercent: number;
  totalFrames: number;
  jankyFrames: number;
  p50Ms: number;
  p90Ms: number;
  p95Ms: number;
  p99Ms: number;
  missedVsync: number;
  slowUiThread: number;
  slowDrawCommands: number;
  frameDeadlineMissed: number;
  cpuPercent: number;
  totalCpuPercent: number;
  memoryPssKb: number;
  memoryRssKb: number;
  battery: PerfBatteryInfo;
  powerMah: number | null;
  powerDeltaMah: number | null;
  powerMw: number | null;
  powerMa: number | null;
  powerCpuMah: number | null;
  powerFgMah: number | null;
  powerBgMah: number | null;
  powerWakeLockMah: number | null;
  gfx: PerfGfxInfo;
  rawPower: PerfPowerInfo | null;
};

type PerfLaunchRecord = PerfLaunchMetrics & { at: number };

type PerfState = {
  status: "idle" | "preparing" | "running" | "stopped" | "error";
  error: string | null;
  packageName: string;
  intervalMs: number;
  session: PerfSessionInfo | null;
  samples: PerfSampleRow[];
  startedAt: number | null;
  lastSampleAt: number | null;
  lastError: string | null;
  latestPower: PerfPowerInfo | null;
  powerRateMw: number | null;
  powerRateMa: number | null;
  powerRateDeltaMah: number | null;
  launchBusy: "cold" | "warm" | null;
  launchError: string | null;
  launchRuns: number;
  launchProgress: { cold: boolean; done: number; total: number } | null;
  coldLaunch: PerfLaunchRecord | null;
  warmLaunch: PerfLaunchRecord | null;
  launchHistory: PerfLaunchRecord[];
};

const ROUTES: { id: Route; icon: IconName; label: MessageKey }[] = [
  { id: "overview", icon: "overview", label: "nav.overview" },
  { id: "apps", icon: "apps", label: "nav.apps" },
  { id: "windows", icon: "windows", label: "nav.windows" },
  { id: "inspector", icon: "layers", label: "nav.inspector" },
  { id: "perf", icon: "activity", label: "nav.perf" },
  { id: "tools", icon: "terminal", label: "nav.tools" },
  { id: "settings", icon: "settings", label: "nav.settings" },
];

const ROUTE_META: Record<Route, { title: MessageKey; subtitle: MessageKey }> = {
  overview: { title: "route.overview.title", subtitle: "route.overview.subtitle" },
  apps: { title: "route.apps.title", subtitle: "route.apps.subtitle" },
  windows: { title: "route.windows.title", subtitle: "route.windows.subtitle" },
  inspector: { title: "route.inspector.title", subtitle: "route.inspector.subtitle" },
  perf: { title: "route.perf.title", subtitle: "route.perf.subtitle" },
  tools: { title: "route.tools.title", subtitle: "route.tools.subtitle" },
  settings: { title: "route.settings.title", subtitle: "route.settings.subtitle" },
};

const state: State = {
  route: "overview",
  locale: loadLocale(),
  devices: [],
  devicesStatus: "loading",
  devicesError: null,
  serial: loadSerial(),
  packages: [],
  packagesStatus: "idle",
  packagesError: null,
  packagesThirdParty: true,
  search: "",
  selectedApps: loadSelection(),
  focusPackage: "",
  sessions: [],
  sessionsStatus: "idle",
  sessionsError: null,
  sessionsUpdatedAt: null,
  pendingPids: new Set<number>(),
  desktopPid: null,
  launchingDesktop: false,
  settings: loadSettings(),
  log: [],
  probing: false,
  probeOpen: false,
  probePackage: "",
  probeFrames: 5,
  toasts: [],
  deviceInfo: null,
  deviceInfoStatus: "idle",
  deviceInfoError: null,
  logcatText: "",
  logcatStatus: "idle",
  logcatError: null,
  logcatPackage: "",
  logcatLevel: "V",
  logcatLines: 300,
  logcatAuto: false,
  wirelessHost: "",
  wirelessPort: "5555",
  wirelessPairPort: "37000",
  wirelessPairCode: "",
  wirelessBusy: false,
  wirelessMessage: null,
  toolPackage: "",
  toolBusy: null,
  toolOutput: "",
  apkPath: "",
  confirmClearPackage: null,
  inspector: {
    status: "idle",
    error: null,
    root: null,
    nodes: [],
    selectedId: null,
    treeQuery: "",
    explode: 45,
    rotX: 52,
    rotZ: -28,
    zoom: 1,
    fitScale: 1,
    updatedAt: null,
    contentUrl: null,
    showContent: true,
    source: null,
    focusMode: "all",
  },
  perf: {
    status: "idle",
    error: null,
    packageName: "",
    intervalMs: 1000,
    session: null,
    samples: [],
    startedAt: null,
    lastSampleAt: null,
    lastError: null,
    latestPower: null,
    powerRateMw: null,
    powerRateMa: null,
    powerRateDeltaMah: null,
    launchBusy: null,
    launchError: null,
    launchRuns: 1,
    launchProgress: null,
    coldLaunch: null,
    warmLaunch: null,
    launchHistory: [],
  },
};

let appRoot: HTMLElement | null = null;
let toastRoot: HTMLElement | null = null;
let toastSequence = 0;
let logSequence = 0;
let catalogRequest = 0;

function tr(key: MessageKey, vars?: Record<string, string | number>): string {
  return translate(state.locale, key, vars);
}

function countText(
  pluralKey: MessageKey,
  oneKey: MessageKey,
  count: number,
  vars: Record<string, string | number> = {},
): string {
  return tr(count === 1 ? oneKey : pluralKey, { ...vars, count });
}

function localeTag(): string {
  return state.locale === "zh-CN" ? "zh-CN" : "en";
}

function currentDevice(): Device | null {
  return (
    state.devices.find(
      (device) => device.serial === state.serial && device.state === "device",
    ) ?? null
  );
}

function onlineDevices(): Device[] {
  return state.devices.filter((device) => device.state === "device");
}

function filteredPackages(): AppInfo[] {
  const query = state.search.trim().toLowerCase();
  if (!query) {
    return state.packages;
  }
  return state.packages.filter(
    (app) =>
      app.label.toLowerCase().includes(query) ||
      app.package.toLowerCase().includes(query) ||
      app.versionName.toLowerCase().includes(query),
  );
}

function appInitial(packageName: string): string {
  const tail = packageName.split(".").filter(Boolean).pop() ?? packageName;
  return (tail.charAt(0) || "?").toUpperCase();
}

function shorten(value: string, maximum = 140): string {
  return value.length > maximum ? `${value.slice(0, maximum - 1)}…` : value;
}

function toast(kind: ToastKind, message: string): void {
  const item: Toast = { id: ++toastSequence, kind, message };
  state.toasts.push(item);
  renderToasts();
  const lifetime = kind === "error" ? 6500 : 4200;
  window.setTimeout(() => dismissToast(item.id), lifetime);
}

function toastWithDetail(base: string, detail: string): void {
  toast("error", `${base} ${shorten(detail)}`);
}

function dismissToast(id: number): void {
  state.toasts = state.toasts.filter((item) => item.id !== id);
  renderToasts();
}

function renderToasts(): void {
  if (!toastRoot) {
    return;
  }
  toastRoot.replaceChildren(
    ...state.toasts.slice(-4).map((item) =>
      el(
        "div",
        {
          class: `toast toast-${item.kind}`,
          attrs: { role: "status" },
        },
        icon(
          item.kind === "success" ? "check" : item.kind === "error" ? "alert" : "info",
          "toast-icon",
        ),
        el("p", { class: "toast-message", text: item.message }),
        el(
          "button",
          {
            class: "toast-close",
            attrs: {
              type: "button",
              "aria-label": tr("common.close"),
            },
            on: { click: () => dismissToast(item.id) },
          },
          icon("close"),
        ),
      ),
    ),
  );
}

function log(level: LogLevel, message: string): void {
  const entry: LogEntry = {
    id: ++logSequence,
    time: new Date().toLocaleTimeString(localeTag(), { hour12: false }),
    level,
    message,
  };
  state.log.push(entry);
  if (state.log.length > 200) {
    state.log.splice(0, state.log.length - 200);
  }
  updateProbeLog();
}

function updateProbeLog(): void {
  const container = document.getElementById("probe-log");
  if (!container) {
    return;
  }
  container.replaceChildren(renderProbeLog());
  container.scrollTop = container.scrollHeight;
}

type FocusSnapshot = {
  key: string;
  start: number | null;
  end: number | null;
};

function captureFocus(): FocusSnapshot | null {
  const active = document.activeElement;
  if (!(active instanceof HTMLElement)) {
    return null;
  }
  const key = active.dataset.focus;
  if (!key) {
    return null;
  }
  if (active instanceof HTMLInputElement) {
    try {
      return { key, start: active.selectionStart, end: active.selectionEnd };
    } catch {
      return { key, start: null, end: null };
    }
  }
  return { key, start: null, end: null };
}

function restoreFocus(snapshot: FocusSnapshot | null): void {
  if (!snapshot) {
    return;
  }
  const selector =
    typeof CSS !== "undefined" && typeof CSS.escape === "function"
      ? `[data-focus="${CSS.escape(snapshot.key)}"]`
      : `[data-focus="${snapshot.key.replace(/"/g, '\\"')}"]`;
  const target = document.querySelector<HTMLElement>(selector);
  if (!target) {
    return;
  }
  target.focus({ preventScroll: true });
  if (
    target instanceof HTMLInputElement &&
    snapshot.start !== null &&
    snapshot.end !== null
  ) {
    try {
      target.setSelectionRange(snapshot.start, snapshot.end);
    } catch {
      // Number inputs do not support text selection.
    }
  }
}

function routeFromHash(): Route {
  const raw = window.location.hash.replace(/^#\/?/, "");
  return (ROUTES.some((route) => route.id === raw) ? raw : "overview") as Route;
}

function navigate(route: Route): void {
  if (route === state.route) {
    return;
  }
  if (routeFromHash() !== route) {
    window.location.hash = route;
    return;
  }
  state.route = route;
  render();
  scrollWorkspaceTop();
}

function scrollWorkspaceTop(): void {
  window.requestAnimationFrame(() => {
    const workspace = document.getElementById("workspace");
    if (workspace) {
      workspace.scrollTop = 0;
    }
  });
}

function render(): void {
  if (!appRoot) {
    return;
  }
  if (state.route !== "inspector") {
    inspectorRenderToken++;
    takeInspector3dView();
  }
  if (state.route !== "perf" && state.perf.status === "running") {
    stopPerfTimer();
    state.perf.status = "stopped";
  }
  const snapshot = captureFocus();
  document.documentElement.lang = state.locale;
  document.title = `${tr(ROUTE_META[state.route].title)} · ${tr("app.name")}`;
  appRoot.replaceChildren(renderShell());
  restoreFocus(snapshot);
  syncLogcatTimer();
}

function renderShell(): HTMLElement {
  return el("div", { class: "shell" }, renderSidebar(), renderWorkspace());
}

function renderSidebar(): HTMLElement {
  const brand = el(
    "div",
    { class: "brand" },
    el("div", { class: "brand-mark" }, icon("grid")),
    el(
      "div",
      { class: "brand-copy" },
      el("strong", { text: tr("app.name") }),
      el("span", { text: tr("brand.tagline") }),
    ),
  );

  const nav = el(
    "nav",
    { class: "nav", attrs: { "aria-label": tr("nav.label") } },
    ...ROUTES.map(renderNavLink),
  );

  const status = deviceStatus();
  const deviceValue = currentDevice()
    ? currentDevice()?.model || currentDevice()?.serial || tr("sidebar.noDevice")
    : state.devices.find((device) => device.serial === state.serial)?.serial ||
      tr("sidebar.noDevice");

  const mini = el(
    "div",
    { class: "device-mini" },
    el("span", { class: `status-dot ${status.tone}` }),
    el(
      "div",
      { class: "device-mini-copy" },
      el("span", { class: "device-mini-label", text: tr("sidebar.device") }),
      el("span", { class: "device-mini-value", text: deviceValue }),
    ),
    el(
      "button",
      {
        class: "icon-btn sm",
        attrs: {
          type: "button",
          title: tr("device.scan"),
          "aria-label": tr("device.scan"),
          "data-focus": "scan-sidebar",
        },
        on: { click: () => void scanDevices(true) },
      },
      icon("refresh"),
    ),
  );

  const localeSwitch = el(
    "div",
    {
      class: "locale-switch",
      attrs: { role: "group", "aria-label": tr("locale.label") },
    },
    localeButton("en", "EN", "side"),
    localeButton("zh-CN", "中文", "side"),
  );

  return el(
    "aside",
    { class: "sidebar" },
    brand,
    nav,
    el(
      "div",
      { class: "sidebar-foot" },
      mini,
      localeSwitch,
      el("p", { class: "sidebar-version", text: tr("sidebar.version") }),
    ),
  );
}

function renderNavLink(route: (typeof ROUTES)[number]): HTMLElement {
  const active = state.route === route.id;
  const badgeValue =
    route.id === "windows"
      ? state.sessions.length
      : route.id === "apps" && state.packagesStatus === "ready"
        ? state.packages.length
        : 0;
  const badge = el("span", {
    class: "nav-badge",
    dataset: { navBadge: route.id },
    text: badgeValue > 0 ? String(badgeValue) : "",
  });
  badge.hidden = badgeValue === 0;

  return el(
    "a",
    {
      class: `nav-link${active ? " is-active" : ""}`,
      attrs: {
        href: `#${route.id}`,
        "aria-current": active ? "page" : null,
        "data-focus": `nav-${route.id}`,
      },
      on: {
        click: (event) => {
          event.preventDefault();
          navigate(route.id);
        },
      },
    },
    icon(route.icon),
    el("span", { class: "nav-label", text: tr(route.label) }),
    badge,
  );
}

function renderWorkspace(): HTMLElement {
  return el(
    "div",
    { class: "workspace", attrs: { id: "workspace" } },
    el(
      "div",
      { class: "workspace-inner" },
      renderTopbar(),
      el("main", { class: "view-host" }, renderView()),
      renderFooter(),
    ),
  );
}

function renderTopbar(): HTMLElement {
  const meta = ROUTE_META[state.route];
  const scanning = state.devicesStatus === "loading";
  return el(
    "header",
    { class: "topbar" },
    el(
      "div",
      { class: "topbar-copy" },
      el("p", { class: "eyebrow", text: tr("topbar.eyebrow") }),
      el("h1", { text: tr(meta.title) }),
      el("p", { class: "topbar-sub", text: tr(meta.subtitle) }),
    ),
    el(
      "div",
      { class: "topbar-actions" },
      renderDevicePill(),
      el(
        "button",
        {
          class: "btn secondary sm",
          attrs: { type: "button", "data-focus": "scan-top" },
          on: { click: () => void scanDevices(true) },
        },
        scanning ? spinner("spinner sm") : icon("refresh"),
        el("span", {
          text: scanning ? tr("topbar.scanning") : tr("topbar.scan"),
        }),
      ),
    ),
  );
}

function deviceStatus(): { tone: string; label: string } {
  if (state.devicesStatus === "loading") {
    return { tone: "busy", label: tr("status.scanning") };
  }
  if (state.devicesStatus === "error") {
    return { tone: "danger", label: tr("status.error") };
  }
  const current = currentDevice();
  if (current) {
    return {
      tone: "online",
      label: current.model
        ? `${tr("status.online")} · ${current.model}`
        : tr("status.online"),
    };
  }
  if (state.devices.some((device) => device.state === "unauthorized")) {
    return { tone: "warn", label: tr("status.unauthorized") };
  }
  if (state.devices.some((device) => device.state === "offline")) {
    return { tone: "warn", label: tr("status.offline") };
  }
  if (state.devices.length === 0) {
    return { tone: "idle", label: tr("status.noDevice") };
  }
  return { tone: "idle", label: tr("status.unknown") };
}

function renderDevicePill(): HTMLElement {
  const status = deviceStatus();
  return el(
    "span",
    { class: `status-pill ${status.tone}` },
    el("span", { class: "dot" }),
    el("span", { text: status.label }),
  );
}

function renderFooter(): HTMLElement {
  return el(
    "footer",
    { class: "foot" },
    icon("shield"),
    el("span", { text: tr("footer.note") }),
  );
}

function renderView(): HTMLElement {
  switch (state.route) {
    case "apps":
      return renderAppsView();
    case "windows":
      return renderWindowsView();
    case "inspector":
      return renderInspectorView();
    case "perf":
      return renderPerfView();
    case "tools":
      return renderToolsView();
    case "settings":
      return renderSettingsView();
    case "overview":
    default:
      return renderOverview();
  }
}

/* ------------------------------------------------------------------ */
/* Overview                                                            */
/* ------------------------------------------------------------------ */

function renderOverview(): HTMLElement {
  const view = el("div", { class: "view view-overview" });
  view.append(renderDeviceCard());
  view.append(renderPrimaryActions());
  view.append(renderStats());
  if (state.desktopPid !== null) {
    view.append(renderDesktopBanner());
  }
  view.append(renderProbePanel());
  return view;
}

function renderDeviceCard(): HTMLElement {
  if (state.devicesStatus === "loading" && state.devices.length === 0) {
    return el(
      "section",
      { class: "panel device-card" },
      el("span", { class: "skeleton skeleton-device-icon" }),
      el(
        "div",
        { class: "device-main" },
        el("span", { class: "skeleton skeleton-line w40" }),
        el("span", { class: "skeleton skeleton-line w60" }),
      ),
    );
  }

  if (state.devicesStatus === "error") {
    return el(
      "section",
      { class: "panel notice-card danger" },
      el("div", { class: "notice-icon" }, icon("alert")),
      el(
        "div",
        { class: "notice-copy" },
        el("h2", { text: tr("device.error.title") }),
        el("p", { text: shorten(state.devicesError ?? tr("common.error")) }),
        el("p", { class: "hint", text: tr("device.error.hint") }),
      ),
      scanButton("device-card-scan"),
    );
  }

  const current = currentDevice();
  if (current) {
    return renderOnlineDevice(current);
  }

  const unauthorized = state.devices.filter(
    (device) => device.state === "unauthorized",
  );
  if (unauthorized.length > 0) {
    return el(
      "section",
      { class: "panel notice-card warn" },
      el("div", { class: "notice-icon" }, icon("alert")),
      el(
        "div",
        { class: "notice-copy" },
        el("h2", { text: tr("device.unauthorized.title") }),
        el("p", { text: tr("device.unauthorized.body") }),
        el(
          "ul",
          { class: "plain-steps" },
          ...(
            [
              "device.unauthorized.step1",
              "device.unauthorized.step2",
              "device.unauthorized.step3",
            ] as MessageKey[]
          ).map((key) =>
            el(
              "li",
              {},
              el("span", { class: "step-check" }, icon("check")),
              el("span", { text: tr(key) }),
            ),
          ),
        ),
        el("p", { class: "mono-note", text: unauthorized[0]?.serial ?? "" }),
      ),
      scanButton("device-card-scan"),
    );
  }

  const offline = state.devices.filter((device) => device.state !== "device");
  if (offline.length > 0) {
    return el(
      "section",
      { class: "panel notice-card warn" },
      el("div", { class: "notice-icon" }, icon("alert")),
      el(
        "div",
        { class: "notice-copy" },
        el("h2", { text: tr("device.offline.title") }),
        el("p", { text: tr("device.offline.body") }),
        el("p", { class: "mono-note", text: offline[0]?.serial ?? "" }),
      ),
      scanButton("device-card-scan"),
    );
  }

  return renderOnboarding();
}

function scanButton(focusKey: string): HTMLElement {
  return el(
    "button",
    {
      class: "btn secondary",
      attrs: { type: "button", "data-focus": focusKey },
      on: { click: () => void scanDevices(true) },
    },
    icon("refresh"),
    el("span", { text: tr("device.scan") }),
  );
}

function renderOnlineDevice(device: Device): HTMLElement {
  const catalog = el("span", { class: "catalog-status" });
  if (state.packagesStatus === "loading") {
    catalog.append(
      spinner("spinner sm"),
      el("span", { text: tr("device.catalog.loading") }),
    );
  } else if (state.packagesStatus === "ready") {
    catalog.append(
      icon("apps", "icon sm"),
      el("span", {
        text: countText(
          "device.catalog.ready",
          "device.catalog.readyOne",
          state.packages.length,
        ),
      }),
    );
  } else if (state.packagesStatus === "error") {
    catalog.append(
      icon("alert", "icon sm danger"),
      el("span", { text: tr("device.catalog.error") }),
      el(
        "button",
        {
          class: "link-btn",
          attrs: { type: "button" },
          on: { click: () => void loadPackages(state.packagesThirdParty, true) },
        },
        tr("device.catalog.retry"),
      ),
    );
  } else {
    catalog.append(
      el("span", { text: tr("device.catalog.idle") }),
    );
  }

  const select =
    onlineDevices().length > 1 ? renderDeviceSelect("device-online-select") : null;

  return el(
    "section",
    { class: "panel device-card online" },
    el("div", { class: "device-icon" }, icon("phone")),
    el(
      "div",
      { class: "device-main" },
      el(
        "div",
        { class: "device-title-row" },
        el("h2", { text: device.model || device.serial }),
        el("span", { class: "status-pill online sm" }, el("span", { class: "dot" }), tr("status.online")),
      ),
      el("p", {
        class: "device-sub",
        text: tr("device.online.subtitle", { serial: device.serial }),
      }),
      el("div", { class: "device-meta" }, catalog),
      select,
    ),
    el(
      "div",
      { class: "device-actions" },
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: {
            type: "button",
            title: tr("apps.refresh"),
            "aria-label": tr("apps.refresh"),
            "data-focus": "device-catalog-refresh",
          },
          on: { click: () => void loadPackages(state.packagesThirdParty, true) },
        },
        icon("refresh"),
      ),
      scanButton("device-card-scan"),
    ),
  );
}

function renderDeviceSelect(focusKey: string): HTMLElement {
  const select = el("select", {
    class: "select sm device-select",
    attrs: {
      "aria-label": tr("device.select"),
      "data-focus": focusKey,
    },
    on: {
      change: (event) => {
        const target = event.target as HTMLSelectElement;
        selectSerial(target.value);
      },
    },
  });
  for (const device of state.devices) {
    const option = el("option", {
      text: `${device.serial}${device.model ? ` · ${device.model}` : ""} (${device.state})`,
      attrs: { value: device.serial },
    });
    option.disabled = device.state !== "device";
    select.append(option);
  }
  select.value = state.serial ?? "";
  return select;
}

function renderOnboarding(): HTMLElement {
  const steps: { title: MessageKey; body: MessageKey }[] = [
    { title: "device.none.step1.title", body: "device.none.step1.body" },
    { title: "device.none.step2.title", body: "device.none.step2.body" },
    { title: "device.none.step3.title", body: "device.none.step3.body" },
    { title: "device.none.step4.title", body: "device.none.step4.body" },
  ];
  return el(
    "section",
    { class: "panel onboarding" },
    el(
      "div",
      { class: "onboard-head" },
      el("div", { class: "onboard-icon" }, icon("usb")),
      el(
        "div",
        { class: "onboard-copy" },
        el("h2", { text: tr("device.none.title") }),
        el("p", { text: tr("device.none.body") }),
      ),
      scanButton("device-onboard-scan"),
    ),
    el(
      "ol",
      { class: "steps" },
      ...steps.map((step, index) =>
        el(
          "li",
          { class: "step" },
          el("span", { class: "step-index", text: String(index + 1) }),
          el(
            "div",
            { class: "step-copy" },
            el("strong", { text: tr(step.title) }),
            el("p", { text: tr(step.body) }),
          ),
        ),
      ),
    ),
    el(
      "p",
      { class: "hint onboard-hint" },
      icon("shield", "icon sm"),
      el("span", { text: tr("device.none.hint") }),
    ),
  );
}

function renderPrimaryActions(): HTMLElement {
  const device = currentDevice();
  const desktopBlocked = desktopBlockedReason();
  const desktopButton = el(
    "button",
    {
      class: "btn primary lg",
      dataset: { desktopAction: "true" },
      attrs: {
        type: "button",
        disabled: !device || state.selectedApps.length === 0 || state.launchingDesktop,
        "data-focus": "overview-open-desktop",
      },
      on: { click: () => void openDesktop() },
    },
    state.launchingDesktop ? spinner("spinner sm") : icon("monitor"),
    el("span", { text: tr("actions.desktop.button") }),
    el("span", { class: "btn-arrow" }, icon("arrow")),
  );

  const desktopCard = el(
    "article",
    { class: "action-card" },
    el(
      "div",
      { class: "action-head" },
      el("div", { class: "action-icon" }, icon("monitor")),
      el("h3", { text: tr("actions.desktop.title") }),
    ),
    el("p", { class: "action-body", text: tr("actions.desktop.body") }),
    el(
      "div",
      { class: "chip-row" },
      el("span", {
        class: "chip",
        text: countText(
          "actions.desktop.meta",
          "actions.desktop.metaOne",
          state.selectedApps.length,
          {
            width: state.settings.desktopWidth,
            height: state.settings.desktopHeight,
          },
        ),
      }),
      el("span", { class: "chip", text: `${state.settings.fps} fps` }),
    ),
    desktopButton,
    el("p", {
      class: `action-hint${desktopBlocked ? " is-warning" : ""}`,
      dataset: { desktopHint: "true" },
      text: desktopBlocked ?? tr("apps.footerNote"),
    }),
  );

  const select = el("select", {
    class: "select",
    attrs: {
      "aria-label": tr("actions.app.select"),
      "data-focus": "overview-app-select",
    },
    on: {
      change: (event) => {
        state.focusPackage = (event.target as HTMLSelectElement).value;
        updateAppWindowAction();
      },
    },
  });
  const placeholder = el("option", {
    text:
      state.packagesStatus === "loading"
        ? tr("device.catalog.loading")
        : state.packagesStatus === "ready" && state.packages.length > 0
          ? tr("actions.app.select")
          : tr("actions.app.noCatalog"),
    attrs: { value: "" },
  });
  select.append(placeholder);
  if (state.packagesStatus === "ready") {
    for (const app of state.packages) {
      select.append(
        el("option", {
          text: app.label ? `${app.label} (${app.package})` : app.package,
          attrs: { value: app.package },
        }),
      );
    }
  }
  select.value = state.focusPackage;
  const selectDisabled =
    !device || state.packagesStatus !== "ready" || state.packages.length === 0;
  select.disabled = selectDisabled;

  const openButton = el(
    "button",
    {
      class: "btn primary lg",
      attrs: {
        type: "button",
        disabled: selectDisabled || !state.focusPackage,
        "data-focus": "overview-open-app",
      },
      on: {
        click: () => {
          if (state.focusPackage) {
            void openPackage(state.focusPackage);
          }
        },
      },
    },
    icon("play"),
    el("span", { text: tr("actions.app.button") }),
    el("span", { class: "btn-arrow" }, icon("arrow")),
  );

  let hintText: string;
  if (!device) {
    hintText = tr("actions.app.needDevice");
  } else if (state.packagesStatus === "ready" && state.packages.length === 0) {
    hintText = tr("actions.app.noApps");
  } else if (state.packagesStatus !== "ready") {
    hintText = tr("actions.app.noCatalog");
  } else {
    hintText = tr("apps.footerNote");
  }

  const appCard = el(
    "article",
    { class: "action-card" },
    el(
      "div",
      { class: "action-head" },
      el("div", { class: "action-icon alt" }, icon("windows")),
      el("h3", { text: tr("actions.app.title") }),
    ),
    el("p", { class: "action-body", text: tr("actions.app.body") }),
    el(
      "label",
      { class: "field" },
      el("span", { text: tr("actions.app.select") }),
      select,
    ),
    openButton,
    el(
      "p",
      { class: "action-hint" },
      hintText,
      state.packagesStatus === "idle" || state.packagesStatus === "error"
        ? el(
            "button",
            {
              class: "link-btn",
              attrs: { type: "button", "data-focus": "overview-load-catalog" },
              on: { click: () => void loadPackages(state.packagesThirdParty, true) },
            },
            tr("actions.app.load"),
          )
        : null,
    ),
  );

  return el(
    "section",
    { class: "section" },
    el(
      "div",
      { class: "section-head" },
      el("h2", { text: tr("actions.heading") }),
      el("span", { class: "section-line" }),
    ),
    el("div", { class: "action-grid" }, desktopCard, appCard),
  );
}

function updateAppWindowAction(): void {
  const select = document.querySelector<HTMLSelectElement>(
    '[data-focus="overview-app-select"]',
  );
  const button = document.querySelector<HTMLButtonElement>(
    '[data-focus="overview-open-app"]',
  );
  if (select && button) {
    button.disabled = select.disabled || !select.value;
  }
}

function desktopBlockedReason(): string | null {
  if (!currentDevice()) {
    return tr("actions.desktop.needDevice");
  }
  if (state.selectedApps.length === 0) {
    return tr("actions.desktop.needApps");
  }
  return null;
}

function renderDesktopBanner(): HTMLElement {
  if (state.desktopPid === null) {
    return el("div");
  }
  return el(
    "div",
    { class: "running-banner" },
    icon("monitor"),
    el(
      "div",
      {},
      el("strong", {
        text: tr("actions.desktop.running", { pid: state.desktopPid }),
      }),
      el("span", { text: tr("actions.desktop.runningHint") }),
    ),
  );
}

function renderStats(): HTMLElement {
  return el(
    "div",
    { class: "stats" },
    statCard(
      "phone",
      tr("stats.devices"),
      String(onlineDevices().length),
      tr("stats.devicesHint", { count: state.devices.length }),
    ),
    statCard(
      "apps",
      tr("stats.catalog"),
      state.packagesStatus === "ready" ? String(state.packages.length) : tr("common.dash"),
      state.packagesThirdParty ? tr("apps.filter.thirdHint") : tr("apps.filter.allHint"),
    ),
    statCard(
      "grid",
      tr("stats.selected"),
      String(state.selectedApps.length),
      tr("apps.selectionHint"),
      { statSelected: "true" },
    ),
    statCard(
      "windows",
      tr("stats.windows"),
      String(state.sessions.length),
      tr("windows.autoRefresh"),
      { statWindows: "true" },
    ),
  );
}

function statCard(
  iconName: IconName,
  label: string,
  value: string,
  hint: string,
  dataset?: Record<string, string>,
): HTMLElement {
  return el(
    "article",
    { class: "stat-card" },
    el("div", { class: "stat-icon" }, icon(iconName)),
    el("span", { class: "stat-label", text: label }),
    el("strong", { class: "stat-value", text: value, dataset }),
    el("span", { class: "stat-hint", text: hint }),
  );
}

/* ------------------------------------------------------------------ */
/* Diagnostics                                                         */
/* ------------------------------------------------------------------ */

function renderProbePanel(): HTMLElement {
  const details = el(
    "details",
    {
      class: "panel probe",
      on: {
        toggle: (event) => {
          state.probeOpen = (event.currentTarget as HTMLDetailsElement).open;
        },
      },
    },
    el(
      "summary",
      { class: "probe-summary", attrs: { "data-focus": "probe-summary" } },
      el("span", { class: "probe-icon" }, icon("terminal")),
      el("span", { class: "probe-title", text: tr("probe.title") }),
      el("span", { class: "badge neutral", text: tr("probe.badge") }),
      el("span", { class: "probe-chevron" }, icon("chevron")),
    ),
  );
  details.open = state.probeOpen;

  const packageInput = el("input", {
    attrs: {
      type: "text",
      value: state.probePackage,
      placeholder: tr("probe.packagePlaceholder"),
      spellcheck: "false",
      autocomplete: "off",
      list: "probe-packages",
      "data-focus": "probe-package",
    },
    on: {
      input: (event) => {
        state.probePackage = (event.target as HTMLInputElement).value;
      },
    },
  });

  const datalist = el("datalist", { attrs: { id: "probe-packages" } });
  for (const app of state.packages) {
    datalist.append(
      el("option", {
        text: app.label ? `${app.label} (${app.package})` : app.package,
        attrs: { value: app.package },
      }),
    );
  }

  const framesInput = el("input", {
    attrs: {
      type: "number",
      min: "0",
      max: "60",
      step: "1",
      value: state.probeFrames,
      "data-focus": "probe-frames",
    },
    on: {
      input: (event) => {
        const value = Number((event.target as HTMLInputElement).value);
        if (Number.isFinite(value)) {
          state.probeFrames = Math.min(60, Math.max(0, Math.round(value)));
        }
      },
    },
  });

  const form = el(
    "div",
    { class: "probe-grid" },
    el(
      "label",
      { class: "field grow" },
      el("span", { text: tr("probe.package") }),
      packageInput,
      datalist,
    ),
    el(
      "label",
      { class: "field probe-frames" },
      el("span", { text: tr("probe.frames") }),
      framesInput,
    ),
    el(
      "button",
      {
        class: "btn secondary",
        attrs: {
          type: "button",
          disabled: state.probing || !currentDevice(),
          "data-focus": "probe-run",
        },
        on: { click: () => void runProbe() },
      },
      state.probing ? spinner("spinner sm") : icon("play"),
      el("span", { text: state.probing ? tr("probe.running") : tr("probe.run") }),
    ),
  );

  const logContainer = el("div", {
    class: "probe-log",
    attrs: { id: "probe-log" },
  });
  logContainer.append(renderProbeLog());

  const clearButton = el(
    "button",
    {
      class: "btn ghost sm",
      attrs: { type: "button", "data-focus": "probe-clear" },
      on: {
        click: () => {
          state.log = [];
          updateProbeLog();
        },
      },
    },
    icon("trash"),
    el("span", { text: tr("probe.clear") }),
  );

  details.append(
    el(
      "div",
      { class: "probe-body" },
      el("p", { class: "probe-description", text: tr("probe.body") }),
      form,
      el(
        "div",
        { class: "log-head" },
        el("h3", { text: tr("probe.title") }),
        clearButton,
      ),
      logContainer,
      currentDevice()
        ? null
        : el("p", { class: "hint", text: tr("probe.needDevice") }),
    ),
  );

  return details;
}

function renderProbeLog(): HTMLElement {
  if (state.log.length === 0) {
    return el("p", { class: "probe-empty", text: tr("probe.empty") });
  }
  return el(
    "ol",
    { class: "log-list" },
    ...state.log.slice(-120).map((entry) =>
      el(
        "li",
        { class: `log-line log-${entry.level}` },
        el("span", { class: "log-time", text: entry.time }),
        el("span", { class: "log-dot" }),
        el("span", { class: "log-message", text: entry.message }),
      ),
    ),
  );
}

async function runProbe(): Promise<void> {
  const device = currentDevice();
  if (!device) {
    toast("error", tr("probe.needDevice"));
    return;
  }
  const appPackage = state.probePackage.trim();
  if (!appPackage) {
    toast("error", tr("probe.needPackage"));
    return;
  }
  if (state.probing) {
    return;
  }

  state.probing = true;
  state.probeOpen = true;
  log(
    "info",
    tr("probe.start", { package: appPackage, serial: device.serial }),
  );
  render();

  try {
    const result = await api.runProbe({
      serial: device.serial,
      appPackage,
      width: state.settings.appWidth,
      height: state.settings.appHeight,
      dpi: state.settings.dpi,
      frames: state.probeFrames,
    });
    log(
      "success",
      tr("probe.result", {
        display: result.displayId ?? "?",
        codec: result.codec,
        width: result.width,
        height: result.height,
        count: result.packets.length,
      }),
    );
    for (const [index, packet] of result.packets.entries()) {
      log(
        "info",
        tr("probe.packet", {
          index,
          size: packet.size,
          key: String(packet.keyFrame),
          config: String(packet.config),
          pts: packet.pts,
        }),
      );
    }
    toast("success", tr("toast.probeDone"));
  } catch (error) {
    const detail = errorText(error);
    log("error", tr("probe.failed", { message: detail }));
    toastWithDetail(tr("toast.probeFailed"), detail);
    console.error(error);
  } finally {
    state.probing = false;
    render();
  }
}

/* ------------------------------------------------------------------ */
/* App catalog                                                         */
/* ------------------------------------------------------------------ */

function renderAppsView(): HTMLElement {
  const view = el("div", { class: "view view-apps" });
  if (!currentDevice()) {
    view.append(
      emptyState(
        "phone",
        tr("apps.noDevice.title"),
        tr("apps.noDevice.body"),
        el(
          "button",
          {
            class: "btn secondary",
            attrs: { type: "button", "data-focus": "apps-go-overview" },
            on: { click: () => navigate("overview") },
          },
          icon("phone"),
          el("span", { text: tr("apps.goOverview") }),
        ),
      ),
    );
    return view;
  }

  view.append(renderCatalogToolbar());
  view.append(
    el(
      "div",
      { class: "catalog-body", attrs: { id: "catalog-body" } },
      renderCatalogContent(),
    ),
  );
  view.append(renderSelectionBar());
  view.append(
    el("p", { class: "view-note", text: tr("apps.footerNote") }),
  );
  return view;
}

function renderCatalogToolbar(): HTMLElement {
  const search = el("input", {
    class: "input search",
    attrs: {
      type: "search",
      value: state.search,
      placeholder: tr("apps.search"),
      spellcheck: "false",
      autocomplete: "off",
      "aria-label": tr("apps.search"),
      "data-focus": "apps-search",
    },
    on: {
      input: (event) => {
        state.search = (event.target as HTMLInputElement).value;
        refreshCatalogBody();
      },
    },
  });

  const count = el("span", {
    class: "count-pill",
    attrs: { id: "apps-count" },
    text:
      state.packagesStatus === "ready"
        ? countText("apps.count", "apps.countOne", filteredPackages().length)
        : tr("common.dash"),
  });

  const refresh = el(
    "button",
    {
      class: "btn ghost sm icon-only",
      attrs: {
        type: "button",
        title: tr("apps.refresh"),
        "aria-label": tr("apps.refresh"),
        "data-focus": "apps-refresh",
        disabled: state.packagesStatus === "loading",
      },
      on: { click: () => void loadPackages(state.packagesThirdParty, true) },
    },
    state.packagesStatus === "loading" ? spinner("spinner sm") : icon("refresh"),
  );

  const filter = el(
    "div",
    { class: "segmented", attrs: { role: "group", "aria-label": tr("apps.filter.all") } },
    filterButton(false),
    filterButton(true),
  );

  return el(
    "section",
    { class: "catalog-toolbar" },
    el(
      "div",
      { class: "catalog-tools-row" },
      el("div", { class: "search-wrap" }, icon("search", "icon search-icon"), search),
      refresh,
      count,
    ),
    el(
      "div",
      { class: "catalog-tools-row secondary" },
      filter,
      el("p", {
        class: "toolbar-hint",
        text: state.packagesThirdParty
          ? tr("apps.filter.thirdHint")
          : tr("apps.filter.allHint"),
      }),
      el(
        "div",
        { class: "toolbar-actions" },
        el(
          "button",
          {
            class: "link-btn",
            attrs: { type: "button", "data-focus": "apps-select-all" },
            on: { click: selectAllVisible },
          },
          tr("apps.selectAll"),
        ),
        el(
          "button",
          {
            class: "link-btn muted",
            attrs: { type: "button", "data-focus": "apps-clear-selection" },
            on: { click: clearSelection },
          },
          tr("apps.clearSelection"),
        ),
      ),
    ),
  );
}

function filterButton(thirdParty: boolean): HTMLElement {
  const active = state.packagesThirdParty === thirdParty;
  return el(
    "button",
    {
      class: `segment${active ? " is-active" : ""}`,
      attrs: {
        type: "button",
        "aria-pressed": active ? "true" : "false",
        "data-focus": `apps-filter-${thirdParty ? "third" : "all"}`,
      },
      on: {
        click: () => {
          if (state.packagesThirdParty === thirdParty) {
            return;
          }
          void loadPackages(thirdParty, true);
        },
      },
    },
    thirdParty ? tr("apps.filter.thirdParty") : tr("apps.filter.all"),
  );
}

function refreshCatalogBody(): void {
  const body = document.getElementById("catalog-body");
  if (body) {
    body.replaceChildren(renderCatalogContent());
  }
  const count = document.getElementById("apps-count");
  if (count) {
    count.textContent =
      state.packagesStatus === "ready"
        ? countText("apps.count", "apps.countOne", filteredPackages().length)
        : tr("common.dash");
  }
}

function renderCatalogContent(): HTMLElement {
  if (state.packagesStatus === "loading") {
    return el(
      "div",
      { class: "catalog-loading" },
      el(
        "div",
        { class: "inline-loading" },
        spinner(),
        el(
          "div",
          {},
          el("strong", { text: tr("apps.loading.title") }),
          el("p", { text: tr("apps.loading.body") }),
        ),
      ),
      skeletonList(8),
    );
  }

  if (state.packagesStatus === "error") {
    return errorState(
      tr("apps.error.title"),
      shorten(state.packagesError ?? tr("common.error")),
      () => void loadPackages(state.packagesThirdParty, true),
    );
  }

  if (state.packagesStatus === "idle") {
    return emptyState(
      "apps",
      tr("apps.empty.title"),
      tr("apps.empty.body"),
      el(
        "button",
        {
          class: "btn secondary",
          attrs: { type: "button", "data-focus": "apps-load" },
          on: { click: () => void loadPackages(state.packagesThirdParty, true) },
        },
        icon("refresh"),
        el("span", { text: tr("apps.load") }),
      ),
    );
  }

  if (state.packages.length === 0) {
    return emptyState(
      "apps",
      tr("apps.empty.title"),
      tr("apps.empty.body"),
      el(
        "button",
        {
          class: "btn secondary",
          attrs: { type: "button", "data-focus": "apps-load" },
          on: { click: () => void loadPackages(state.packagesThirdParty, true) },
        },
        icon("refresh"),
        el("span", { text: tr("apps.load") }),
      ),
    );
  }

  const visible = filteredPackages();
  if (visible.length === 0) {
    return emptyState(
      "search",
      tr("apps.searchEmpty.title"),
      tr("apps.searchEmpty.body", { query: state.search.trim() }),
    );
  }

  return el(
    "div",
    { class: "app-list", attrs: { role: "list" } },
    ...visible.map(renderAppRow),
  );
}

function versionText(app: AppInfo): string {
  const raw = app.versionName.trim();
  const name = raw
    ? raw.toLowerCase().startsWith("v")
      ? raw
      : `v${raw}`
    : "";
  const code = app.versionCode > 0 ? String(app.versionCode) : "";
  if (name && code) {
    return `${name} (${code})`;
  }
  if (name) {
    return name;
  }
  return code ? `(${code})` : "";
}

function renderAppRow(app: AppInfo): HTMLElement {
  const packageName = app.package;
  const selected = state.selectedApps.includes(packageName);
  const version = versionText(app);
  const checkbox = el("input", {
    attrs: { type: "checkbox", checked: selected, "data-focus": `app-${packageName}` },
    on: {
      change: (event) => {
        toggleSelected(packageName, (event.target as HTMLInputElement).checked);
      },
    },
  });

  const openButton = el(
    "button",
    {
      class: "btn ghost sm",
      attrs: { type: "button", "data-focus": `open-${packageName}` },
      on: {
        click: () => {
          void openPackage(packageName, openButton);
        },
      },
    },
    icon("play", "icon sm"),
    el("span", { text: tr("apps.open") }),
  );

  return el(
    "div",
    {
      class: `app-row${selected ? " is-selected" : ""}`,
      dataset: { pkg: packageName },
      attrs: { role: "listitem" },
    },
    el(
      "label",
      { class: "app-select" },
      checkbox,
      el("span", { class: "checkmark" }, icon("check")),
      app.icon
        ? el("img", {
            class: "app-icon",
            attrs: {
              src: app.icon,
              alt: "",
              width: "36",
              height: "36",
              loading: "lazy",
            },
          })
        : el("span", { class: "app-tile", text: appInitial(packageName) }),
      el(
        "span",
        { class: "app-names" },
        el(
          "span",
          { class: "app-title" },
          el("strong", {
            class: "app-label",
            text: app.label || packageName,
            attrs: { title: app.label || packageName },
          }),
          app.system
            ? el("span", { class: "badge neutral", text: tr("apps.system") })
            : null,
        ),
        el("code", {
          class: "app-pkg",
          text: packageName,
          attrs: { title: packageName },
        }),
        version
          ? el("span", {
              class: "app-version",
              text: version,
              attrs: { title: tr("apps.version") },
            })
          : null,
      ),
    ),
    openButton,
  );
}

function renderSelectionBar(): HTMLElement {
  const blocked = desktopBlockedReason();
  return el(
    "div",
    { class: "selection-bar" },
    el(
      "div",
      { class: "selection-copy" },
      el("strong", {
        dataset: { selectedCount: "true" },
        text: countText(
          "apps.selectedCount",
          "apps.selectedCountOne",
          state.selectedApps.length,
        ),
      }),
      el("span", { text: tr("apps.selectionHint") }),
    ),
    el(
      "div",
      { class: "selection-actions" },
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: { type: "button", "data-focus": "apps-selection-clear" },
          on: { click: clearSelection },
        },
        icon("trash", "icon sm"),
        el("span", { text: tr("apps.clearSelection") }),
      ),
      el(
        "button",
        {
          class: "btn primary",
          dataset: { desktopAction: "true" },
          attrs: {
            type: "button",
            disabled: Boolean(blocked) || state.launchingDesktop,
            "data-focus": "apps-open-desktop",
          },
          on: { click: () => void openDesktop() },
        },
        icon("monitor"),
        el("span", { text: tr("apps.openDesktop") }),
      ),
    ),
  );
}

function toggleSelected(packageName: string, selected: boolean): void {
  const present = state.selectedApps.includes(packageName);
  if (selected && !present) {
    state.selectedApps.push(packageName);
  } else if (!selected && present) {
    state.selectedApps = state.selectedApps.filter((item) => item !== packageName);
  } else {
    return;
  }
  saveSelection(state.selectedApps);
  updateSelectionUI();
}

function selectAllVisible(): void {
  const visible = filteredPackages();
  if (visible.length === 0) {
    return;
  }
  state.selectedApps = [
    ...new Set([...state.selectedApps, ...visible.map((app) => app.package)]),
  ];
  saveSelection(state.selectedApps);
  updateSelectionUI();
}

function clearSelection(): void {
  if (state.selectedApps.length === 0) {
    return;
  }
  state.selectedApps = [];
  saveSelection(state.selectedApps);
  updateSelectionUI();
}

function updateSelectionUI(): void {
  for (const row of document.querySelectorAll<HTMLElement>(".app-row[data-pkg]")) {
    const packageName = row.dataset.pkg ?? "";
    const selected = state.selectedApps.includes(packageName);
    row.classList.toggle("is-selected", selected);
    const checkbox = row.querySelector<HTMLInputElement>('input[type="checkbox"]');
    if (checkbox) {
      checkbox.checked = selected;
    }
  }

  const count = state.selectedApps.length;
  for (const node of document.querySelectorAll<HTMLElement>("[data-selected-count]")) {
    node.textContent = countText(
      "apps.selectedCount",
      "apps.selectedCountOne",
      count,
    );
  }
  for (const node of document.querySelectorAll<HTMLElement>("[data-stat-selected]")) {
    node.textContent = String(count);
  }

  const blocked = desktopBlockedReason();
  for (const node of document.querySelectorAll<HTMLButtonElement>("[data-desktop-action]")) {
    node.disabled = Boolean(blocked) || state.launchingDesktop;
  }
  for (const node of document.querySelectorAll<HTMLElement>("[data-desktop-hint]")) {
    node.textContent = blocked ?? tr("apps.footerNote");
    node.classList.toggle("is-warning", Boolean(blocked));
  }
  updateAppWindowAction();
}

/* ------------------------------------------------------------------ */
/* Window sessions                                                     */
/* ------------------------------------------------------------------ */

function renderWindowsView(): HTMLElement {
  const view = el("div", { class: "view view-windows" });
  const updated = state.sessionsUpdatedAt
    ? tr("windows.updated", {
        time: formatClock(state.sessionsUpdatedAt, localeTag()),
      })
    : "";
  view.append(
    el(
      "section",
      { class: "windows-toolbar" },
      el(
        "div",
        { class: "windows-meta" },
        el(
          "span",
          { class: "status-pill info" },
          icon("refresh", "icon sm"),
          el("span", { text: tr("windows.autoRefresh") }),
        ),
        el("span", {
          class: "updated",
          attrs: { id: "windows-updated" },
          text: updated,
        }),
      ),
      el(
        "button",
        {
          class: "btn secondary sm",
          attrs: { type: "button", "data-focus": "windows-refresh" },
          on: { click: () => void refreshSessions(true) },
        },
        icon("refresh"),
        el("span", { text: tr("windows.refresh") }),
      ),
    ),
  );
  view.append(
    el(
      "div",
      { class: "windows-body", attrs: { id: "windows-body" } },
      renderWindowsBody(),
    ),
  );
  if (state.desktopPid !== null) {
    view.append(
      el(
        "div",
        { class: "running-banner" },
        icon("monitor"),
        el(
          "div",
          {},
          el("strong", {
            text: tr("windows.desktop.pid", { pid: state.desktopPid }),
          }),
          el("span", { text: tr("windows.desktop.hint") }),
        ),
      ),
    );
  }
  return view;
}

function renderWindowsBody(): HTMLElement {
  if (state.sessionsStatus === "loading" && state.sessions.length === 0) {
    return el(
      "div",
      { class: "windows-loading" },
      el(
        "div",
        { class: "inline-loading" },
        spinner(),
        el("strong", { text: tr("windows.loading") }),
      ),
      skeletonList(3),
    );
  }

  if (state.sessionsStatus === "error" && state.sessions.length === 0) {
    return errorState(
      tr("windows.error.title"),
      shorten(state.sessionsError ?? tr("common.error")),
      () => void refreshSessions(true),
    );
  }

  if (state.sessions.length === 0) {
    return emptyState(
      "windows",
      tr("windows.empty.title"),
      tr("windows.empty.body"),
      el(
        "button",
        {
          class: "btn primary",
          attrs: { type: "button", "data-focus": "windows-open-desktop" },
          on: { click: () => void openDesktop() },
        },
        icon("monitor"),
        el("span", { text: tr("windows.openDesktop") }),
      ),
      el(
        "button",
        {
          class: "btn ghost",
          attrs: { type: "button", "data-focus": "windows-browse" },
          on: { click: () => navigate("apps") },
        },
        icon("apps"),
        el("span", { text: tr("windows.browse") }),
      ),
    );
  }

  const list = el(
    "div",
    { class: "session-list" },
    ...state.sessions.map(renderSessionCard),
  );

  if (state.sessionsStatus === "error") {
    return el(
      "div",
      { class: "windows-stack" },
      el(
        "div",
        { class: "inline-warning" },
        icon("alert", "icon sm"),
        el("span", {
          text: shorten(state.sessionsError ?? tr("windows.error.title")),
        }),
      ),
      list,
    );
  }
  return list;
}

function renderSessionCard(session: PlayerInfo): HTMLElement {
  const busy = state.pendingPids.has(session.pid);
  const focus = el(
    "button",
    {
      class: "btn ghost sm",
      attrs: {
        type: "button",
        disabled: busy,
        "data-focus": `window-focus-${session.pid}`,
      },
      on: {
        click: () => void focusSession(session.pid),
      },
    },
    icon("focus", "icon sm"),
    el("span", { text: tr("windows.focus") }),
  );
  const close = el(
    "button",
    {
      class: "btn danger-ghost sm",
      attrs: {
        type: "button",
        disabled: busy,
        "data-focus": `window-close-${session.pid}`,
      },
      on: {
        click: () => void closeSession(session.pid),
      },
    },
    busy ? spinner("spinner sm") : icon("close", "icon sm"),
    el("span", { text: tr("windows.close") }),
  );

  return el(
    "article",
    { class: "session-card" },
    el("div", { class: "app-tile lg", text: appInitial(session.package) }),
    el(
      "div",
      { class: "session-main" },
      el("code", {
        class: "session-pkg",
        text: session.package,
        attrs: { title: session.package },
      }),
      el(
        "div",
        { class: "session-meta" },
        el("span", { class: "chip sm", text: tr("windows.pid", { pid: session.pid }) }),
        el("span", { class: "chip sm", text: `${session.width}×${session.height}` }),
        el("span", {
          class: "chip sm",
          text: tr("windows.position", { x: session.x, y: session.y }),
        }),
      ),
    ),
    el("div", { class: "session-actions" }, focus, close),
  );
}

async function focusSession(pid: number): Promise<void> {
  if (state.pendingPids.has(pid)) {
    return;
  }
  const hadFocus =
    document.activeElement instanceof HTMLElement &&
    document.activeElement.dataset.focus === `window-focus-${pid}`;
  state.pendingPids.add(pid);
  updateSessionSurfaces();
  try {
    await api.focusPlayer(pid);
    toast("success", tr("toast.focused"));
  } catch (error) {
    const detail = errorText(error);
    log("warn", detail);
    toastWithDetail(tr("toast.focusFailed"), detail);
    console.error(error);
  } finally {
    state.pendingPids.delete(pid);
    updateSessionSurfaces();
    if (hadFocus) {
      document
        .querySelector<HTMLElement>(`[data-focus="window-focus-${pid}"]`)
        ?.focus({ preventScroll: true });
    }
  }
}

async function closeSession(pid: number): Promise<void> {
  if (state.pendingPids.has(pid)) {
    return;
  }
  const hadFocus =
    document.activeElement instanceof HTMLElement &&
    document.activeElement.dataset.focus === `window-close-${pid}`;
  state.pendingPids.add(pid);
  updateSessionSurfaces();
  try {
    await api.closePlayer(pid);
    log("info", `${tr("toast.closed")} pid ${pid}`);
    toast("success", tr("toast.closed"));
    await refreshSessions();
  } catch (error) {
    const detail = errorText(error);
    log("error", detail);
    toastWithDetail(tr("toast.closeFailed"), detail);
    console.error(error);
  } finally {
    state.pendingPids.delete(pid);
    updateSessionSurfaces();
    if (hadFocus) {
      document
        .querySelector<HTMLElement>('[data-focus="windows-refresh"]')
        ?.focus({ preventScroll: true });
    }
  }
}

async function refreshSessions(showLoading = false): Promise<void> {
  if (showLoading) {
    state.sessionsStatus = "loading";
    render();
  }
  try {
    const sessions = await api.listPlayers();
    state.sessions = sessions;
    state.sessionsStatus = "ready";
    state.sessionsError = null;
    state.sessionsUpdatedAt = new Date();
  } catch (error) {
    state.sessionsStatus = "error";
    state.sessionsError = errorText(error);
    state.sessionsUpdatedAt = new Date();
  }
  updateSessionSurfaces();
}

function updateSessionSurfaces(): void {
  const snapshot = captureFocus();
  updateSidebarBadges();
  const stat = document.querySelector<HTMLElement>("[data-stat-windows]");
  if (stat) {
    stat.textContent = String(state.sessions.length);
  }
  const body = document.getElementById("windows-body");
  if (body) {
    body.replaceChildren(renderWindowsBody());
  }
  const updated = document.getElementById("windows-updated");
  if (updated) {
    updated.textContent = state.sessionsUpdatedAt
      ? tr("windows.updated", {
          time: formatClock(state.sessionsUpdatedAt, localeTag()),
        })
      : "";
  }
  restoreFocus(snapshot);
}

function updateSidebarBadges(): void {
  for (const route of ROUTES) {
    const badge = document.querySelector<HTMLElement>(
      `[data-nav-badge="${route.id}"]`,
    );
    if (!badge) {
      continue;
    }
    const value =
      route.id === "windows"
        ? state.sessions.length
        : route.id === "apps" && state.packagesStatus === "ready"
          ? state.packages.length
          : 0;
    badge.textContent = value > 0 ? String(value) : "";
    badge.hidden = value === 0;
  }
}

/* ------------------------------------------------------------------ */
/* Settings                                                            */
/* ------------------------------------------------------------------ */

function renderSettingsView(): HTMLElement {
  const view = el("div", { class: "view view-settings" });
  view.append(
    el(
      "div",
      { class: "settings-grid" },
      renderDisplaySettings(),
      renderAppWindowSettings(),
      renderStreamingSettings(),
      renderInterfaceSettings(),
      renderWorkspaceSettings(),
      renderAboutCard(),
    ),
  );
  return view;
}

function settingsCard(
  iconName: IconName,
  title: MessageKey,
  body: MessageKey,
  ...children: Child[]
): HTMLElement {
  return el(
    "section",
    { class: "settings-card" },
    el(
      "div",
      { class: "settings-head" },
      el("div", { class: "settings-icon" }, icon(iconName)),
      el(
        "div",
        {},
        el("h2", { text: tr(title) }),
        el("p", { text: tr(body) }),
      ),
    ),
    el("div", { class: "settings-content" }, ...children),
  );
}

type NumericSettingKey =
  | "desktopWidth"
  | "desktopHeight"
  | "appWidth"
  | "appHeight"
  | "dpi";

function numberSetting(
  labelKey: MessageKey,
  key: NumericSettingKey,
  minimum: number,
  maximum: number,
  unit: string,
): HTMLElement {
  const input = el("input", {
    attrs: {
      type: "number",
      min: String(minimum),
      max: String(maximum),
      step: "1",
      inputmode: "numeric",
      value: String(state.settings[key]),
      "data-focus": `setting-${key}`,
    },
  });

  input.addEventListener("input", () => {
    const value = Number(input.value);
    if (!Number.isFinite(value) || value < minimum || value > maximum) {
      return;
    }
    state.settings[key] = Math.round(value);
    persistSettings();
    markSaved();
  });

  input.addEventListener("blur", () => {
    const numeric = Number(input.value);
    const clamped = Number.isFinite(numeric)
      ? Math.min(maximum, Math.max(minimum, Math.round(numeric)))
      : state.settings[key];
    state.settings[key] = clamped;
    input.value = String(clamped);
    persistSettings();
  });

  return el(
    "label",
    { class: "field" },
    el("span", { text: tr(labelKey) }),
    el(
      "div",
      { class: "input-with-unit" },
      input,
      el("span", { class: "unit", text: unit }),
    ),
  );
}

function renderDisplaySettings(): HTMLElement {
  return settingsCard(
    "monitor",
    "settings.display.title",
    "settings.display.body",
    el(
      "div",
      { class: "field-row" },
      numberSetting("settings.display.width", "desktopWidth", 800, 3840, "px"),
      numberSetting("settings.display.height", "desktopHeight", 600, 2160, "px"),
    ),
    saveIndicator(),
  );
}

function renderAppWindowSettings(): HTMLElement {
  return settingsCard(
    "windows",
    "settings.appWindows.title",
    "settings.appWindows.body",
    el(
      "div",
      { class: "field-row" },
      numberSetting("settings.appWindows.width", "appWidth", 480, 1920, "px"),
      numberSetting("settings.appWindows.height", "appHeight", 360, 1200, "px"),
    ),
    el(
      "div",
      { class: "field-row" },
      numberSetting("settings.appWindows.dpi", "dpi", 120, 480, "dpi"),
    ),
    saveIndicator(),
  );
}

function renderStreamingSettings(): HTMLElement {
  const fpsGroup = el(
    "div",
    { class: "segmented", attrs: { role: "group", "aria-label": tr("settings.streaming.fps") } },
    ...[30, 60].map((value) => {
      const active = state.settings.fps === value;
      return el(
        "button",
        {
          class: `segment${active ? " is-active" : ""}`,
          attrs: {
            type: "button",
            "aria-pressed": active ? "true" : "false",
            "data-focus": `setting-fps-${value}`,
          },
          on: {
            click: () => {
              state.settings.fps = value === 60 ? 60 : 30;
              persistSettings();
              render();
            },
          },
        },
        `${value} fps`,
      );
    }),
  );

  const output = el("output", {
    class: "range-value",
    dataset: { bitrateValue: "true" },
    text: tr("settings.streaming.mbps", { value: state.settings.bitrate }),
  });
  const range = el("input", {
    class: "range",
    attrs: {
      type: "range",
      min: "2",
      max: "20",
      step: "1",
      value: String(state.settings.bitrate),
      "aria-label": tr("settings.streaming.bitrate"),
      "data-focus": "setting-bitrate",
    },
    on: {
      input: (event) => {
        state.settings.bitrate = Number((event.target as HTMLInputElement).value);
        persistSettings();
        output.textContent = tr("settings.streaming.mbps", {
          value: state.settings.bitrate,
        });
        markSaved();
      },
    },
  });

  return settingsCard(
    "terminal",
    "settings.streaming.title",
    "settings.streaming.body",
    el(
      "label",
      { class: "field" },
      el("span", { text: tr("settings.streaming.fps") }),
      fpsGroup,
    ),
    el(
      "label",
      { class: "field" },
      el(
        "span",
        { class: "field-label-row" },
        el("span", { text: tr("settings.streaming.bitrate") }),
        output,
      ),
      range,
    ),
    el(
      "p",
      { class: "notice-inline" },
      icon("info", "icon sm"),
      el("span", { text: tr("settings.streaming.pending") }),
    ),
  );
}

function renderInterfaceSettings(): HTMLElement {
  return settingsCard(
    "globe",
    "settings.interface.title",
    "settings.interface.savedHint",
    el(
      "div",
      { class: "field" },
      el("span", { text: tr("settings.interface.language") }),
      el(
        "div",
        { class: "segmented", attrs: { role: "group", "aria-label": tr("locale.label") } },
        localeButton("en", "English", "set"),
        localeButton("zh-CN", "中文", "set"),
      ),
    ),
    saveIndicator(),
  );
}

function renderWorkspaceSettings(): HTMLElement {
  return settingsCard(
    "layout",
    "settings.workspace.title",
    "settings.workspace.body",
    el(
      "div",
      { class: "button-grid" },
      el(
        "button",
        {
          class: "btn ghost",
          attrs: { type: "button", "data-focus": "settings-clear-layout" },
          on: { click: () => void clearDesktopLayout() },
        },
        icon("trash"),
        el("span", { text: tr("settings.workspace.clearLayout") }),
      ),
      el(
        "button",
        {
          class: "btn ghost",
          attrs: { type: "button", "data-focus": "settings-reset-selection" },
          on: { click: resetSelection },
        },
        icon("apps"),
        el("span", { text: tr("settings.workspace.resetSelection") }),
      ),
      el(
        "button",
        {
          class: "btn ghost",
          attrs: { type: "button", "data-focus": "settings-reset-all" },
          on: { click: resetSettings },
        },
        icon("refresh"),
        el("span", { text: tr("settings.workspace.resetSettings") }),
      ),
    ),
    el(
      "p",
      { class: "notice-inline muted" },
      icon("info", "icon sm"),
      el("span", { text: tr("settings.about.layoutGap") }),
    ),
    saveIndicator(),
  );
}

function renderAboutCard(): HTMLElement {
  return settingsCard(
    "shield",
    "settings.about.title",
    "settings.about.body",
    el(
      "dl",
      { class: "info-list" },
      infoRow("settings.about.version", "0.1.0"),
      infoRow("settings.about.transport", tr("settings.about.transportValue")),
      infoRow("settings.about.stack", tr("settings.about.stackValue")),
      infoRow("settings.about.audio", tr("settings.about.audioValue")),
      infoRow("settings.about.clipboard", tr("settings.about.clipboardValue")),
    ),
    el(
      "p",
      { class: "notice-inline muted" },
      icon("info", "icon sm"),
      el("span", { text: tr("footer.note") }),
    ),
  );
}

function infoRow(labelKey: MessageKey, value: string): HTMLElement {
  return el(
    "div",
    { class: "info-row" },
    el("dt", { text: tr(labelKey) }),
    el("dd", { text: value }),
  );
}

function saveIndicator(): HTMLElement {
  return el(
    "p",
    { class: "save-indicator", dataset: { saveIndicator: "true" } },
    icon("check", "icon sm"),
    el("span", { text: tr("settings.saved") }),
  );
}

/** On a fresh WebView profile, adopt settings written by a previous install. */
async function hydrateSettings(): Promise<void> {
  if (hasStoredSettings()) {
    return;
  }
  try {
    const remote = await api.getSettings();
    state.settings = remote;
    saveSettings(remote);
    render();
  } catch {
    // Backend settings are optional; defaults are already applied.
  }
}

function persistSettings(): void {
  saveSettings(state.settings);
  void api.setSettings(state.settings).catch(() => {
    // localStorage remains the source of truth if the backend write fails.
  });
}

function markSaved(): void {
  const node = document.querySelector<HTMLElement>("[data-save-indicator]");
  if (!node) {
    return;
  }
  node.classList.remove("flash");
  void node.offsetWidth;
  node.classList.add("flash");
}

function localeButton(locale: Locale, label: string, scope: string): HTMLElement {
  const active = state.locale === locale;
  return el(
    "button",
    {
      class: `locale-btn${active ? " is-active" : ""}`,
      attrs: {
        type: "button",
        "aria-pressed": active ? "true" : "false",
        "data-focus": `locale-${scope}-${locale}`,
      },
      on: {
        click: () => {
          if (state.locale === locale) {
            return;
          }
          state.locale = locale;
          saveLocale(locale);
          render();
        },
      },
    },
    label,
  );
}

async function clearDesktopLayout(): Promise<void> {
  try {
    const removed = await api.clearLayout();
    toast("success", tr(removed ? "settings.workspace.cleared" : "settings.workspace.noLayout"));
  } catch (error) {
    toastWithDetail(tr("toast.desktopFailed"), errorText(error));
  }
}

function resetSelection(): void {
  state.selectedApps = [];
  saveSelection(state.selectedApps);
  render();
  toast("success", tr("settings.selectionReset"));
}

function resetSettings(): void {
  state.settings = { ...DEFAULT_SETTINGS };
  persistSettings();
  render();
  toast("success", tr("settings.resetDone"));
}


/* ------------------------------------------------------------------ */
/* Developer tools                                                     */
/* ------------------------------------------------------------------ */

let logcatTimer: number | null = null;
let deviceInfoAutoSerial: string | null = null;

function syncLogcatTimer(): void {
  if (logcatTimer !== null) {
    window.clearInterval(logcatTimer);
    logcatTimer = null;
  }
  if (state.route === "tools" && state.logcatAuto && currentDevice()) {
    logcatTimer = window.setInterval(() => {
      void refreshLogcat(false);
    }, 2500);
  }
}

function batteryStatusText(status: string): string {
  switch (status) {
    case "Charging":
      return tr("tools.battery.charging");
    case "Discharging":
      return tr("tools.battery.discharging");
    case "Not charging":
      return tr("tools.battery.notCharging");
    case "Full":
      return tr("tools.battery.full");
    default:
      return tr("tools.battery.unknown");
  }
}

function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) {
    return tr("common.dash");
  }
  const gib = bytes / 1024 ** 3;
  if (gib >= 1) {
    return `${gib.toFixed(1)} GiB`;
  }
  return `${(bytes / 1024 ** 2).toFixed(0)} MiB`;
}

function toolInfoRow(label: string, value: string): HTMLElement {
  return el(
    "div",
    { class: "info-row" },
    el("dt", { text: label }),
    el("dd", { text: value || tr("common.dash") }),
  );
}

function toolField(label: string, control: HTMLElement): HTMLElement {
  return el(
    "label",
    { class: "field" },
    el("span", { text: label }),
    control,
  );
}

function toolPackageDatalist(id: string): HTMLElement {
  const datalist = el("datalist", { attrs: { id } });
  for (const app of state.packages.slice(0, 500)) {
    datalist.append(
      el("option", {
        text: `${app.label} (${app.package})`,
        attrs: { value: app.package },
      }),
    );
  }
  return datalist;
}

function toolCard(
  wide: boolean,
  iconName: IconName,
  title: MessageKey,
  body: MessageKey,
  ...children: Child[]
): HTMLElement {
  const card = settingsCard(iconName, title, body, ...children);
  if (wide) {
    card.classList.add("tools-wide");
  }
  return card;
}

function renderToolsView(): HTMLElement {
  const view = el("div", { class: "view view-tools" });
  const device = currentDevice();
  if (!device) {
    view.append(
      emptyState(
        "terminal",
        tr("tools.noDevice.title"),
        tr("tools.noDevice.body"),
        el(
          "button",
          {
            class: "btn secondary",
            attrs: { type: "button", "data-focus": "tools-go-overview" },
            on: { click: () => navigate("overview") },
          },
          icon("phone"),
          el("span", { text: tr("apps.goOverview") }),
        ),
      ),
    );
    return view;
  }

  if (
    state.deviceInfoStatus === "idle" &&
    deviceInfoAutoSerial !== device.serial
  ) {
    deviceInfoAutoSerial = device.serial;
    window.setTimeout(() => {
      void loadDeviceInfo(false);
    }, 0);
  }

  view.append(
    el(
      "div",
      { class: "settings-grid tools-grid" },
      renderDeviceInfoCard(device),
      renderWirelessCard(),
      renderLogcatCard(device),
      renderQuickActionsCard(device),
    ),
  );
  return view;
}

function renderDeviceInfoCard(device: Device): HTMLElement {
  const info =
    state.deviceInfo && state.deviceInfo.serial === device.serial
      ? state.deviceInfo
      : null;

  const children: Child[] = [];
  if (!info && state.deviceInfoStatus === "error") {
    children.push(
      el("p", {
        class: "tools-error",
        text: state.deviceInfoError ?? tr("common.error"),
      }),
      el(
        "button",
        {
          class: "btn secondary sm",
          attrs: { type: "button", "data-focus": "tools-device-retry" },
          on: { click: () => void loadDeviceInfo(true) },
        },
        icon("refresh", "icon sm"),
        el("span", { text: tr("common.retry") }),
      ),
    );
  } else if (!info) {
    children.push(
      el(
        "div",
        { class: "inline-loading" },
        spinner("spinner sm"),
        el("span", { text: tr("tools.device.loading") }),
      ),
    );
  } else {
    children.push(
      el(
        "dl",
        { class: "info-list" },
        toolInfoRow(
          tr("tools.device.model"),
          [info.manufacturer, info.model].filter(Boolean).join(" ") ||
            device.serial,
        ),
        toolInfoRow(
          tr("tools.device.android"),
          `${info.androidVersion || "?"} · API ${info.sdk || "?"}`,
        ),
        toolInfoRow(
          tr("tools.device.build"),
          `${info.buildType || "?"}${info.debuggable ? " · debuggable" : ""}`,
        ),
        toolInfoRow(tr("tools.device.abi"), info.abi),
        toolInfoRow(
          tr("tools.device.resolution"),
          `${info.resolution || "?"}${info.density ? ` · ${info.density} dpi` : ""}`,
        ),
        toolInfoRow(tr("tools.device.patch"), info.securityPatch),
        toolInfoRow(
          tr("tools.device.battery"),
          `${info.batteryLevel}% · ${batteryStatusText(info.batteryStatus)} · ${info.batteryTemperatureC.toFixed(1)}°C`,
        ),
        toolInfoRow(
          tr("tools.device.storage"),
          `${formatBytes(info.storageFreeBytes)} / ${formatBytes(info.storageTotalBytes)}`,
        ),
        toolInfoRow(
          tr("tools.device.connection"),
          info.wireless ? tr("tools.device.wireless") : tr("tools.device.usb"),
        ),
        toolInfoRow(tr("tools.device.serial"), info.serial),
      ),
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: { type: "button", "data-focus": "tools-device-refresh" },
          on: { click: () => void loadDeviceInfo(true) },
        },
        icon("refresh", "icon sm"),
        el("span", { text: tr("tools.device.refresh") }),
      ),
    );
  }

  return settingsCard(
    "phone",
    "tools.device.title",
    "tools.device.body",
    ...children,
  );
}

function renderWirelessCard(): HTMLElement {
  const busy = state.wirelessBusy;
  const host = el("input", {
    class: "input",
    attrs: {
      type: "text",
      value: state.wirelessHost,
      placeholder: "192.168.1.50",
      autocomplete: "off",
      spellcheck: "false",
      "data-focus": "tools-wireless-host",
    },
    on: {
      input: (event) => {
        state.wirelessHost = (event.target as HTMLInputElement).value;
      },
    },
  });
  const port = el("input", {
    class: "input",
    attrs: {
      type: "text",
      value: state.wirelessPort,
      inputmode: "numeric",
      "data-focus": "tools-wireless-port",
    },
    on: {
      input: (event) => {
        state.wirelessPort = (event.target as HTMLInputElement).value;
      },
    },
  });
  const pairPort = el("input", {
    class: "input",
    attrs: {
      type: "text",
      value: state.wirelessPairPort,
      inputmode: "numeric",
      "data-focus": "tools-wireless-pair-port",
    },
    on: {
      input: (event) => {
        state.wirelessPairPort = (event.target as HTMLInputElement).value;
      },
    },
  });
  const pairCode = el("input", {
    class: "input",
    attrs: {
      type: "text",
      value: state.wirelessPairCode,
      inputmode: "numeric",
      placeholder: "123456",
      autocomplete: "off",
      "data-focus": "tools-wireless-pair-code",
    },
    on: {
      input: (event) => {
        state.wirelessPairCode = (event.target as HTMLInputElement).value;
      },
    },
  });

  return settingsCard(
    "globe",
    "tools.wireless.title",
    "tools.wireless.body",
    el(
      "div",
      { class: "tools-form-grid" },
      toolField(tr("tools.wireless.host"), host),
      toolField(tr("tools.wireless.port"), port),
    ),
    el(
      "div",
      { class: "tools-button-row" },
      el(
        "button",
        {
          class: "btn primary sm",
          attrs: {
            type: "button",
            disabled: busy,
            "data-focus": "tools-wireless-connect",
          },
          on: { click: () => void wirelessConnectAction() },
        },
        busy ? spinner("spinner sm") : icon("usb", "icon sm"),
        el("span", { text: tr("tools.wireless.connect") }),
      ),
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: {
            type: "button",
            disabled: busy,
            "data-focus": "tools-wireless-disconnect",
          },
          on: { click: () => void wirelessDisconnectAction() },
        },
        el("span", { text: tr("tools.wireless.disconnect") }),
      ),
    ),
    el("div", { class: "tools-divider" }),
    el(
      "div",
      { class: "tools-form-grid" },
      toolField(tr("tools.wireless.pairPort"), pairPort),
      toolField(tr("tools.wireless.pairCode"), pairCode),
    ),
    el(
      "button",
      {
        class: "btn secondary sm",
        attrs: {
          type: "button",
          disabled: busy,
          "data-focus": "tools-wireless-pair",
        },
        on: { click: () => void wirelessPairAction() },
      },
      icon("shield", "icon sm"),
      el("span", { text: tr("tools.wireless.pairConnect") }),
    ),
    state.wirelessMessage
      ? el("pre", {
          class: "tools-status-pre",
          text: state.wirelessMessage,
        })
      : null,
    el(
      "p",
      { class: "notice-inline muted" },
      icon("info", "icon sm"),
      el("span", { text: tr("tools.wireless.hint") }),
    ),
  );
}

function renderLogcatCard(device: Device): HTMLElement {
  const packageInput = el("input", {
    class: "input",
    attrs: {
      type: "text",
      value: state.logcatPackage,
      placeholder: tr("tools.logcat.packagePlaceholder"),
      autocomplete: "off",
      spellcheck: "false",
      list: "tools-logcat-packages",
      "data-focus": "tools-logcat-package",
    },
    on: {
      input: (event) => {
        state.logcatPackage = (event.target as HTMLInputElement).value;
      },
    },
  });
  const level = el(
    "select",
    {
      class: "select",
      attrs: { "data-focus": "tools-logcat-level" },
      on: {
        change: (event) => {
          state.logcatLevel = (event.target as HTMLSelectElement).value;
        },
      },
    },
    ...["V", "D", "I", "W", "E", "F"].map((value) =>
      el("option", {
        text: value,
        attrs: { value, selected: value === state.logcatLevel },
      }),
    ),
  );
  const lines = el(
    "select",
    {
      class: "select",
      attrs: { "data-focus": "tools-logcat-lines" },
      on: {
        change: (event) => {
          state.logcatLines = Number((event.target as HTMLSelectElement).value);
        },
      },
    },
    ...[100, 300, 1000, 2000, 5000].map((value) =>
      el("option", {
        text: String(value),
        attrs: { value: String(value), selected: value === state.logcatLines },
      }),
    ),
  );

  const output =
    state.logcatText ||
    (state.logcatError
      ? state.logcatError
      : state.logcatStatus === "loading"
        ? tr("tools.logcat.loading")
        : tr("tools.logcat.empty"));
  const status = state.logcatError
    ? state.logcatError
    : state.logcatStatus === "loading"
      ? tr("tools.logcat.loading")
      : state.logcatStatus === "ready"
        ? tr("tools.logcat.ready")
        : "";

  return toolCard(
    true,
    "terminal",
    "tools.logcat.title",
    "tools.logcat.body",
    el(
      "div",
      { class: "tools-form-grid logcat-controls" },
      toolField(tr("tools.logcat.package"), packageInput),
      toolField(tr("tools.logcat.level"), level),
      toolField(tr("tools.logcat.lines"), lines),
    ),
    toolPackageDatalist("tools-logcat-packages"),
    el(
      "div",
      { class: "tools-button-row" },
      el(
        "button",
        {
          class: "btn primary sm",
          attrs: { type: "button", "data-focus": "tools-logcat-refresh" },
          on: { click: () => void refreshLogcat(true) },
        },
        icon("refresh", "icon sm"),
        el("span", { text: tr("tools.logcat.refresh") }),
      ),
      el(
        "button",
        {
          class: state.logcatAuto ? "btn primary sm" : "btn ghost sm",
          attrs: {
            type: "button",
            "aria-pressed": state.logcatAuto ? "true" : "false",
            "data-focus": "tools-logcat-auto",
          },
          on: {
            click: () => {
              state.logcatAuto = !state.logcatAuto;
              syncLogcatTimer();
              render();
            },
          },
        },
        icon("activity", "icon sm"),
        el("span", {
          text: state.logcatAuto
            ? tr("tools.logcat.autoOn")
            : tr("tools.logcat.autoOff"),
        }),
      ),
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: { type: "button", "data-focus": "tools-logcat-clear" },
          on: { click: () => void clearLogcatAction(device) },
        },
        icon("trash", "icon sm"),
        el("span", { text: tr("tools.logcat.clear") }),
      ),
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: { type: "button", "data-focus": "tools-logcat-copy" },
          on: {
            click: () => void copyToolText(state.logcatText, "tools.logcat.copied"),
          },
        },
        icon("copy", "icon sm"),
        el("span", { text: tr("tools.logcat.copy") }),
      ),
    ),
    el("pre", {
      class: "tools-log-output",
      attrs: { id: "tools-logcat-output" },
      text: output,
    }),
    el("p", {
      class: "tools-status",
      attrs: { id: "tools-logcat-status" },
      text: status,
    }),
  );
}

function renderQuickActionsCard(device: Device): HTMLElement {
  const packageInput = el("input", {
    class: "input",
    attrs: {
      type: "text",
      value: state.toolPackage,
      placeholder: "com.example.app",
      autocomplete: "off",
      spellcheck: "false",
      list: "tools-action-packages",
      "data-focus": "tools-action-package",
    },
    on: {
      input: (event) => {
        state.toolPackage = (event.target as HTMLInputElement).value;
        state.confirmClearPackage = null;
      },
    },
  });
  const apkPath = el("input", {
    class: "input",
    attrs: {
      type: "text",
      value: state.apkPath,
      placeholder: "/path/to/app.apk",
      autocomplete: "off",
      spellcheck: "false",
      "data-focus": "tools-action-apk",
    },
    on: {
      input: (event) => {
        state.apkPath = (event.target as HTMLInputElement).value;
      },
    },
  });
  const busy = state.toolBusy !== null;

  const clearLabel =
    state.confirmClearPackage && state.confirmClearPackage === state.toolPackage.trim()
      ? tr("tools.quick.confirmClear")
      : tr("tools.quick.clearData");

  return toolCard(
    true,
    "apps",
    "tools.quick.title",
    "tools.quick.body",
    toolField(tr("tools.quick.package"), packageInput),
    toolPackageDatalist("tools-action-packages"),
    el(
      "div",
      { class: "tools-button-row" },
      el(
        "button",
        {
          class: "btn secondary sm",
          attrs: {
            type: "button",
            disabled: busy,
            "data-focus": "tools-action-inspect",
          },
          on: {
            click: () =>
              void runToolAction(
                "inspect",
                () => {
                  const pkg = requireToolPackage();
                  return api.appPackageInfo(device.serial, pkg);
                },
                "tools.quick.inspected",
              ),
          },
        },
        icon("info", "icon sm"),
        el("span", { text: tr("tools.quick.inspect") }),
      ),
      el(
        "button",
        {
          class: "btn secondary sm",
          attrs: {
            type: "button",
            disabled: busy,
            "data-focus": "tools-action-force-stop",
          },
          on: {
            click: () =>
              void runToolAction(
                "force-stop",
                () => {
                  const pkg = requireToolPackage();
                  return api.forceStopApp(device.serial, pkg);
                },
                "tools.quick.stopped",
              ),
          },
        },
        icon("close", "icon sm"),
        el("span", { text: tr("tools.quick.forceStop") }),
      ),
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: {
            type: "button",
            disabled: busy,
            "data-focus": "tools-action-pull-apk",
          },
          on: {
            click: () =>
              void runToolAction(
                "pull-apk",
                () => {
                  const pkg = requireToolPackage();
                  return api.pullApk(device.serial, pkg);
                },
                "tools.quick.pulled",
              ),
          },
        },
        icon("arrow", "icon sm"),
        el("span", { text: tr("tools.quick.pullApk") }),
      ),
      el(
        "button",
        {
          class:
            state.confirmClearPackage === state.toolPackage.trim()
              ? "btn danger-ghost sm"
              : "btn ghost sm",
          attrs: {
            type: "button",
            disabled: busy,
            "data-focus": "tools-action-clear-data",
          },
          on: {
            click: () => {
              let pkg: string;
              try {
                pkg = requireToolPackage();
              } catch (error) {
                toast("error", errorText(error));
                return;
              }
              if (state.confirmClearPackage !== pkg) {
                state.confirmClearPackage = pkg;
                render();
                return;
              }
              void runToolAction(
                "clear-data",
                () => {
                  state.confirmClearPackage = null;
                  return api.clearAppData(device.serial, pkg);
                },
                "tools.quick.dataCleared",
              );
            },
          },
        },
        icon("trash", "icon sm"),
        el("span", { text: clearLabel }),
      ),
    ),
    el(
      "div",
      { class: "tools-form-grid" },
      toolField(tr("tools.quick.apkPath"), apkPath),
      el(
        "button",
        {
          class: "btn secondary sm",
          attrs: {
            type: "button",
            disabled: busy,
            "data-focus": "tools-action-install",
          },
          on: {
            click: () =>
              void runToolAction(
                "install",
                () => {
                  const path = state.apkPath.trim();
                  if (!path) {
                    throw new Error(tr("tools.quick.needApk"));
                  }
                  return api.installApk(device.serial, path);
                },
                "tools.quick.installed",
              ),
          },
        },
        icon("play", "icon sm"),
        el("span", { text: tr("tools.quick.install") }),
      ),
    ),
    el(
      "div",
      { class: "tools-button-row" },
      el(
        "button",
        {
          class: "btn secondary sm",
          attrs: {
            type: "button",
            disabled: busy,
            "data-focus": "tools-action-screenshot",
          },
          on: {
            click: () =>
              void runToolAction(
                "screenshot",
                () => api.captureScreenshot(device.serial),
                "tools.quick.screenshotTaken",
              ),
          },
        },
        icon("monitor", "icon sm"),
        el("span", { text: tr("tools.quick.screenshot") }),
      ),
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: {
            type: "button",
            disabled: busy || !state.toolOutput,
            "data-focus": "tools-action-copy-output",
          },
          on: {
            click: () =>
              void copyToolText(state.toolOutput, "tools.quick.copied"),
          },
        },
        icon("copy", "icon sm"),
        el("span", { text: tr("tools.quick.copyOutput") }),
      ),
    ),
    el("pre", {
      class: "tools-output",
      attrs: { id: "tools-action-output" },
      text: state.toolOutput || tr("tools.quick.outputEmpty"),
    }),
  );
}

function requireToolPackage(): string {
  const pkg = state.toolPackage.trim();
  if (!pkg) {
    throw new Error(tr("tools.quick.needPackage"));
  }
  return pkg;
}

async function loadDeviceInfo(notify: boolean): Promise<void> {
  const device = currentDevice();
  if (!device) {
    state.deviceInfo = null;
    state.deviceInfoStatus = "idle";
    state.deviceInfoError = null;
    return;
  }
  state.deviceInfoStatus = "loading";
  state.deviceInfoError = null;
  if (state.route === "tools") {
    render();
  }
  try {
    const info = await api.getDeviceInfo(device.serial);
    if (currentDevice()?.serial !== device.serial) {
      return;
    }
    state.deviceInfo = info;
    state.deviceInfoStatus = "ready";
    state.deviceInfoError = null;
    if (notify) {
      toast("success", tr("tools.device.loaded"));
    }
  } catch (error) {
    if (currentDevice()?.serial !== device.serial) {
      return;
    }
    state.deviceInfoStatus = "error";
    state.deviceInfoError = errorText(error);
    if (notify) {
      toastWithDetail(tr("tools.device.failed"), state.deviceInfoError);
    }
  }
  if (state.route === "tools") {
    render();
  }
}

async function refreshLogcat(manual: boolean): Promise<void> {
  const device = currentDevice();
  if (!device) {
    return;
  }
  if (manual) {
    state.logcatStatus = "loading";
    state.logcatError = null;
    updateLogcatView();
  }
  try {
    const text = await api.readLogcat(
      device.serial,
      state.logcatPackage,
      state.logcatLines,
      state.logcatLevel,
    );
    if (currentDevice()?.serial !== device.serial) {
      return;
    }
    state.logcatText = text;
    state.logcatStatus = "ready";
    state.logcatError = null;
  } catch (error) {
    state.logcatStatus = "error";
    state.logcatError = errorText(error);
    if (manual) {
      toastWithDetail(tr("tools.logcat.failed"), state.logcatError);
    }
  }
  updateLogcatView();
}

function updateLogcatView(): void {
  const output = document.getElementById("tools-logcat-output");
  if (output) {
    const text =
      state.logcatText ||
      (state.logcatError
        ? state.logcatError
        : state.logcatStatus === "loading"
          ? tr("tools.logcat.loading")
          : tr("tools.logcat.empty"));
    if (output.textContent !== text) {
      output.textContent = text;
    }
    output.scrollTop = output.scrollHeight;
  }
  const status = document.getElementById("tools-logcat-status");
  if (status) {
    status.textContent = state.logcatError
      ? state.logcatError
      : state.logcatStatus === "loading"
        ? tr("tools.logcat.loading")
        : state.logcatStatus === "ready"
          ? tr("tools.logcat.ready")
          : "";
  }
}

async function clearLogcatAction(device: Device): Promise<void> {
  try {
    await api.clearLogcat(device.serial);
    state.logcatText = "";
    state.logcatStatus = "idle";
    state.logcatError = null;
    updateLogcatView();
    toast("success", tr("tools.logcat.cleared"));
  } catch (error) {
    toastWithDetail(tr("tools.logcat.failed"), errorText(error));
  }
}

async function copyToolText(text: string, successKey: MessageKey): Promise<void> {
  if (!text) {
    return;
  }
  try {
    await navigator.clipboard.writeText(text);
    toast("success", tr(successKey));
    return;
  } catch {
    // Fall back to a temporary textarea (some WebKit builds block the API).
  }
  try {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.append(area);
    area.select();
    document.execCommand("copy");
    area.remove();
    toast("success", tr(successKey));
  } catch {
    toast("error", tr("tools.copyFailed"));
  }
}

async function runToolAction(
  key: string,
  action: () => Promise<string | void>,
  successKey: MessageKey,
): Promise<void> {
  if (state.toolBusy) {
    return;
  }
  state.toolBusy = key;
  state.confirmClearPackage = null;
  state.toolOutput = tr("tools.quick.running");
  render();
  try {
    const result = await action();
    state.toolOutput =
      typeof result === "string" && result.trim()
        ? result.trim()
        : tr(successKey);
    toast("success", tr(successKey));
    if (key === "pull-apk" || key === "screenshot") {
      if (typeof result === "string" && result.trim()) {
        toast("info", result.trim());
      }
    }
  } catch (error) {
    const detail = errorText(error);
    state.toolOutput = detail;
    toastWithDetail(tr("tools.quick.failed"), detail);
  } finally {
    state.toolBusy = null;
    render();
  }
}

function wirelessAddress(port: string, fallback = "5555"): string {
  const host = state.wirelessHost.trim();
  if (!host) {
    throw new Error(tr("tools.wireless.needHost"));
  }
  const value = port.trim();
  return `${host}:${value || fallback}`;
}

async function wirelessConnectAction(): Promise<void> {
  if (state.wirelessBusy) {
    return;
  }
  let address: string;
  try {
    address = wirelessAddress(state.wirelessPort);
  } catch (error) {
    toast("error", errorText(error));
    return;
  }
  state.wirelessBusy = true;
  state.wirelessMessage = tr("tools.wireless.connecting", { address });
  render();
  try {
    const message = await api.wirelessConnect(address);
    state.wirelessMessage = message || tr("tools.wireless.connected", { address });
    toast("success", tr("tools.wireless.connected", { address }));
    await scanDevices(false);
  } catch (error) {
    const detail = errorText(error);
    state.wirelessMessage = detail;
    toastWithDetail(tr("tools.wireless.failed"), detail);
  } finally {
    state.wirelessBusy = false;
    if (state.route === "tools") {
      render();
    }
  }
}

async function wirelessPairAction(): Promise<void> {
  if (state.wirelessBusy) {
    return;
  }
  let pairAddress: string;
  let connectAddress: string;
  try {
    pairAddress = wirelessAddress(state.wirelessPairPort, "37000");
    connectAddress = wirelessAddress(state.wirelessPort);
  } catch (error) {
    toast("error", errorText(error));
    return;
  }
  const code = state.wirelessPairCode.trim();
  if (!/^\d{1,12}$/.test(code)) {
    toast("error", tr("tools.wireless.needCode"));
    return;
  }
  state.wirelessBusy = true;
  state.wirelessMessage = tr("tools.wireless.pairing", { address: pairAddress });
  render();
  try {
    const paired = await api.wirelessPair(pairAddress, code);
    const connected = await api.wirelessConnect(connectAddress);
    state.wirelessMessage = `${paired}\n${connected}`.trim();
    state.wirelessPairCode = "";
    toast("success", tr("tools.wireless.paired", { address: connectAddress }));
    await scanDevices(false);
  } catch (error) {
    const detail = errorText(error);
    state.wirelessMessage = detail;
    toastWithDetail(tr("tools.wireless.failed"), detail);
  } finally {
    state.wirelessBusy = false;
    if (state.route === "tools") {
      render();
    }
  }
}

async function wirelessDisconnectAction(): Promise<void> {
  if (state.wirelessBusy) {
    return;
  }
  let address: string;
  try {
    address = wirelessAddress(state.wirelessPort);
  } catch (error) {
    toast("error", errorText(error));
    return;
  }
  state.wirelessBusy = true;
  state.wirelessMessage = tr("tools.wireless.disconnecting", { address });
  render();
  try {
    const message = await api.wirelessDisconnect(address);
    state.wirelessMessage = message || tr("tools.wireless.disconnected", { address });
    toast("success", tr("tools.wireless.disconnected", { address }));
    await scanDevices(false);
  } catch (error) {
    const detail = errorText(error);
    state.wirelessMessage = detail;
    toastWithDetail(tr("tools.wireless.failed"), detail);
  } finally {
    state.wirelessBusy = false;
    if (state.route === "tools") {
      render();
    }
  }
}


/* ------------------------------------------------------------------ */
/* UI hierarchy 3D inspector                                           */
/* ------------------------------------------------------------------ */

let inspectorAutoSerial: string | null = null;
let inspectorSnapshotRequest = 0;
let inspectorRenderToken = 0;
let inspector3d: Inspector3DController | null = null;
let inspector3dKey: string | null = null;
let ui3dDrag: {
  pointerId: number;
  startX: number;
  startY: number;
  rotX: number;
  rotZ: number;
  moved: boolean;
} | null = null;

function parseUiHierarchy(xml: string): { root: UiNode; nodes: UiNode[] } {
  const doc = new DOMParser().parseFromString(xml, "application/xml");
  if (doc.querySelector("parsererror")) {
    throw new Error("Invalid UI hierarchy XML");
  }
  let nextId = 1;
  const nodes: UiNode[] = [];
  const parseBounds = (raw: string): UiNode["bounds"] => {
    const match = /\[(-?\d+),(-?\d+)\]\[(-?\d+),(-?\d+)\]/.exec(raw ?? "");
    if (!match) {
      return { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 };
    }
    const left = Number(match[1]);
    const top = Number(match[2]);
    const right = Number(match[3]);
    const bottom = Number(match[4]);
    return {
      left,
      top,
      right,
      bottom,
      width: Math.max(0, right - left),
      height: Math.max(0, bottom - top),
    };
  };
  const parseElement = (
    element: Element,
    depth: number,
    childIndex: number,
    parentId: number | null,
  ): UiNode => {
    const id = nextId++;
    const className = element.getAttribute("class") ?? "";
    const node: UiNode = {
      id,
      depth,
      childIndex,
      className,
      shortClass: className.split(".").pop() || className || "Node",
      packageName: element.getAttribute("package") ?? "",
      text: element.getAttribute("text") ?? "",
      resourceId: element.getAttribute("resource-id") ?? "",
      contentDesc: element.getAttribute("content-desc") ?? "",
      bounds: parseBounds(element.getAttribute("bounds") ?? ""),
      clickable: element.getAttribute("clickable") === "true",
      longClickable: element.getAttribute("long-clickable") === "true",
      scrollable: element.getAttribute("scrollable") === "true",
      checkable: element.getAttribute("checkable") === "true",
      checked: element.getAttribute("checked") === "true",
      enabled: element.getAttribute("enabled") !== "false",
      focused: element.getAttribute("focused") === "true",
      selected: element.getAttribute("selected") === "true",
      password: element.getAttribute("password") === "true",
      children: [],
      parentId,
    };
    nodes.push(node);
    let index = 0;
    for (const child of Array.from(element.children)) {
      if (child.tagName.toLowerCase() !== "node") {
        continue;
      }
      node.children.push(parseElement(child, depth + 1, index++, id));
    }
    return node;
  };
  const rootElement = doc.querySelector("hierarchy > node");
  if (!rootElement) {
    throw new Error("UI hierarchy contains no nodes");
  }
  const root = parseElement(rootElement, 0, 0, null);
  return { root, nodes };
}

function makeUiBounds(
  left: number,
  top: number,
  right: number,
  bottom: number,
): UiNode["bounds"] {
  return {
    left,
    top,
    right,
    bottom,
    width: Math.max(0, right - left),
    height: Math.max(0, bottom - top),
  };
}

function intersectUiBounds(
  outer: UiNode["bounds"],
  inner: UiNode["bounds"],
): UiNode["bounds"] {
  const left = Math.max(outer.left, inner.left);
  const top = Math.max(outer.top, inner.top);
  const right = Math.min(outer.right, inner.right);
  const bottom = Math.min(outer.bottom, inner.bottom);
  if (right <= left || bottom <= top) {
    return { left, top, right: left, bottom: top, width: 0, height: 0 };
  }
  return makeUiBounds(left, top, right, bottom);
}

function viewResourceKey(resourceId: string): string {
  const slash = resourceId.lastIndexOf("/");
  return slash >= 0 ? resourceId.slice(slash + 1) : resourceId;
}

/**
 * Parse the real Android View hierarchy from `dumpsys activity top`.
 *
 * `dumpsys` prints every View with its parent-relative bounds, visibility
 * flags and resource id; we convert those to window coordinates, clip each
 * View to its ancestors (so RecyclerView rows off screen are excluded) and
 * copy text/content-description/flags from the matching accessibility node.
 * Returns `null` when the dump has no usable hierarchy so the caller can keep
 * the accessibility-only tree.
 */
function parseViewHierarchy(
  dump: string,
  xmlRoot: UiNode,
  xmlNodes: UiNode[],
): { root: UiNode; nodes: UiNode[] } | null {
  const lines = dump.split(/\r?\n/);
  type Block = { start: number; end: number; component: string };
  const blocks: Block[] = [];
  for (let i = 0; i < lines.length; i++) {
    const match = /^\s{0,8}ACTIVITY\s+(\S+)/.exec(lines[i]);
    if (!match) {
      continue;
    }
    if (blocks.length > 0) {
      blocks[blocks.length - 1].end = i;
    }
    blocks.push({ start: i, end: lines.length, component: match[1] });
  }

  type Pick = {
    vhIndex: number;
    vhEnd: number;
    score: number;
    packageName: string;
    activityName: string;
  };
  let best: Pick | null = null;
  for (const block of blocks) {
    let vhIndex = -1;
    for (let i = block.start; i < block.end; i++) {
      if (lines[i].trim() === "View Hierarchy:") {
        vhIndex = i;
        break;
      }
    }
    if (vhIndex < 0) {
      continue;
    }
    const meta = lines.slice(block.start, vhIndex).join("\n");
    const slash = block.component.indexOf("/");
    const componentPackage =
      slash >= 0 ? block.component.slice(0, slash) : block.component;
    const activityName = slash >= 0 ? block.component.slice(slash + 1) : "";
    const resumed = /mResumed=true/.test(meta);
    const notStopped = /mStopped=false/.test(meta);
    const hasFocus = /mHasWindowFocus=true/.test(meta);
    const visibleWindow = /mWindowVisibility=0/.test(meta);
    let score = 0;
    if (resumed) score += 8;
    if (notStopped) score += 2;
    if (hasFocus) score += 8;
    if (visibleWindow) score += 4;
    if (componentPackage === xmlRoot.packageName) score += 6;
    // Other displays in `dumpsys activity top` can also have a resumed
    // activity; keep only blocks whose window size matches the dump that
    // `uiautomator` captured.
    const boundsMatches = [
      ...meta.matchAll(
        /m(?:App)?Bounds=Rect\((-?\d+),\s*(-?\d+)\s*-\s*(-?\d+),\s*(-?\d+)\)/g,
      ),
    ];
    if (boundsMatches.length > 0) {
      const geometryMatches = boundsMatches.some((match) => {
        const width = Number(match[3]) - Number(match[1]);
        const height = Number(match[4]) - Number(match[2]);
        return (
          width === xmlRoot.bounds.width &&
          height === xmlRoot.bounds.height
        );
      });
      if (!geometryMatches) {
        continue;
      }
      score += 5;
    }
    const vhIndent = lines[vhIndex].search(/\S/);
    let vhEnd = vhIndex + 1;
    for (; vhEnd < block.end; vhEnd++) {
      const raw = lines[vhEnd];
      if (!raw.trim()) {
        continue;
      }
      if (raw.search(/\S/) <= vhIndent) {
        break;
      }
    }
    const packageName = componentPackage || xmlRoot.packageName;
    if (packageName && (!best || score > best.score)) {
      best = { vhIndex, vhEnd, score, packageName, activityName };
    }
  }
  if (!best || best.score <= 0) {
    return null;
  }

  const pkg = best.packageName;
  const rootFrame = makeUiBounds(
    xmlRoot.bounds.left,
    xmlRoot.bounds.top,
    xmlRoot.bounds.right,
    xmlRoot.bounds.bottom,
  );
  const nodes: UiNode[] = [];
  let rootNode: UiNode | null = null;
  let nextId = 1;
  type StackEntry = {
    indent: number;
    absLeft: number;
    absTop: number;
    clip: UiNode["bounds"];
    node: UiNode | null;
  };
  const stack: StackEntry[] = [];
  const rootDecorRe = /^(\s*)DecorView@[0-9a-fA-F]+\[([^\]]*)\]\s*$/;
  const viewRe =
    /^(\s*)([A-Za-z_$][\w.$]*)\{(?:[0-9a-fA-F]+)\s+(\S+)\s+(\S+)\s+(-?\d+),(-?\d+)-(-?\d+),(-?\d+)(.*)\}\s*$/;
  const makeBlankNode = (
    className: string,
    depth: number,
    parent: UiNode | null,
    bounds: UiNode["bounds"],
    resourceId: string,
  ): UiNode => ({
    id: nextId++,
    depth,
    childIndex: parent ? parent.children.length : 0,
    className,
    shortClass: className.split(".").pop() || className || "View",
    packageName: pkg,
    text: "",
    resourceId,
    contentDesc: "",
    bounds,
    clickable: false,
    longClickable: false,
    scrollable: false,
    checkable: false,
    checked: false,
    enabled: true,
    focused: false,
    selected: false,
    password: false,
    children: [],
    parentId: parent ? parent.id : null,
  });

  for (let i = best.vhIndex + 1; i < best.vhEnd; i++) {
    const raw = lines[i];
    if (!raw.trim()) {
      continue;
    }
    const indent = raw.search(/\S/);
    while (stack.length > 0 && stack[stack.length - 1].indent >= indent) {
      stack.pop();
    }
    const parentEntry = stack.length > 0 ? stack[stack.length - 1] : null;
    const parentNode = parentEntry?.node ?? null;

    const decor = rootDecorRe.exec(raw);
    if (decor) {
      if (rootNode) {
        continue;
      }
      const node = makeBlankNode("DecorView", 0, null, rootFrame, "");
      rootNode = node;
      nodes.push(node);
      stack.push({
        indent,
        absLeft: rootFrame.left,
        absTop: rootFrame.top,
        clip: rootFrame,
        node,
      });
      continue;
    }

    const match = viewRe.exec(raw);
    if (!match) {
      continue;
    }
    const className = match[2];
    const flags = match[3];
    const localLeft = Number(match[5]);
    const localTop = Number(match[6]);
    const localRight = Number(match[7]);
    const localBottom = Number(match[8]);
    const rest = match[9] ?? "";
    const idMatch = /#([0-9a-fA-F]+)(?:\s+(\S+))?/.exec(rest);
    let resourceId = idMatch?.[2] ?? "";
    if (resourceId.startsWith("app:id/")) {
      resourceId = `${pkg}:id/${resourceId.slice("app:id/".length)}`;
    }
    const absLeft = (parentEntry?.absLeft ?? 0) + localLeft;
    const absTop = (parentEntry?.absTop ?? 0) + localTop;
    const rawBounds = makeUiBounds(
      absLeft,
      absTop,
      absLeft + Math.max(0, localRight - localLeft),
      absTop + Math.max(0, localBottom - localTop),
    );
    const parentClip = parentEntry?.clip ?? rootFrame;
    const clip = intersectUiBounds(parentClip, rawBounds);
    const visibleFlag = flags.startsWith("V");
    const parentActive = parentEntry ? parentNode !== null : true;
    const active =
      parentActive && visibleFlag && clip.width > 0 && clip.height > 0;
    let node: UiNode | null = null;
    if (active) {
      node = makeBlankNode(
        className,
        parentNode ? parentNode.depth + 1 : 0,
        parentNode,
        clip,
        resourceId,
      );
      nodes.push(node);
      if (parentNode) {
        parentNode.children.push(node);
      } else if (!rootNode) {
        rootNode = node;
      }
    }
    stack.push({
      indent,
      absLeft,
      absTop,
      clip,
      node,
    });
  }
  if (!rootNode || nodes.length === 0) {
    return null;
  }

  // Merge accessibility metadata (text, content descriptions, input flags)
  // onto matching real Views using resource id and visible bounds.
  const boundsKey = (bounds: UiNode["bounds"]) =>
    `${bounds.left},${bounds.top},${bounds.width},${bounds.height}`;
  const xmlById = new Map<string, UiNode>();
  const xmlByClass = new Map<string, UiNode>();
  const xmlByBounds = new Map<string, UiNode[]>();
  for (const xmlNode of xmlNodes) {
    const bKey = boundsKey(xmlNode.bounds);
    if (xmlNode.resourceId) {
      xmlById.set(`${xmlNode.resourceId}|${bKey}`, xmlNode);
      xmlById.set(`${viewResourceKey(xmlNode.resourceId)}|${bKey}`, xmlNode);
    }
    xmlByClass.set(`${xmlNode.shortClass}|${bKey}`, xmlNode);
    const list = xmlByBounds.get(bKey) ?? [];
    list.push(xmlNode);
    xmlByBounds.set(bKey, list);
  }
  for (const view of nodes) {
    const bKey = boundsKey(view.bounds);
    let xmlMatch: UiNode | undefined;
    if (view.resourceId) {
      xmlMatch =
        xmlById.get(`${view.resourceId}|${bKey}`) ??
        xmlById.get(`${viewResourceKey(view.resourceId)}|${bKey}`);
    }
    if (!xmlMatch) {
      xmlMatch = xmlByClass.get(`${view.shortClass}|${bKey}`);
    }
    if (!xmlMatch) {
      const candidates = xmlByBounds.get(bKey);
      if (candidates?.length === 1) {
        xmlMatch = candidates[0];
      }
    }
    if (!xmlMatch) {
      continue;
    }
    view.text = xmlMatch.text;
    view.contentDesc = xmlMatch.contentDesc;
    view.clickable = xmlMatch.clickable;
    view.longClickable = xmlMatch.longClickable;
    view.scrollable = xmlMatch.scrollable;
    view.checkable = xmlMatch.checkable;
    view.checked = xmlMatch.checked;
    view.enabled = xmlMatch.enabled;
    view.focused = xmlMatch.focused;
    view.selected = xmlMatch.selected;
    view.password = xmlMatch.password;
    if (!view.resourceId && xmlMatch.resourceId) {
      view.resourceId = xmlMatch.resourceId;
    }
  }

  return { root: rootNode, nodes };
}

function inspectorNodeKind(node: UiNode): ReturnType<typeof uiNodeKind> {
  return uiNodeKind(node);
}

function inspector3dSceneKey(root: UiNode, insp: InspectorState): string {
  return [
    root.packageName,
    root.bounds.left,
    root.bounds.top,
    root.bounds.width,
    root.bounds.height,
    insp.nodes.length,
    insp.updatedAt?.getTime() ?? 0,
  ].join("|");
}

/**
 * Dispose the current WebGL scene, returning its camera pose so a re-render of
 * the same hierarchy (for example when the native snapshot arrives) can keep
 * the user's viewpoint.
 */
function takeInspector3dView(): { key: string; view: Inspector3DView } | null {
  if (!inspector3d) {
    inspector3dKey = null;
    return null;
  }
  const saved =
    inspector3dKey !== null
      ? { key: inspector3dKey, view: inspector3d.getView() }
      : null;
  inspector3d.dispose();
  inspector3d = null;
  inspector3dKey = null;
  return saved;
}

function inspectorModeBadge(mode: "webgl" | "css"): void {
  const viewport = document.querySelector<HTMLElement>(".ui3d-viewport");
  if (viewport) {
    viewport.dataset.renderer = mode;
  }
  const badge = document.querySelector<HTMLElement>(
    '[data-focus="inspector-renderer"]',
  );
  if (badge) {
    badge.textContent = tr(
      mode === "webgl"
        ? "inspector.renderer.webgl"
        : "inspector.renderer.css",
    );
  }
}

function syncInspectorContentButton(): void {
  const button = document.querySelector<HTMLButtonElement>(
    '[data-focus="inspector-toggle-content"]',
  );
  if (!button) {
    return;
  }
  const insp = state.inspector;
  const active = insp.showContent && Boolean(insp.contentUrl);
  button.disabled = !insp.contentUrl;
  button.classList.toggle("primary", active);
  button.classList.toggle("ghost", !active);
  button.setAttribute("aria-pressed", active ? "true" : "false");
}

function toggleInspectorContent(): void {
  const insp = state.inspector;
  if (!insp.contentUrl) {
    return;
  }
  insp.showContent = !insp.showContent;
  inspector3d?.setShowContent(insp.showContent);
  updateInspectorPlaneFocus();
  syncInspectorContentButton();
}

function refreshInspectorSidebarFromState(): void {
  const side = document.querySelector<HTMLElement>(".ui3d-side");
  if (!side) {
    return;
  }
  const tree = side.querySelector<HTMLElement>(".ui3d-tree");
  const scrollTop = tree?.scrollTop ?? 0;
  const filterFocused =
    document.activeElement?.getAttribute("data-focus") ===
    "inspector-tree-filter";
  const next = renderInspectorSidebar(state.inspector);
  side.replaceWith(next);
  const nextTree = next.querySelector<HTMLElement>(".ui3d-tree");
  if (nextTree) {
    nextTree.scrollTop = scrollTop;
  }
  if (filterFocused) {
    next
      .querySelector<HTMLElement>('[data-focus="inspector-tree-filter"]')
      ?.focus({ preventScroll: true });
  }
}

function updateInspectorPlaneFocus(): void {
  const insp = state.inspector;
  const isolated = insp.focusMode === "subtree" && insp.selectedId !== null;
  const subtree = isolated
    ? inspectorSubtreeIds(insp.nodes, insp.selectedId)
    : null;
  for (const plane of document.querySelectorAll<HTMLElement>(".ui3d-plane")) {
    const id = Number(plane.dataset.nodeId);
    const hidden = subtree !== null && !subtree.has(id);
    plane.classList.toggle("is-hidden", hidden);
    plane.classList.toggle("is-selected", id === insp.selectedId);
    plane.classList.toggle(
      "is-dimmed",
      !isolated && insp.selectedId !== null && id !== insp.selectedId,
    );
    plane.classList.remove("is-branch");
  }
  const snapshot = document.querySelector<HTMLElement>(".ui3d-snapshot");
  if (snapshot) {
    snapshot.style.display = insp.showContent && !isolated ? "" : "none";
  }
  const scene = document.querySelector<HTMLElement>(".ui3d-scene");
  scene?.classList.toggle("has-snapshot", insp.showContent && !isolated);
  syncInspectorLayerCount();
  syncInspectorFocusControls();
}

function clearInspectorFocus(): void {
  const insp = state.inspector;
  insp.selectedId = null;
  insp.focusMode = "all";
  inspector3d?.setSelected(null);
  inspector3d?.setIsolate(false);
  updateInspectorPlaneFocus();
  refreshInspectorSidebarFromState();
}

function selectInspectorNode(
  nodeId: number,
  mode: "focus" | "subtree" = "focus",
): void {
  const insp = state.inspector;
  if (!insp.nodes.some((node) => node.id === nodeId)) {
    return;
  }
  // Clicking the same layer again clears the focus; right-click uses subtree
  // isolation, left-click uses the softer focus/dim mode.
  const same = insp.selectedId === nodeId && insp.focusMode === mode;
  const nextId = same ? null : nodeId;
  insp.selectedId = nextId;
  insp.focusMode = nextId === null ? "all" : mode;
  inspector3d?.setSelected(nextId);
  inspector3d?.setIsolate(insp.focusMode === "subtree");
  updateInspectorPlaneFocus();
  refreshInspectorSidebarFromState();
}

function inspectorNodeLabel(node: UiNode): string {
  const resource = node.resourceId.includes("/")
    ? node.resourceId.split("/").pop() ?? ""
    : node.resourceId;
  const label = node.text || node.contentDesc || resource || node.shortClass;
  return label.length > 26 ? `${label.slice(0, 25)}…` : label;
}

function inspectorSubtreeIds(
  nodes: UiNode[],
  selectedId: number | null,
): Set<number> {
  const ids = new Set<number>();
  if (selectedId === null) {
    return ids;
  }
  const byId = new Map<number, UiNode>();
  for (const node of nodes) {
    byId.set(node.id, node);
  }
  const selected = byId.get(selectedId);
  if (!selected) {
    return ids;
  }
  ids.add(selectedId);
  const stack = [...selected.children];
  while (stack.length > 0) {
    const node = stack.pop();
    if (!node || ids.has(node.id)) {
      continue;
    }
    ids.add(node.id);
    stack.push(...node.children);
  }
  return ids;
}

function syncInspectorLayerCount(): void {
  const badge = document.querySelector<HTMLElement>(
    '[data-focus="inspector-layer-count"]',
  );
  if (!badge) {
    return;
  }
  const insp = state.inspector;
  const maxDepth = insp.nodes.reduce(
    (maximum, node) => Math.max(maximum, node.depth),
    0,
  );
  const isolated = insp.focusMode === "subtree" && insp.selectedId !== null;
  const visible = isolated
    ? inspectorSubtreeIds(insp.nodes, insp.selectedId).size
    : insp.nodes.length;
  badge.textContent = isolated
    ? tr("inspector.layerCountIsolated", {
        visible,
        total: insp.nodes.length,
        depth: maxDepth,
      })
    : tr("inspector.layerCount", {
        count: insp.nodes.length,
        depth: maxDepth,
      });
}

function syncInspectorFocusControls(): void {
  const button = document.querySelector<HTMLButtonElement>(
    '[data-focus="inspector-focus-clear"]',
  );
  if (!button) {
    return;
  }
  const active = state.inspector.selectedId !== null;
  button.disabled = !active;
  const label = button.querySelector("span:last-child");
  if (label) {
    label.textContent = tr(
      state.inspector.focusMode === "subtree"
        ? "inspector.exitIsolate"
        : "inspector.showAll",
    );
  }
}

function inspectorGapPx(explode: number): number {
  // Generous Z spacing: the slider is a real modelling control, and the
  // top end should remain readable even for deeply nested real View trees.
  return 10 + (Math.min(100, Math.max(0, explode)) / 100) * 140;
}

function applyInspectorTransform(): void {
  const scene = document.querySelector<HTMLElement>(".ui3d-scene");
  if (!scene) {
    return;
  }
  const { rotX, rotZ, zoom, fitScale } = state.inspector;
  scene.style.transform = `rotateX(${rotX}deg) rotateZ(${rotZ}deg) scale(${fitScale * zoom})`;
}

function applyInspectorGap(): void {
  const gap = inspectorGapPx(state.inspector.explode);
  inspector3d?.setGap(gap);
  for (const plane of document.querySelectorAll<HTMLElement>(
    ".ui3d-plane, .ui3d-snapshot",
  )) {
    const offset = Number(plane.dataset.depthOffset ?? "0");
    plane.style.transform = `translateZ(${(offset * gap).toFixed(2)}px)`;
  }
}

function fitInspectorScene(): void {
  const viewport = document.querySelector<HTMLElement>(".ui3d-viewport");
  const scene = document.querySelector<HTMLElement>(".ui3d-scene");
  const root = state.inspector.root;
  if (!viewport || !scene || !root) {
    return;
  }
  const width = Math.max(1, root.bounds.width);
  const height = Math.max(1, root.bounds.height);
  const fit = Math.min(
    (viewport.clientWidth - 48) / width,
    (viewport.clientHeight - 48) / height,
  );
  state.inspector.fitScale = Math.max(0.05, Math.min(4, Number.isFinite(fit) ? fit : 1));
  scene.style.width = `${width}px`;
  scene.style.height = `${height}px`;
  scene.style.marginLeft = `${-width / 2}px`;
  scene.style.marginTop = `${-height / 2}px`;
  applyInspectorGap();
  applyInspectorTransform();
}

function resetInspectorView(): void {
  const insp = state.inspector;
  insp.explode = 45;
  insp.rotX = 52;
  insp.rotZ = -28;
  insp.zoom = 1;
  const slider = document.querySelector<HTMLInputElement>(
    '[data-focus="inspector-explode"]',
  );
  if (slider) {
    slider.value = String(insp.explode);
  }
  const label = document.getElementById("inspector-explode-value");
  if (label) {
    label.textContent = `${insp.explode}%`;
  }
  applyInspectorGap();
  applyInspectorTransform();
  inspector3d?.resetView();
}

async function loadUiHierarchy(notify: boolean): Promise<void> {
  const device = currentDevice();
  if (!device) {
    toast("error", tr("tools.noDevice.title"));
    return;
  }
  state.inspector.status = "loading";
  state.inspector.error = null;
  state.inspector.contentUrl = null;
  state.inspector.source = null;
  inspectorSnapshotRequest++;
  // A fresh capture should always start from the default camera angle.
  takeInspector3dView();
  render();
  try {
    const [xmlResult, viewResult] = await Promise.allSettled([
      api.dumpUiHierarchy(device.serial),
      api.dumpViewHierarchy(device.serial),
    ]);
    if (currentDevice()?.serial !== device.serial) {
      return;
    }
    if (xmlResult.status !== "fulfilled") {
      throw xmlResult.reason;
    }
    const xmlTree = parseUiHierarchy(xmlResult.value);
    let tree: { root: UiNode; nodes: UiNode[] } = xmlTree;
    let source: UiSource = "accessibility";
    if (viewResult.status === "fulfilled") {
      try {
        const viewTree = parseViewHierarchy(
          viewResult.value,
          xmlTree.root,
          xmlTree.nodes,
        );
        if (viewTree) {
          tree = viewTree;
          source = "views";
        }
      } catch (error) {
        console.warn("View hierarchy parse failed; using accessibility tree.", error);
      }
    } else {
      console.warn(
        "View hierarchy unavailable; using accessibility tree.",
        viewResult.reason,
      );
    }
    const { root, nodes } = tree;
    state.inspector.root = root;
    state.inspector.nodes = nodes;
    state.inspector.status = "ready";
    state.inspector.error = null;
    // Keep the default exploded view unfocused; clicking a layer dims the
    // other layers and makes the selected layer stand out.
    state.inspector.selectedId = null;
    state.inspector.focusMode = "all";
    state.inspector.source = source;
    state.inspector.updatedAt = new Date();
    render();
    if (notify) {
      toast("success", tr("inspector.loaded", { count: nodes.length }));
    }
    void loadInspectorSnapshot(device.serial, root.packageName);
  } catch (error) {
    if (currentDevice()?.serial !== device.serial) {
      return;
    }
    state.inspector.status = "error";
    state.inspector.error = errorText(error);
    state.inspector.root = null;
    state.inspector.nodes = [];
    state.inspector.selectedId = null;
    state.inspector.focusMode = "all";
    state.inspector.contentUrl = null;
    state.inspector.source = null;
    render();
    if (notify) {
      toastWithDetail(tr("inspector.failed"), state.inspector.error);
    }
  }
}

async function loadInspectorSnapshot(
  serial: string,
  packageName: string,
): Promise<void> {
  const requestId = ++inspectorSnapshotRequest;
  if (!packageName) {
    state.inspector.contentUrl = null;
    return;
  }
  try {
    const url = await api.uiSnapshot(serial, packageName);
    if (requestId !== inspectorSnapshotRequest) {
      return;
    }
    if (!url) {
      state.inspector.contentUrl = null;
      render();
      return;
    }
    const image = new Image();
    const loaded = await new Promise<boolean>((resolve) => {
      image.onload = () => resolve(true);
      image.onerror = () => resolve(false);
      image.src = url;
    });
    if (requestId !== inspectorSnapshotRequest) {
      return;
    }
    const root = state.inspector.root;
    if (!loaded || !root || image.naturalHeight === 0) {
      state.inspector.contentUrl = null;
      render();
      return;
    }
    // Keep the snapshot only when its aspect matches the hierarchy root: a
    // physical-screen fallback must not be stretched over a virtual display.
    const imageAspect = image.naturalWidth / image.naturalHeight;
    const rootAspect = root.bounds.width / Math.max(1, root.bounds.height);
    if (!Number.isFinite(imageAspect) || Math.abs(imageAspect - rootAspect) > 0.18) {
      state.inspector.contentUrl = null;
      render();
      return;
    }
    // Physical `adb screencap` includes the navigation bar while `uiautomator`
    // and the app window stop above it. Crop the snapshot to the hierarchy
    // aspect (top-aligned vertically, centred horizontally) instead of
    // stretching it, so per-View UV crops stay pixel-aligned.
    let contentUrl = url;
    if (Math.abs(imageAspect - rootAspect) > 0.002) {
      const canvas = document.createElement("canvas");
      if (imageAspect > rootAspect) {
        const cropWidth = Math.max(
          1,
          Math.round(image.naturalHeight * rootAspect),
        );
        canvas.width = cropWidth;
        canvas.height = image.naturalHeight;
        canvas
          .getContext("2d")
          ?.drawImage(
            image,
            Math.round((image.naturalWidth - cropWidth) / 2),
            0,
            cropWidth,
            image.naturalHeight,
            0,
            0,
            cropWidth,
            image.naturalHeight,
          );
      } else {
        const cropHeight = Math.max(
          1,
          Math.round(image.naturalWidth / rootAspect),
        );
        canvas.width = image.naturalWidth;
        canvas.height = cropHeight;
        canvas
          .getContext("2d")
          ?.drawImage(
            image,
            0,
            0,
            image.naturalWidth,
            cropHeight,
            0,
            0,
            image.naturalWidth,
            cropHeight,
          );
      }
      try {
        contentUrl = canvas.toDataURL("image/png");
      } catch {
        contentUrl = url;
      }
    }
    state.inspector.contentUrl = contentUrl;
    render();
  } catch {
    if (requestId === inspectorSnapshotRequest) {
      state.inspector.contentUrl = null;
      render();
    }
  }
}

function renderInspectorView(): HTMLElement {
  const view = el("div", { class: "view view-inspector" });
  const renderToken = ++inspectorRenderToken;
  const savedView = takeInspector3dView();
  const device = currentDevice();
  if (!device) {
    view.append(
      emptyState(
        "layers",
        tr("inspector.noDevice.title"),
        tr("inspector.noDevice.body"),
        el(
          "button",
          {
            class: "btn secondary",
            attrs: { type: "button", "data-focus": "inspector-go-overview" },
            on: { click: () => navigate("overview") },
          },
          icon("phone"),
          el("span", { text: tr("apps.goOverview") }),
        ),
      ),
    );
    return view;
  }

  if (state.inspector.status === "idle" && inspectorAutoSerial !== device.serial) {
    inspectorAutoSerial = device.serial;
    window.setTimeout(() => {
      void loadUiHierarchy(false);
    }, 0);
  }

  view.append(renderInspectorToolbar());

  if (state.inspector.status === "loading") {
    view.append(
      el(
        "div",
        { class: "inspector-state" },
        spinner(),
        el("span", { text: tr("inspector.loading") }),
      ),
    );
    return view;
  }
  if (state.inspector.status === "error") {
    view.append(
      errorState(
        tr("inspector.error.title"),
        shorten(state.inspector.error ?? tr("common.error")),
        () => void loadUiHierarchy(true),
      ),
    );
    return view;
  }
  const insp = state.inspector;
  if (insp.status !== "ready" || !insp.root) {
    view.append(
      emptyState(
        "layers",
        tr("inspector.empty.title"),
        tr("inspector.empty.body"),
        el(
          "button",
          {
            class: "btn primary",
            attrs: { type: "button", "data-focus": "inspector-capture" },
            on: { click: () => void loadUiHierarchy(true) },
          },
          icon("refresh"),
          el("span", { text: tr("inspector.capture") }),
        ),
      ),
    );
    return view;
  }

  const root = insp.root;
  const maxDepth = insp.nodes.reduce((maximum, node) => Math.max(maximum, node.depth), 0);
  const gap = inspectorGapPx(insp.explode);
  const depthOffset = maxDepth / 2;

  const viewport = el("div", {
    class: "ui3d-viewport",
    attrs: { "data-focus": "inspector-viewport" },
  });
  const scene = el("div", { class: "ui3d-scene" });
  const hasContent = Boolean(insp.contentUrl);
  const isolated = insp.focusMode === "subtree" && insp.selectedId !== null;
  const subtree = isolated
    ? inspectorSubtreeIds(insp.nodes, insp.selectedId)
    : null;
  const showSnapshot = insp.showContent && hasContent && !isolated;
  if (hasContent && insp.contentUrl) {
    if (showSnapshot) {
      scene.classList.add("has-snapshot");
    }
    const snapshot = el("img", {
      class: "ui3d-snapshot",
      attrs: { src: insp.contentUrl, alt: "", draggable: "false" },
    });
    snapshot.style.left = "0px";
    snapshot.style.top = "0px";
    snapshot.style.width = `${Math.max(1, root.bounds.width)}px`;
    snapshot.style.height = `${Math.max(1, root.bounds.height)}px`;
    const snapshotOffset = -depthOffset - 0.22;
    snapshot.dataset.depthOffset = snapshotOffset.toFixed(2);
    snapshot.style.transform = `translateZ(${(snapshotOffset * gap).toFixed(2)}px)`;
    if (!showSnapshot) {
      snapshot.style.display = "none";
    }
    scene.append(snapshot);
  }
  const hasCrop = Boolean(insp.contentUrl);
  const focusActive =
    insp.selectedId !== null && insp.focusMode === "focus";
  for (const node of insp.nodes) {
    if (node.bounds.width <= 0 || node.bounds.height <= 0) {
      continue;
    }
    const left = node.bounds.left - root.bounds.left;
    const top = node.bounds.top - root.bounds.top;
    const selected = insp.selectedId === node.id;
    const inSubtree = subtree === null || subtree.has(node.id);
    const container = node.children.length > 0;
    const kind = inspectorNodeKind(node);
    const plane = el("div", {
      class: `ui3d-plane kind-${kind}${selected ? " is-selected" : ""}${
        focusActive && !selected ? " is-dimmed" : ""
      }${!inSubtree ? " is-hidden" : ""}${container ? " is-container" : ""}${
        hasCrop ? " has-crop" : ""
      }${node.clickable ? " is-clickable" : ""}${
        node.enabled ? "" : " is-disabled"
      }`,
      dataset: {
        nodeId: String(node.id),
        depthOffset: String((node.depth - depthOffset).toFixed(2)),
      },
      attrs: {
        title: `${node.shortClass} · ${node.bounds.width}×${node.bounds.height}`,
      },
    });
    plane.style.left = `${left}px`;
    plane.style.top = `${top}px`;
    plane.style.width = `${node.bounds.width}px`;
    plane.style.height = `${node.bounds.height}px`;
    plane.style.transform = `translateZ(${((node.depth - depthOffset) * gap).toFixed(2)}px)`;
    if (hasCrop && insp.contentUrl) {
      plane.style.backgroundImage = `url("${insp.contentUrl}")`;
      plane.style.backgroundSize = `${root.bounds.width}px ${root.bounds.height}px`;
      plane.style.backgroundPosition = `${-left}px ${-top}px`;
      plane.style.backgroundRepeat = "no-repeat";
    }
    if (
      (node.text || node.contentDesc || node.resourceId) &&
      node.bounds.width >= 30 &&
      node.bounds.height >= 14
    ) {
      plane.append(
        el("span", { class: "ui3d-plane-label", text: inspectorNodeLabel(node) }),
      );
    }
    scene.append(plane);
  }
  viewport.append(scene);
  viewport.append(
    el("div", {
      class: "ui3d-mode",
      attrs: { "data-focus": "inspector-renderer" },
    }),
  );
  viewport.append(
    el("div", {
      class: "ui3d-layer-count",
      attrs: { "data-focus": "inspector-layer-count" },
    }),
  );
  viewport.append(
    el(
      "div",
      { class: "ui3d-help" },
      icon("info", "icon sm"),
      el("span", { text: tr("inspector.help") }),
    ),
  );

  // CSS-3D fallback interactions (the WebGL controller owns its own input).
  viewport.addEventListener("pointerdown", (event) => {
    if (inspector3d || event.button !== 0) {
      return;
    }
    viewport.setPointerCapture(event.pointerId);
    ui3dDrag = {
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      rotX: state.inspector.rotX,
      rotZ: state.inspector.rotZ,
      moved: false,
    };
  });
  viewport.addEventListener("pointermove", (event) => {
    if (inspector3d || !ui3dDrag || ui3dDrag.pointerId !== event.pointerId) {
      return;
    }
    const dx = event.clientX - ui3dDrag.startX;
    const dy = event.clientY - ui3dDrag.startY;
    if (Math.abs(dx) + Math.abs(dy) > 4) {
      ui3dDrag.moved = true;
    }
    if (!ui3dDrag.moved) {
      return;
    }
    state.inspector.rotZ = ui3dDrag.rotZ + dx * 0.35;
    state.inspector.rotX = Math.min(85, Math.max(8, ui3dDrag.rotX - dy * 0.3));
    applyInspectorTransform();
  });
  const finishDrag = (event: PointerEvent) => {
    if (!ui3dDrag || ui3dDrag.pointerId !== event.pointerId) {
      return;
    }
    const drag = ui3dDrag;
    ui3dDrag = null;
    try {
      viewport.releasePointerCapture(event.pointerId);
    } catch {
      // Pointer capture may already be released.
    }
    if (!drag.moved) {
      const hit = document.elementFromPoint(event.clientX, event.clientY);
      const plane = hit?.closest(".ui3d-plane") as HTMLElement | null;
      if (plane?.dataset.nodeId) {
        const id = Number(plane.dataset.nodeId);
        if (!Number.isNaN(id)) {
          selectInspectorNode(id);
        }
      }
    }
  };
  viewport.addEventListener("pointerup", finishDrag);
  viewport.addEventListener("pointercancel", () => {
    ui3dDrag = null;
  });
  viewport.addEventListener(
    "wheel",
    (event) => {
      if (inspector3d) {
        return;
      }
      event.preventDefault();
      const factor = event.deltaY < 0 ? 1.1 : 0.9;
      state.inspector.zoom = Math.min(3.5, Math.max(0.35, state.inspector.zoom * factor));
      applyInspectorTransform();
    },
    { passive: false },
  );
  viewport.addEventListener("dblclick", () => {
    if (!inspector3d) {
      resetInspectorView();
    }
  });
  viewport.addEventListener("contextmenu", (event) => {
    if (inspector3d) {
      return;
    }
    event.preventDefault();
    const hit = document.elementFromPoint(event.clientX, event.clientY);
    const plane = hit?.closest(".ui3d-plane") as HTMLElement | null;
    const id = Number(plane?.dataset.nodeId);
    if (!Number.isNaN(id) && id > 0) {
      selectInspectorNode(id, "subtree");
    }
  });

  view.append(
    el("div", { class: "ui3d-layout" }, viewport, renderInspectorSidebar(insp)),
  );

  const sceneKey = inspector3dSceneKey(root, insp);
  window.requestAnimationFrame(() => {
    if (renderToken !== inspectorRenderToken || !viewport.isConnected) {
      return;
    }
    let controller: Inspector3DController | null = null;
    if (supportsWebGl()) {
      try {
        controller = createInspector3D({
          container: viewport,
          root,
          nodes: insp.nodes,
          contentUrl: insp.contentUrl,
          showContent: insp.showContent,
          gap,
          selectedId: state.inspector.selectedId,
          isolate: state.inspector.focusMode === "subtree",
          initialView:
            savedView && savedView.key === sceneKey ? savedView.view : null,
          onSelect: (nodeId) => selectInspectorNode(nodeId, "focus"),
          onContextSelect: (nodeId) => selectInspectorNode(nodeId, "subtree"),
          onResetView: resetInspectorView,
        });
      } catch (error) {
        console.warn("WebGL 3D view failed; using CSS 3D fallback.", error);
        viewport
          .querySelectorAll(".ui3d-canvas, .ui3d-labels, .ui3d-hover-tip")
          .forEach((element) => element.remove());
        viewport.classList.remove("is-webgl");
        controller = null;
      }
    }
    if (controller) {
      inspector3d = controller;
      inspector3dKey = sceneKey;
      viewport.classList.add("is-webgl");
      scene.style.display = "none";
      inspectorModeBadge("webgl");
      syncInspectorLayerCount();
      syncInspectorFocusControls();
      return;
    }
    fitInspectorScene();
    inspectorModeBadge("css");
    syncInspectorLayerCount();
    syncInspectorFocusControls();
  });
  return view;
}

function renderInspectorToolbar(): HTMLElement {
  const insp = state.inspector;
  const ready = insp.status === "ready" && insp.root !== null;
  const root = insp.root;
  const maxDepth = ready
    ? insp.nodes.reduce((maximum, node) => Math.max(maximum, node.depth), 0)
    : 0;
  const refreshing = insp.status === "loading";
  const sourceLabel = tr(
    insp.source === "views"
      ? "inspector.source.views"
      : "inspector.source.accessibility",
  );
  return el(
    "section",
    { class: "inspector-toolbar" },
    el(
      "div",
      { class: "inspector-toolbar-copy" },
      el(
        "div",
        { class: "toolbar-title" },
        icon("layers", "icon sm"),
        el("strong", { text: tr("inspector.title") }),
      ),
      el("p", {
        class: "toolbar-hint",
        text:
          ready && root
            ? tr("inspector.summary", {
                source: sourceLabel,
                package: root.packageName || tr("common.dash"),
                width: root.bounds.width,
                height: root.bounds.height,
                count: insp.nodes.length,
                depth: maxDepth,
              })
            : tr("inspector.hint"),
      }),
    ),
    el(
      "div",
      { class: "inspector-toolbar-actions" },
      el(
        "label",
        { class: "inspector-slider" },
        el("span", { text: tr("inspector.explode") }),
        el("input", {
          attrs: {
            type: "range",
            min: "0",
            max: "100",
            step: "1",
            value: String(insp.explode),
            "data-focus": "inspector-explode",
            "aria-label": tr("inspector.explode"),
          },
          on: {
            input: (event) => {
              const value = Number((event.target as HTMLInputElement).value);
              state.inspector.explode = value;
              const label = document.getElementById("inspector-explode-value");
              if (label) {
                label.textContent = `${value}%`;
              }
              applyInspectorGap();
            },
          },
        }),
        el("span", {
          attrs: { id: "inspector-explode-value" },
          text: `${insp.explode}%`,
        }),
      ),
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: {
            type: "button",
            disabled: insp.selectedId === null,
            "data-focus": "inspector-focus-clear",
          },
          on: { click: clearInspectorFocus },
        },
        icon("layers", "icon sm"),
        el("span", {
          text: tr(
            insp.focusMode === "subtree"
              ? "inspector.exitIsolate"
              : "inspector.showAll",
          ),
        }),
      ),
      el(
        "button",
        {
          class:
            insp.showContent && insp.contentUrl
              ? "btn primary sm"
              : "btn ghost sm",
          attrs: {
            type: "button",
            disabled: !insp.contentUrl,
            "aria-pressed":
              insp.showContent && insp.contentUrl ? "true" : "false",
            "data-focus": "inspector-toggle-content",
          },
          on: {
            click: toggleInspectorContent,
          },
        },
        icon("monitor", "icon sm"),
        el("span", { text: tr("inspector.nativeContent") }),
      ),
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: { type: "button", "data-focus": "inspector-reset" },
          on: { click: resetInspectorView },
        },
        icon("refresh", "icon sm"),
        el("span", { text: tr("inspector.resetView") }),
      ),
      el(
        "button",
        {
          class: "btn primary sm",
          attrs: {
            type: "button",
            disabled: refreshing,
            "data-focus": "inspector-refresh",
          },
          on: { click: () => void loadUiHierarchy(true) },
        },
        refreshing ? spinner("spinner sm") : icon("refresh", "icon sm"),
        el("span", { text: tr("inspector.capture") }),
      ),
    ),
  );
}

function inspectorTreeRows(insp: InspectorState): HTMLElement[] {
  const query = insp.treeQuery.trim().toLowerCase();
  const rows: HTMLElement[] = [];
  for (const node of insp.nodes) {
    if (query) {
      const haystack =
        `${node.shortClass} ${node.className} ${node.text} ${node.resourceId} ${node.contentDesc}`.toLowerCase();
      if (!haystack.includes(query)) {
        continue;
      }
    }
    const selected = insp.selectedId === node.id;
    const snippet =
      node.text ||
      node.contentDesc ||
      (node.resourceId.includes("/")
        ? node.resourceId.split("/").pop() ?? ""
        : node.resourceId);
    const row = el(
      "button",
      {
        class: `ui3d-tree-row${selected ? " is-selected" : ""}`,
        attrs: {
          type: "button",
          title: `${node.className}\n${snippet}`,
          "data-focus": `inspector-node-${node.id}`,
        },
        on: {
          click: () => selectInspectorNode(node.id),
          contextmenu: (event) => {
            event.preventDefault();
            selectInspectorNode(node.id, "subtree");
          },
        },
      },
      el("span", {
        class: "ui3d-tree-class",
        text: node.shortClass.length > 18 ? `${node.shortClass.slice(0, 17)}…` : node.shortClass,
      }),
      snippet
        ? el("span", { class: "ui3d-tree-label", text: snippet })
        : null,
    );
    row.style.paddingLeft = `${8 + Math.min(node.depth, 12) * 9}px`;
    rows.push(row);
  }
  if (rows.length === 0) {
    rows.push(
      el("p", { class: "inspector-muted", text: tr("inspector.treeEmpty") }),
    );
  }
  return rows;
}

function refreshInspectorTree(): void {
  const container = document.getElementById("inspector-tree-rows");
  if (container) {
    container.replaceChildren(...inspectorTreeRows(state.inspector));
  }
}

function inspectorAncestorPath(nodes: UiNode[], selected: UiNode): UiNode[] {
  const byId = new Map<number, UiNode>();
  for (const node of nodes) {
    byId.set(node.id, node);
  }
  const path: UiNode[] = [];
  const seen = new Set<number>();
  let cursor: UiNode | undefined = selected;
  while (cursor && !seen.has(cursor.id)) {
    seen.add(cursor.id);
    path.push(cursor);
    cursor = cursor.parentId !== null ? byId.get(cursor.parentId) : undefined;
  }
  return path.reverse();
}

function renderInspectorSidebar(insp: InspectorState): HTMLElement {
  const selected = insp.nodes.find((node) => node.id === insp.selectedId) ?? null;
  const path = selected ? inspectorAncestorPath(insp.nodes, selected) : [];
  const pathBar =
    selected && path.length > 1
      ? el(
          "div",
          {
            class: "ui3d-path",
            attrs: { title: tr("inspector.path") },
          },
          ...path.flatMap((node, index) => {
            const current = node.id === selected.id;
            const button = el(
              "button",
              {
                class: `ui3d-path-node${current ? " is-current" : ""}`,
                attrs: {
                  type: "button",
                  title: `${node.className} · ${node.bounds.width}×${node.bounds.height}`,
                  "data-focus": `inspector-path-${node.id}`,
                },
                on: {
                  click: () => selectInspectorNode(node.id),
                },
              },
              node.shortClass,
            );
            return index === 0
              ? [button]
              : [el("span", { class: "ui3d-path-sep", text: "›" }), button];
          }),
        )
      : null;
  let preview: HTMLElement | null = null;
  if (
    insp.contentUrl &&
    selected &&
    insp.root &&
    selected.bounds.width > 0 &&
    selected.bounds.height > 0
  ) {
    const rootBounds = insp.root.bounds;
    const maxWidth = 272;
    const maxHeight = 150;
    const scale = Math.min(
      maxWidth / selected.bounds.width,
      maxHeight / selected.bounds.height,
    );
    const width = Math.max(8, Math.round(selected.bounds.width * scale));
    const height = Math.max(8, Math.round(selected.bounds.height * scale));
    const left = (selected.bounds.left - rootBounds.left) * scale;
    const top = (selected.bounds.top - rootBounds.top) * scale;
    preview = el("div", {
      class: "inspector-node-preview",
      attrs: {
        title: tr("inspector.preview"),
        style: `width:${width}px;height:${height}px;background-image:url("${insp.contentUrl}");background-size:${rootBounds.width * scale}px ${rootBounds.height * scale}px;background-position:${-left}px ${-top}px;`,
      },
    });
  }
  const selectedContent: Child[] = selected
    ? [
        pathBar,
        preview
          ? el("div", { class: "inspector-preview-wrap" }, preview)
          : null,
        el(
          "dl",
          { class: "info-list compact" },
          toolInfoRow(tr("inspector.node.class"), selected.className),
          selected.text
            ? toolInfoRow(tr("inspector.node.text"), selected.text)
            : null,
          selected.contentDesc
            ? toolInfoRow(tr("inspector.node.desc"), selected.contentDesc)
            : null,
          selected.resourceId
            ? toolInfoRow(tr("inspector.node.id"), selected.resourceId)
            : null,
          toolInfoRow(
            tr("inspector.node.bounds"),
            `[${selected.bounds.left},${selected.bounds.top}] · ${selected.bounds.width}×${selected.bounds.height}`,
          ),
          toolInfoRow(
            tr("inspector.node.depth"),
            `${selected.depth} · ${selected.children.length} ${tr("inspector.node.children")}`,
          ),
          toolInfoRow(
            tr("inspector.node.flags"),
            [
              selected.clickable ? tr("inspector.flag.clickable") : null,
              selected.scrollable ? tr("inspector.flag.scrollable") : null,
              selected.checkable ? tr("inspector.flag.checkable") : null,
              selected.enabled ? null : tr("inspector.flag.disabled"),
              selected.focused ? tr("inspector.flag.focused") : null,
              selected.password ? tr("inspector.flag.password") : null,
            ]
              .filter(Boolean)
              .join(" · ") || tr("common.dash"),
          ),
        ),
      ]
    : [el("p", { class: "inspector-muted", text: tr("inspector.selectHint") })];

  const legend = el(
    "div",
    { class: "ui3d-legend" },
    ...[
      ["layout", "inspector.legend.layout"],
      ["text", "inspector.legend.text"],
      ["media", "inspector.legend.media"],
      ["web", "inspector.legend.web"],
      ["other", "inspector.legend.other"],
    ].map(([kind, key]) =>
      el(
        "span",
        { class: "ui3d-legend-item" },
        el("i", { class: `ui3d-legend-dot kind-${kind}` }),
        tr(key as MessageKey),
      ),
    ),
  );

  const treeFilter = el("input", {
    class: "input inspector-tree-filter",
    attrs: {
      type: "search",
      value: insp.treeQuery,
      placeholder: tr("inspector.treeFilter"),
      autocomplete: "off",
      spellcheck: "false",
      "data-focus": "inspector-tree-filter",
    },
    on: {
      input: (event) => {
        state.inspector.treeQuery = (event.target as HTMLInputElement).value;
        refreshInspectorTree();
      },
    },
  });

  const treeRows = el(
    "div",
    { class: "ui3d-tree", attrs: { id: "inspector-tree-rows", role: "list" } },
    ...inspectorTreeRows(insp),
  );

  return el(
    "aside",
    { class: "ui3d-side" },
    el(
      "section",
      { class: "inspector-card" },
      el("h3", { text: tr("inspector.properties") }),
      ...selectedContent,
      legend,
    ),
    el(
      "section",
      { class: "inspector-card ui3d-tree-card" },
      el("h3", { text: tr("inspector.tree") }),
      treeFilter,
      treeRows,
    ),
  );
}

/* ------------------------------------------------------------------ */
/* Performance lab                                                     */
/* ------------------------------------------------------------------ */

let perfTimer: number | null = null;
let perfTickInFlight = false;
let perfSequence = 0;
let perfPowerBaseline: {
  at: number;
  foregroundMah: number;
  powerMah: number;
  cpuMah: number;
} | null = null;

function stopPerfTimer(): void {
  if (perfTimer !== null) {
    window.clearTimeout(perfTimer);
    perfTimer = null;
  }
}

function resetPerfState(): void {
  stopPerfTimer();
  perfTickInFlight = false;
  perfSequence = 0;
  perfPowerBaseline = null;
  state.perf = {
    status: "idle",
    error: null,
    packageName: "",
    intervalMs: 1000,
    session: null,
    samples: [],
    startedAt: null,
    lastSampleAt: null,
    lastError: null,
    latestPower: null,
    powerRateMw: null,
    powerRateMa: null,
    powerRateDeltaMah: null,
    launchBusy: null,
    launchError: null,
    launchRuns: 1,
    launchProgress: null,
    coldLaunch: null,
    warmLaunch: null,
    launchHistory: [],
  };
}

function perfPackageValid(packageName: string): boolean {
  return /^[A-Za-z0-9_.]+$/.test(packageName);
}

function perfElapsed(seconds: number): string {
  const total = Math.max(0, Math.floor(seconds));
  const minutes = Math.floor(total / 60);
  const rest = total % 60;
  return `${String(minutes).padStart(2, "0")}:${String(rest).padStart(2, "0")}`;
}

function perfNumber(value: number | null | undefined, digits = 1): string {
  return value === null || value === undefined || !Number.isFinite(value)
    ? "—"
    : value.toFixed(digits);
}

function perfMb(kb: number): string {
  return (kb / 1024).toFixed(1);
}

function perfStatusKey(status: PerfState["status"]): MessageKey {
  switch (status) {
    case "preparing":
      return "perf.status.preparing";
    case "running":
      return "perf.status.running";
    case "stopped":
      return "perf.status.stopped";
    case "error":
      return "perf.status.error";
    case "idle":
    default:
      return "perf.status.idle";
  }
}

async function startPerfMonitoring(): Promise<void> {
  const device = currentDevice();
  if (!device) {
    toast("error", tr("perf.noDevice"));
    return;
  }
  const packageName = state.perf.packageName.trim();
  if (!perfPackageValid(packageName)) {
    toast("error", tr("perf.invalidPackage"));
    return;
  }
  stopPerfTimer();
  perfSequence = 0;
  perfPowerBaseline = null;
  const perf = state.perf;
  perf.packageName = packageName;
  perf.status = "preparing";
  perf.error = null;
  perf.lastError = null;
  perf.session = null;
  perf.samples = [];
  perf.startedAt = null;
  perf.lastSampleAt = null;
  perf.latestPower = null;
  perf.powerRateMw = null;
  perf.powerRateMa = null;
  perf.powerRateDeltaMah = null;
  render();
  try {
    const session = await api.perfPrepare(device.serial, packageName, true);
    if (currentDevice()?.serial !== device.serial) {
      return;
    }
    if (state.route !== "perf" || state.perf.status !== "preparing") {
      if (state.perf.status === "preparing") {
        state.perf.status = "stopped";
      }
      return;
    }
    state.perf.session = session;
    state.perf.status = "running";
    state.perf.startedAt = Date.now();
    render();
    toast("success", tr("perf.started", { package: packageName }));
    void collectPerfSample();
  } catch (error) {
    if (currentDevice()?.serial !== device.serial) {
      return;
    }
    state.perf.status = "error";
    state.perf.error = errorText(error);
    if (state.route === "perf") {
      render();
    }
    toastWithDetail(tr("perf.prepareFailed"), state.perf.error);
  }
}

function stopPerfMonitoring(): void {
  stopPerfTimer();
  if (state.perf.status === "running" || state.perf.status === "preparing") {
    state.perf.status = "stopped";
  }
  render();
}

function clearPerfData(): void {
  const perf = state.perf;
  perf.samples = [];
  perf.launchHistory = [];
  perf.coldLaunch = null;
  perf.warmLaunch = null;
  perf.launchError = null;
  perf.error = null;
  perf.lastError = null;
  perf.latestPower = null;
  perf.powerRateMw = null;
  perf.powerRateMa = null;
  perf.powerRateDeltaMah = null;
  perfPowerBaseline = null;
  perfSequence = 0;
  if (perf.status === "running") {
    perf.startedAt = Date.now();
    updatePerfLive();
  } else if (perf.status !== "preparing") {
    perf.status = "idle";
    perf.session = null;
    perf.startedAt = null;
    
    perf.lastSampleAt = null;
    render();
  }
}

function schedulePerfTick(): void {
  stopPerfTimer();
  if (state.perf.status !== "running" || state.route !== "perf") {
    return;
  }
  perfTimer = window.setTimeout(() => {
    perfTimer = null;
    void collectPerfSample();
  }, state.perf.intervalMs);
}

function processPerfSample(raw: PerfRawSample, includePower: boolean): void {
  const perf = state.perf;
  const now = Date.now();
  const previous = perf.samples[perf.samples.length - 1] ?? null;
  const windowSec = previous
    ? Math.max(0.001, (now - previous.timestamp) / 1000)
    : 0;
  let framesDelta = 0;
  let jankyDelta = 0;
  if (previous) {
    const deltaFrames = raw.gfx.totalFrames - previous.totalFrames;
    const deltaJanky = raw.gfx.jankyFrames - previous.jankyFrames;
    if (deltaFrames >= 0) {
      framesDelta = deltaFrames;
      jankyDelta = Math.max(0, deltaJanky);
    }
  }
  // Zero new frames means "no new frames in this window", not a 0-fps result.
  // Plot a gap/inactive sample instead of a false performance drop.
  const fps =
    windowSec > 0 && framesDelta > 0 ? framesDelta / windowSec : null;
  const jankWindowPercent =
    framesDelta > 0 ? (jankyDelta / framesDelta) * 100 : null;
  const present = raw.present ?? null;
  const presentAdvanced =
    present !== null &&
    (previous?.presentLatestNs === null ||
      previous?.presentLatestNs === undefined ||
      present.latestPresentNs !== previous.presentLatestNs);
  const displayFps =
    present && presentAdvanced && present.frames >= 2 ? present.fps : null;
  if (perf.session && !perf.session.surfaceLayer && present?.layer) {
    perf.session = { ...perf.session, surfaceLayer: present.layer };
  }

  let latestPower = perf.latestPower;
  if (includePower && raw.power) {
    latestPower = raw.power;
    if (!perfPowerBaseline) {
      perfPowerBaseline = {
        at: now,
        foregroundMah: raw.power.foregroundMah,
        powerMah: raw.power.uidPowerMah,
        cpuMah: raw.power.cpuMah,
      };
    } else {
      const elapsedSec = (now - perfPowerBaseline.at) / 1000;
      const foregroundDelta =
        raw.power.foregroundMah - perfPowerBaseline.foregroundMah;
      const totalDelta = raw.power.uidPowerMah - perfPowerBaseline.powerMah;
      // `fg:` has finer precision than the integer UID total; prefer it while
      // the app is in the foreground and fall back to the UID total.
      const deltaMah =
        foregroundDelta > 0 ? foregroundDelta : Math.max(0, totalDelta);
      if (deltaMah >= 0) {
        perf.powerRateDeltaMah = deltaMah;
        if (elapsedSec >= 3) {
          const elapsedHours = elapsedSec / 3600;
          perf.powerRateMa = deltaMah / elapsedHours;
          perf.powerRateMw =
            perf.powerRateMa * (raw.battery.voltageMv / 1000);
        }
      }
    }
    perf.latestPower = latestPower;
  }

  const row: PerfSampleRow = {
    seq: ++perfSequence,
    elapsedSec: perf.startedAt ? (now - perf.startedAt) / 1000 : 0,
    timestamp: now,
    windowSec,
    fps,
    displayFps,
    refreshHz: present?.refreshHz ?? null,
    presentFrames: present?.frames ?? null,
    presentLayer: present?.layer ?? perf.session?.surfaceLayer ?? null,
    presentLatestNs: present?.latestPresentNs ?? null,
    framesDelta,
    jankWindowPercent,
    jankyDelta,
    gfxJankPercent: raw.gfx.jankyPercent,
    totalFrames: raw.gfx.totalFrames,
    jankyFrames: raw.gfx.jankyFrames,
    p50Ms: raw.gfx.p50Ms,
    p90Ms: raw.gfx.p90Ms,
    p95Ms: raw.gfx.p95Ms,
    p99Ms: raw.gfx.p99Ms,
    missedVsync: raw.gfx.missedVsync,
    slowUiThread: raw.gfx.slowUiThread,
    slowDrawCommands: raw.gfx.slowDrawCommands,
    frameDeadlineMissed: raw.gfx.frameDeadlineMissed,
    cpuPercent: raw.cpuPercent,
    totalCpuPercent: raw.totalCpuPercent,
    memoryPssKb: raw.memoryPssKb,
    memoryRssKb: raw.memoryRssKb,
    battery: raw.battery,
    powerMah: latestPower?.uidPowerMah ?? null,
    powerDeltaMah: perf.powerRateDeltaMah,
    powerMw: perf.powerRateMw,
    powerMa: perf.powerRateMa,
    powerCpuMah: latestPower?.cpuMah ?? null,
    powerFgMah: latestPower?.foregroundMah ?? null,
    powerBgMah: latestPower?.backgroundMah ?? null,
    powerWakeLockMah: latestPower?.wakeLockMah ?? null,
    gfx: raw.gfx,
    rawPower: includePower ? raw.power : null,
  };
  perf.samples.push(row);
  if (perf.samples.length > 3600) {
    perf.samples.splice(0, perf.samples.length - 3600);
  }
  perf.lastSampleAt = now;
  perf.lastError = null;
}

async function collectPerfSample(): Promise<void> {
  if (perfTickInFlight || state.perf.status !== "running") {
    return;
  }
  const device = currentDevice();
  const session = state.perf.session;
  if (!device || !session) {
    return;
  }
  if (state.route !== "perf") {
    stopPerfTimer();
    state.perf.status = "stopped";
    return;
  }
  perfTickInFlight = true;
  const includePower =
    state.perf.samples.length === 0 || state.perf.samples.length % 5 === 0;
  try {
    const raw = await api.perfSample(
      device.serial,
      session.package,
      session.uid,
      includePower,
      session.surfaceLayer,
    );
    if (
      currentDevice()?.serial !== device.serial ||
      state.perf.session?.package !== session.package
    ) {
      return;
    }
    if (state.perf.status !== "running" || state.route !== "perf") {
      return;
    }
    processPerfSample(raw, includePower);
    updatePerfLive();
  } catch (error) {
    if (
      currentDevice()?.serial === device.serial &&
      state.perf.session?.package === session.package
    ) {
      state.perf.lastError = errorText(error);
      if (state.route === "perf") {
        updatePerfLive();
      }
    }
  } finally {
    perfTickInFlight = false;
    schedulePerfTick();
  }
}

function updatePerfLive(): void {
  const sessionBox = document.getElementById("perf-session-info");
  if (sessionBox) {
    sessionBox.replaceChildren(...renderPerfSessionInfo());
  }
  const metrics = document.getElementById("perf-metrics");
  if (metrics) {
    metrics.replaceChildren(...renderPerfMetricCards());
  }
  const charts = document.getElementById("perf-charts");
  if (charts) {
    charts.replaceChildren(...renderPerfCharts());
  }
  const samples = document.getElementById("perf-samples");
  if (samples) {
    samples.replaceChildren(renderPerfSamplesSection());
  }
}

async function runPerfLaunch(cold: boolean): Promise<void> {
  const device = currentDevice();
  if (!device) {
    toast("error", tr("perf.noDevice"));
    return;
  }
  const packageName = state.perf.packageName.trim();
  if (!perfPackageValid(packageName)) {
    toast("error", tr("perf.invalidPackage"));
    return;
  }
  if (state.perf.status === "preparing" || state.perf.status === "running") {
    return;
  }
  state.perf.packageName = packageName;
  const runs = Math.max(1, Math.min(5, state.perf.launchRuns));
  state.perf.launchBusy = cold ? "cold" : "warm";
  state.perf.launchError = null;
  state.perf.launchProgress = { cold, done: 0, total: runs };
  render();
  try {
    for (let index = 0; index < runs; index++) {
      const metrics = await api.perfLaunch(device.serial, packageName, cold);
      if (currentDevice()?.serial !== device.serial) {
        return;
      }
      const record: PerfLaunchRecord = { ...metrics, at: Date.now() };
      if (cold) {
        state.perf.coldLaunch = record;
      } else {
        state.perf.warmLaunch = record;
      }
      state.perf.launchHistory = [record, ...state.perf.launchHistory].slice(0, 30);
      state.perf.launchProgress = { cold, done: index + 1, total: runs };
      if (index < runs - 1) {
        render();
      }
    }
    const latest = cold ? state.perf.coldLaunch : state.perf.warmLaunch;
    if (latest) {
      toast(
        "success",
        tr("perf.launch.done", {
          state: latest.launchState,
          total: latest.totalMs,
        }),
      );
    }
  } catch (error) {
    if (currentDevice()?.serial === device.serial) {
      state.perf.launchError = errorText(error);
      toastWithDetail(tr("perf.launch.failed"), state.perf.launchError);
    }
  } finally {
    state.perf.launchBusy = null;
    state.perf.launchProgress = null;
    if (state.route === "perf") {
      render();
    }
  }
}

function renderPerfSessionInfo(): HTMLElement[] {
  const perf = state.perf;
  const tone =
    perf.status === "running"
      ? "online"
      : perf.status === "error"
        ? "danger"
        : perf.status === "preparing"
          ? "busy"
          : "idle";
  const nodes: HTMLElement[] = [
    el(
      "div",
      { class: "perf-session" },
      el(
        "span",
        { class: `status-pill ${tone}` },
        el("span", { class: "dot" }),
        el("span", { text: tr(perfStatusKey(perf.status)) }),
      ),
      perf.session
        ? el("span", {
            class: "perf-chip",
            attrs: { title: perf.session.activity },
            text: `${tr("perf.session.activity")}: ${perf.session.activity}`,
          })
        : null,
      perf.session
        ? el("span", {
            class: "perf-chip",
            text: `${tr("perf.session.uid")}: ${perf.session.uid} (${perf.session.uidLabel})`,
          })
        : null,
      perf.session?.gfxReset
        ? el("span", {
            class: "perf-chip is-ok",
            text: tr("perf.session.gfxReset"),
          })
        : null,
      perf.session?.surfaceLayer
        ? el("span", {
            class: "perf-chip",
            attrs: { title: perf.session.surfaceLayer },
            text: `${tr("perf.session.surfaceLayer")}: ${perf.session.surfaceLayer.split("/").pop() ?? perf.session.surfaceLayer}`,
          })
        : null,
      perf.session
        ? el("span", {
            class: "perf-chip",
            text: tr("perf.session.samples", { count: perf.samples.length }),
          })
        : null,
      perf.error
        ? el("span", {
            class: "perf-inline-error",
            text: perf.error,
          })
        : null,
      perf.lastError
        ? el("span", {
            class: "perf-inline-error",
            text: tr("perf.error", { error: shorten(perf.lastError) }),
          })
        : null,
    ),
  ];
  return nodes;
}

function perfMetricCard(
  key: string,
  label: string,
  value: string,
  sub: string,
): HTMLElement {
  return el(
    "article",
    { class: `perf-metric perf-metric-${key}` },
    el("span", { class: "perf-metric-label", text: label }),
    el("strong", { class: "perf-metric-value", text: value }),
    el("span", { class: "perf-metric-sub", text: sub }),
  );
}

function renderPerfMetricCards(): HTMLElement[] {
  const perf = state.perf;
  const latest = perf.samples[perf.samples.length - 1] ?? null;
  const battery = latest?.battery ?? null;
  const fpsValue = latest
    ? (latest.displayFps ?? latest.fps)
    : null;
  const fpsSub = latest
    ? fpsValue === null
      ? tr("perf.metric.noFrames")
      : latest.displayFps !== null
        ? tr("perf.metric.fpsSubPresent", {
            present: latest.displayFps.toFixed(1),
            render: latest.fps === null ? "—" : latest.fps.toFixed(1),
            refresh: latest.refreshHz ? latest.refreshHz.toFixed(0) : "—",
          })
        : tr("perf.metric.fpsSub", {
            frames: latest.framesDelta,
            seconds: latest.windowSec.toFixed(1),
            p50: latest.p50Ms,
            p90: latest.p90Ms,
            p99: latest.p99Ms,
          })
    : tr("perf.chart.empty");
  const jankSub = latest
    ? latest.jankWindowPercent === null
      ? tr("perf.metric.jankSubIdle", {
          janky: latest.jankyFrames,
          total: latest.totalFrames,
          percent: latest.gfxJankPercent.toFixed(2),
        })
      : tr("perf.metric.jankSub", {
          janky: latest.jankyFrames,
          total: latest.totalFrames,
          percent: latest.gfxJankPercent.toFixed(2),
          vsync: latest.missedVsync,
        })
    : tr("perf.chart.empty");
  const cpuSub = latest
    ? tr("perf.metric.cpuSub", {
        total: latest.totalCpuPercent.toFixed(1),
      })
    : tr("perf.chart.empty");
  const memorySub = latest
    ? tr("perf.metric.memorySub", { rss: perfMb(latest.memoryRssKb) })
    : tr("perf.chart.empty");
  let powerValue = "—";
  let powerSub = tr("perf.chart.empty");
  if (latest && latest.powerMw !== null) {
    powerValue = `${latest.powerMw.toFixed(2)} mW`;
    powerSub = tr("perf.metric.powerSub", {
      ma: perfNumber(latest.powerMa, 2),
      delta: perfNumber(latest.powerDeltaMah, 3),
      mah: perfNumber(latest.powerMah, 2),
    });
  } else if (latest && latest.powerMah !== null) {
    powerValue = `${latest.powerMah.toFixed(2)} mAh`;
    powerSub = tr("perf.metric.powerSubNoDelta", {
      mah: latest.powerMah.toFixed(2),
    });
  }
  const batteryValue = battery
    ? `${battery.level}%`
    : "—";
  const batterySub = battery
    ? tr("perf.metric.batterySub", {
        level: battery.level,
        temp: battery.temperatureC.toFixed(1),
        voltage: battery.voltageMv,
        status: battery.status,
      })
    : tr("perf.chart.empty");
  return [
    perfMetricCard(
      "fps",
      tr("perf.metric.fps"),
      fpsValue === null ? "—" : fpsValue.toFixed(1),
      fpsSub,
    ),
    perfMetricCard(
      "jank",
      tr("perf.metric.jank"),
      latest && latest.jankWindowPercent !== null
        ? `${latest.jankWindowPercent.toFixed(1)}%`
        : "—",
      jankSub,
    ),
    perfMetricCard(
      "cpu",
      tr("perf.metric.cpu"),
      latest ? `${latest.cpuPercent.toFixed(1)}%` : "—",
      cpuSub,
    ),
    perfMetricCard(
      "memory",
      tr("perf.metric.memory"),
      latest ? `${perfMb(latest.memoryPssKb)} MB` : "—",
      memorySub,
    ),
    perfMetricCard("power", tr("perf.metric.power"), powerValue, powerSub),
    perfMetricCard("battery", tr("perf.metric.battery"), batteryValue, batterySub),
  ];
}

function perfSvgElement<K extends keyof SVGElementTagNameMap>(
  tag: K,
  attrs: Record<string, string | number>,
): SVGElementTagNameMap[K] {
  const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [name, value] of Object.entries(attrs)) {
    node.setAttribute(name, String(value));
  }
  return node;
}

function perfLineChart(
  title: string,
  samples: PerfSampleRow[],
  series: {
    label: string;
    color: string;
    value: (sample: PerfSampleRow) => number | null;
  }[],
  fixedMax: number | null,
  emptyText: string,
  formatTick: (value: number) => string = (value) => value.toFixed(0),
  note: string | null = null,
): HTMLElement {
  const card = el("section", { class: "panel perf-chart" });
  const head = el(
    "div",
    { class: "perf-chart-head" },
    el("h3", { text: title }),
    el(
      "div",
      { class: "perf-legend" },
      ...series.map((item) =>
        el(
          "span",
          { class: "perf-legend-item" },
          el("i", { attrs: { style: `background:${item.color}` } }),
          item.label,
        ),
      ),
    ),
  );
  card.append(head);
  const windowSamples = samples.slice(-60);
  const allValues = windowSamples.flatMap((sample) =>
    series
      .map((item) => item.value(sample))
      .filter((value): value is number => value !== null && Number.isFinite(value)),
  );
  if (windowSamples.length === 0 || allValues.length === 0) {
    card.append(el("div", { class: "perf-chart-empty", text: emptyText }));
    return card;
  }
  const computedMax = Math.max(1, ...allValues);
  const max =
    fixedMax ??
    (computedMax <= 5
      ? 5
      : Math.ceil(computedMax / 5) * 5);
  const width = 340;
  const height = 128;
  const left = 34;
  const right = 8;
  const top = 10;
  const bottom = 16;
  const plotW = width - left - right;
  const plotH = height - top - bottom;
  const svg = perfSvgElement("svg", {
    viewBox: `0 0 ${width} ${height}`,
    preserveAspectRatio: "none",
    class: "perf-chart-svg",
    role: "img",
  });
  for (let grid = 0; grid <= 2; grid++) {
    const y = top + (plotH * grid) / 2;
    const tick = max * (1 - grid / 2);
    svg.append(
      perfSvgElement("line", {
        x1: left,
        y1: y,
        x2: width - right,
        y2: y,
        class: "perf-chart-grid",
      }),
      perfSvgElement("text", {
        x: left - 5,
        y: y + 3,
        "text-anchor": "end",
        class: "perf-chart-tick",
      }),
    );
    const textNode = svg.lastElementChild as SVGTextElement | null;
    if (textNode) {
      textNode.textContent = formatTick(tick);
    }
  }
  const count = windowSamples.length;
  for (const item of series) {
    const segments: string[][] = [];
    let current: string[] = [];
    windowSamples.forEach((sample, index) => {
      const value = item.value(sample);
      if (value === null || !Number.isFinite(value)) {
        if (current.length > 0) {
          segments.push(current);
          current = [];
        }
        return;
      }
      const x =
        left + (count <= 1 ? plotW / 2 : (index / (count - 1)) * plotW);
      const y = top + plotH - (Math.min(max, Math.max(0, value)) / max) * plotH;
      current.push(`${x.toFixed(1)},${y.toFixed(1)}`);
    });
    if (current.length > 0) {
      segments.push(current);
    }
    for (const points of segments) {
      if (points.length >= 2) {
        svg.append(
          perfSvgElement("polyline", {
            points: points.join(" "),
            fill: "none",
            stroke: item.color,
            "stroke-width": 2,
            "stroke-linejoin": "round",
            "stroke-linecap": "round",
            class: "perf-chart-line",
          }),
        );
      }
      if (points.length > 0) {
        const last = points[points.length - 1].split(",");
        svg.append(
          perfSvgElement("circle", {
            cx: last[0],
            cy: last[1],
            r: 3,
            fill: item.color,
            class: "perf-chart-dot",
          }),
        );
      }
    }
  }
  card.append(svg);
  if (note) {
    card.append(el("p", { class: "perf-chart-note", text: note }));
  }
  return card;
}

function renderPerfCharts(): HTMLElement[] {
  const samples = state.perf.samples;
  return [
    perfLineChart(
      tr("perf.chart.fps"),
      samples,
      [
        {
          label: tr("perf.chart.fpsSeries"),
          color: "#34d399",
          value: (sample) => sample.fps,
        },
        {
          label: tr("perf.chart.displayFpsSeries"),
          color: "#67e8f9",
          value: (sample) => sample.displayFps,
        },
      ],
      null,
      tr("perf.chart.empty"),
      (value) => value.toFixed(0),
      tr("perf.chart.gapNote"),
    ),
    perfLineChart(
      tr("perf.chart.jank"),
      samples,
      [
        {
          label: tr("perf.chart.jankSeries"),
          color: "#fbbf24",
          value: (sample) => sample.jankWindowPercent,
        },
        {
          label: tr("perf.chart.cpuSeries"),
          color: "#60a5fa",
          value: (sample) => sample.cpuPercent,
        },
      ],
      100,
      tr("perf.chart.empty"),
      (value) => `${value.toFixed(0)}%`,
    ),
    perfLineChart(
      tr("perf.chart.power"),
      samples,
      [
        {
          label: tr("perf.chart.powerSeries"),
          color: "#f472b6",
          value: (sample) => sample.powerMw,
        },
      ],
      null,
      samples.length === 0
        ? tr("perf.chart.empty")
        : tr("perf.chart.powerPending"),
      (value) => value.toFixed(1),
    ),
  ];
}

function perfCsv(): string {
  const header = [
    "seq",
    "elapsed_s",
    "render_fps",
    "display_fps",
    "jank_window_pct",
    "janky_delta",
    "frames_delta",
    "cpu_pct",
    "total_cpu_pct",
    "pss_kb",
    "rss_kb",
    "battery_pct",
    "battery_temp_c",
    "voltage_mv",
    "power_mw",
    "power_ma",
    "power_delta_mah",
    "uid_power_mah",
    "p50_ms",
    "p90_ms",
    "p95_ms",
    "p99_ms",
    "missed_vsync",
    "slow_ui",
    "slow_draw",
    "frame_deadline_missed",
  ].join(",");
  const rows = state.perf.samples.map((sample) =>
    [
      sample.seq,
      sample.elapsedSec.toFixed(2),
      sample.fps === null ? "" : sample.fps.toFixed(2),
      sample.displayFps === null ? "" : sample.displayFps.toFixed(2),
      sample.jankWindowPercent === null ? "" : sample.jankWindowPercent.toFixed(2),
      sample.jankyDelta,
      sample.framesDelta,
      sample.cpuPercent.toFixed(2),
      sample.totalCpuPercent.toFixed(2),
      sample.memoryPssKb,
      sample.memoryRssKb,
      sample.battery.level,
      sample.battery.temperatureC.toFixed(1),
      sample.battery.voltageMv,
      sample.powerMw === null ? "" : sample.powerMw.toFixed(3),
      sample.powerMa === null ? "" : sample.powerMa.toFixed(3),
      sample.powerDeltaMah === null ? "" : sample.powerDeltaMah.toFixed(4),
      sample.powerMah === null ? "" : sample.powerMah.toFixed(3),
      sample.p50Ms,
      sample.p90Ms,
      sample.p95Ms,
      sample.p99Ms,
      sample.missedVsync,
      sample.slowUiThread,
      sample.slowDrawCommands,
      sample.frameDeadlineMissed,
    ].join(","),
  );
  const launchHeader = "launch_type,state,total_ms,wait_ms,activity";
  const launchRows = state.perf.launchHistory.map((record) =>
    [
      record.cold ? "cold" : "warm",
      record.launchState,
      record.totalMs,
      record.waitMs,
      record.activity,
    ].join(","),
  );
  return [header, ...rows, "", launchHeader, ...launchRows].join("\n");
}

async function copyPerfCsv(): Promise<void> {
  const count = state.perf.samples.length;
  try {
    await navigator.clipboard.writeText(perfCsv());
    toast("success", tr("perf.samples.copied", { count }));
  } catch (error) {
    toastWithDetail(tr("perf.samples.copyFailed"), errorText(error));
  }
}

function renderPerfSamplesSection(): HTMLElement {
  const samples = state.perf.samples;
  const rows = samples
    .slice(-80)
    .reverse()
    .map((sample) =>
      el(
        "tr",
        {},
        el("td", { class: "mono", text: perfElapsed(sample.elapsedSec) }),
        el("td", {
          class: "mono",
          text:
            sample.displayFps === null && sample.fps === null
              ? tr("perf.samples.idle")
              : `${sample.displayFps !== null ? sample.displayFps.toFixed(1) : "—"} / ${sample.fps !== null ? sample.fps.toFixed(1) : "—"}`,
        }),
        el("td", {
          class: "mono",
          text:
            sample.jankWindowPercent === null
              ? "—"
              : `${sample.jankWindowPercent.toFixed(1)}% (${sample.jankyDelta}/${sample.framesDelta})`,
        }),
        el("td", { class: "mono", text: sample.cpuPercent.toFixed(1) }),
        el("td", {
          class: "mono",
          text: `${perfMb(sample.memoryPssKb)} / ${perfMb(sample.memoryRssKb)}`,
        }),
        el("td", {
          class: "mono",
          text: sample.powerMw !== null ? sample.powerMw.toFixed(2) : "—",
        }),
        el("td", {
          class: "mono",
          text: `${sample.battery.level}% · ${sample.battery.temperatureC.toFixed(1)}°C`,
        }),
        el("td", {
          class: "mono",
          text: `${sample.p50Ms}/${sample.p90Ms}/${sample.p99Ms}ms`,
        }),
      ),
    );
  const table = el(
    "div",
    { class: "perf-table-wrap" },
    el(
      "table",
      { class: "perf-table" },
      el(
        "thead",
        {},
        el(
          "tr",
          {},
          el("th", { text: tr("perf.samples.time") }),
          el("th", { text: tr("perf.samples.fps") }),
          el("th", { text: tr("perf.samples.jank") }),
          el("th", { text: tr("perf.samples.cpu") }),
          el("th", { text: tr("perf.samples.mem") }),
          el("th", { text: tr("perf.samples.power") }),
          el("th", { text: tr("perf.samples.batteryTemp") }),
          el("th", { text: tr("perf.samples.percentiles") }),
        ),
      ),
      el(
        "tbody",
        {},
        ...(rows.length > 0
          ? rows
          : [
              el(
                "tr",
                {},
                el("td", {
                  class: "perf-table-empty",
                  attrs: { colspan: 8 },
                  text: tr("perf.samples.empty"),
                }),
              ),
            ]),
      ),
    ),
  );
  return el(
    "section",
    { class: "panel perf-samples-card" },
    el(
      "div",
      { class: "perf-card-head" },
      el("div", {},
        el("h3", { text: tr("perf.samples.title") }),
        el("p", { class: "perf-hint", text: tr("perf.samples.rate") }),
      ),
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: {
            type: "button",
            disabled: samples.length === 0,
            "data-focus": "perf-copy-csv",
          },
          on: { click: () => void copyPerfCsv() },
        },
        icon("copy", "icon sm"),
        el("span", { text: tr("perf.samples.copyCsv") }),
      ),
    ),
    table,
  );
}

function renderPerfLaunchPanel(): HTMLElement {
  const perf = state.perf;
  const disabled =
    perf.status === "preparing" ||
    perf.status === "running" ||
    perf.launchBusy !== null;
  const launchButton = (cold: boolean): HTMLElement => {
    const busy = perf.launchBusy === (cold ? "cold" : "warm");
    return el(
      "button",
      {
        class: `btn ${cold ? "primary" : "secondary"} sm`,
        attrs: {
          type: "button",
          disabled,
          "data-focus": cold ? "perf-launch-cold" : "perf-launch-warm",
        },
        on: { click: () => void runPerfLaunch(cold) },
      },
      busy ? spinner("spinner sm") : icon("play", "icon sm"),
      el("span", {
        text: busy
          ? `${tr("perf.launch.running")}${
              perf.launchProgress && perf.launchProgress.total > 1
                ? ` ${perf.launchProgress.done + 1}/${perf.launchProgress.total}`
                : ""
            }`
          : tr(cold ? "perf.launch.cold" : "perf.launch.warm"),
      }),
    );
  };
  const launchCard = (
    title: string,
    record: PerfLaunchRecord | null,
    cold: boolean,
  ): HTMLElement => {
    const recent = perf.launchHistory
      .filter((item) => item.cold === cold)
      .slice(0, perf.launchRuns);
    const sorted = recent.map((item) => item.totalMs).sort((left, right) => left - right);
    const median = sorted.length > 0 ? sorted[Math.floor(sorted.length / 2)] : null;
    return el(
      "div",
      { class: "perf-launch-card" },
      el("span", { class: "perf-metric-label", text: title }),
      record
        ? el(
            "div",
            { class: "perf-launch-result" },
            el(
              "div",
              { class: "perf-launch-total-wrap" },
              el(
                "strong",
                { class: "perf-launch-total" },
                `${median ?? record.totalMs} ms`,
              ),
              recent.length > 1
                ? el("span", {
                    class: "perf-launch-range",
                    text: tr("perf.launch.range", {
                      count: recent.length,
                      min: sorted[0],
                      max: sorted[sorted.length - 1],
                    }),
                  })
                : null,
            ),
            el(
              "dl",
              { class: "perf-launch-dl" },
              el(
                "div",
                {},
                el("dt", { text: tr("perf.launch.wait") }),
                el("dd", { text: `${record.waitMs} ms` }),
              ),
              el(
                "div",
                {},
                el("dt", { text: tr("perf.launch.state") }),
                el("dd", { text: record.launchState }),
              ),
              el(
                "div",
                {},
                el("dt", { text: tr("perf.launch.activity") }),
                el("dd", { text: record.activity || "—" }),
              ),
            ),
          )
        : el("p", {
            class: "perf-muted",
            text: tr("perf.launch.none"),
          }),
    );
  };

  const historyRows = perf.launchHistory.map((record) =>
    el(
      "tr",
      {},
      el("td", {
        text: tr(
          record.cold ? "perf.launch.kind.cold" : "perf.launch.kind.warm",
        ),
      }),
      el("td", { class: "mono", text: record.launchState }),
      el("td", { class: "mono", text: `${record.totalMs} ms` }),
      el("td", { class: "mono", text: `${record.waitMs} ms` }),
      el("td", {
        class: "perf-activity-cell",
        text: record.activity || "—",
      }),
    ),
  );

  return el(
    "section",
    { class: "panel perf-launch-panel" },
    el(
      "div",
      { class: "perf-card-head" },
      el("div", {}, 
        el("h3", { text: tr("perf.launch.title") }),
        el("p", { class: "perf-hint", text: tr("perf.launch.hint") }),
      ),
      el(
        "div",
        { class: "perf-launch-actions" },
        el(
          "label",
          { class: "perf-field perf-field-runs" },
          el("span", { text: tr("perf.launch.runs") }),
          el(
            "select",
            {
              class: "input perf-select perf-runs-select",
              attrs: {
                "data-focus": "perf-launch-runs",
                disabled: perf.status === "preparing" || perf.status === "running" || perf.launchBusy !== null,
                "aria-label": tr("perf.launch.runs"),
              },
              on: {
                change: (event) => {
                  state.perf.launchRuns = Number(
                    (event.target as HTMLSelectElement).value,
                  );
                },
              },
            },
            ...[1, 3, 5].map((runs) =>
              el("option", {
                attrs: {
                  value: String(runs),
                  selected: perf.launchRuns === runs,
                },
                text: tr(
                  runs === 3
                    ? "perf.launch.runs.3"
                    : runs === 5
                      ? "perf.launch.runs.5"
                      : "perf.launch.runs.1",
                ),
              }),
            ),
          ),
        ),
        launchButton(true),
        launchButton(false),
      ),
    ),
    perf.launchError
      ? el("p", {
          class: "perf-inline-error",
          text: perf.launchError,
        })
      : null,
    el(
      "div",
      { class: "perf-launch-grid" },
      launchCard(tr("perf.launch.kind.cold"), perf.coldLaunch, true),
      launchCard(tr("perf.launch.kind.warm"), perf.warmLaunch, false),
    ),
    historyRows.length > 0
      ? el(
          "div",
          { class: "perf-table-wrap perf-launch-history" },
          el(
            "table",
            { class: "perf-table" },
            el(
              "thead",
              {},
              el(
                "tr",
                {},
                el("th", { text: tr("perf.launch.type") }),
                el("th", { text: tr("perf.launch.state") }),
                el("th", { text: tr("perf.launch.total") }),
                el("th", { text: tr("perf.launch.wait") }),
                el("th", { text: tr("perf.launch.activity") }),
              ),
            ),
            el("tbody", {}, ...historyRows),
          ),
        )
      : null,
  );
}

function renderPerfToolbar(): HTMLElement {
  const perf = state.perf;
  const device = currentDevice();
  const busy = perf.status === "preparing";
  const running = perf.status === "running";
  return el(
    "section",
    { class: "inspector-toolbar perf-toolbar" },
    el(
      "div",
      { class: "inspector-toolbar-copy" },
      el(
        "div",
        { class: "toolbar-title" },
        icon("activity", "icon sm"),
        el("strong", { text: tr("perf.title") }),
      ),
      el("p", { class: "toolbar-hint", text: tr("perf.hint") }),
    ),
    el(
      "div",
      { class: "inspector-toolbar-actions" },
      el(
        "button",
        {
          class: "btn primary sm",
          attrs: {
            type: "button",
            disabled: !device || busy || running,
            "data-focus": "perf-start",
          },
          on: { click: () => void startPerfMonitoring() },
        },
        busy ? spinner("spinner sm") : icon("play", "icon sm"),
        el("span", {
          text: busy ? tr("perf.preparing") : tr("perf.start"),
        }),
      ),
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: {
            type: "button",
            disabled: !running && !busy,
            "data-focus": "perf-stop",
          },
          on: { click: stopPerfMonitoring },
        },
        icon("close", "icon sm"),
        el("span", { text: tr("perf.stop") }),
      ),
      el(
        "button",
        {
          class: "btn ghost sm",
          attrs: {
            type: "button",
            disabled: busy,
            "data-focus": "perf-clear",
          },
          on: { click: clearPerfData },
        },
        icon("trash", "icon sm"),
        el("span", { text: tr("perf.clear") }),
      ),
    ),
  );
}

function renderPerfConfig(): HTMLElement {
  const perf = state.perf;
  const locked = perf.status === "preparing" || perf.status === "running";
  const packageInput = el("input", {
    class: "input perf-package-input",
    attrs: {
      type: "text",
      value: perf.packageName,
      list: "perf-app-options",
      placeholder: tr("perf.packagePlaceholder"),
      spellcheck: "false",
      autocomplete: "off",
      disabled: locked,
      "data-focus": "perf-package",
    },
    on: {
      input: (event) => {
        state.perf.packageName = (event.target as HTMLInputElement).value;
      },
    },
  });
  const options = state.packages.map((app) =>
    el("option", {
      attrs: { value: app.package },
      text: app.label
        ? `${app.label}${app.versionName ? ` · ${app.versionName}` : ""}`
        : app.package,
    }),
  );
  const intervalSelect = el(
    "select",
    {
      class: "input perf-select",
      attrs: {
        "data-focus": "perf-interval",
        "aria-label": tr("perf.interval"),
      },
      on: {
        change: (event) => {
          state.perf.intervalMs = Number((event.target as HTMLSelectElement).value);
          if (state.perf.status === "running") {
            schedulePerfTick();
          }
        },
      },
    },
    ...[500, 1000, 2000].map((ms) =>
      el("option", {
        attrs: { value: String(ms), selected: perf.intervalMs === ms },
        text: tr(
          ms === 500
            ? "perf.interval.500"
            : ms === 2000
              ? "perf.interval.2000"
              : "perf.interval.1000",
        ),
      }),
    ),
  );
  return el(
    "section",
    { class: "panel perf-config" },
    el(
      "label",
      { class: "perf-field perf-field-package" },
      el("span", { text: tr("perf.package") }),
      packageInput,
      el("datalist", { attrs: { id: "perf-app-options" } }, ...options),
    ),
    el(
      "label",
      { class: "perf-field perf-field-interval" },
      el("span", { text: tr("perf.interval") }),
      intervalSelect,
    ),
    el(
      "span",
      { class: "perf-config-note" },
      icon("info", "icon sm"),
      el("span", { text: tr("perf.configNote") }),
    ),
  );
}

function renderPerfView(): HTMLElement {
  const view = el("div", { class: "view view-perf" });
  const device = currentDevice();
  if (!device) {
    view.append(
      emptyState(
        "activity",
        tr("inspector.noDevice.title"),
        tr("inspector.noDevice.body"),
        el(
          "button",
          {
            class: "btn secondary",
            attrs: { type: "button", "data-focus": "perf-go-overview" },
            on: { click: () => navigate("overview") },
          },
          icon("phone"),
          el("span", { text: tr("apps.goOverview") }),
        ),
      ),
    );
    return view;
  }
  if (!state.perf.packageName) {
    state.perf.packageName =
      state.focusPackage ||
      state.selectedApps[0] ||
      "com.android.settings";
  }
  view.append(renderPerfToolbar());
  view.append(renderPerfConfig());
  view.append(
    el("div", { class: "perf-live" },
      el(
        "div",
        { attrs: { id: "perf-session-info" } },
        ...renderPerfSessionInfo(),
      ),
      el(
        "div",
        { class: "perf-metrics", attrs: { id: "perf-metrics" } },
        ...renderPerfMetricCards(),
      ),
      el(
        "div",
        { class: "perf-charts", attrs: { id: "perf-charts" } },
        ...renderPerfCharts(),
      ),
    ),
  );
  view.append(renderPerfLaunchPanel());
  view.append(
    el(
      "div",
      { attrs: { id: "perf-samples" } },
      renderPerfSamplesSection(),
    ),
  );
  return view;
}

/* ------------------------------------------------------------------ */
/* Shared states                                                       */
/* ------------------------------------------------------------------ */

function skeletonList(rows: number): HTMLElement {
  return el(
    "div",
    { class: "skeleton-list", attrs: { "aria-hidden": "true" } },
    ...Array.from({ length: rows }, () =>
      el(
        "div",
        { class: "skeleton-row" },
        el("span", { class: "skeleton skeleton-tile" }),
        el(
          "span",
          { class: "skeleton-copy" },
          el("span", { class: "skeleton skeleton-line w60" }),
          el("span", { class: "skeleton skeleton-line w30" }),
        ),
      ),
    ),
  );
}

function emptyState(
  iconName: IconName,
  title: string,
  body: string,
  ...actions: Child[]
): HTMLElement {
  return el(
    "div",
    { class: "empty-state" },
    el("div", { class: "empty-icon" }, icon(iconName)),
    el("h3", { text: title }),
    el("p", { text: body }),
    actions.length > 0
      ? el("div", { class: "empty-actions" }, ...actions)
      : null,
  );
}

function errorState(
  title: string,
  detail: string,
  retry: () => void,
): HTMLElement {
  return el(
    "div",
    { class: "empty-state error" },
    el("div", { class: "empty-icon danger" }, icon("alert")),
    el("h3", { text: title }),
    el("p", { text: detail }),
    el(
      "div",
      { class: "empty-actions" },
      el(
        "button",
        {
          class: "btn secondary",
          attrs: { type: "button", "data-focus": "retry" },
          on: { click: retry },
        },
        icon("refresh"),
        el("span", { text: tr("common.retry") }),
      ),
    ),
  );
}

/* ------------------------------------------------------------------ */
/* Device actions                                                      */
/* ------------------------------------------------------------------ */

async function scanDevices(notify = false): Promise<void> {
  state.devicesStatus = "loading";
  state.devicesError = null;
  render();

  try {
    const devices = await api.listDevices();
    const previousSerial = state.serial;
    state.devices = devices;
    state.devicesStatus = "ready";

    const online = devices.filter((device) => device.state === "device");
    let serial = state.serial;
    if (!serial || !online.some((device) => device.serial === serial)) {
      serial = online[0]?.serial ?? null;
    }
    const changed = serial !== previousSerial;
    state.serial = serial;
    saveSerial(serial);

    if (changed) {
      state.packages = [];
      state.packagesStatus = "idle";
      state.packagesError = null;
      state.focusPackage = "";
      state.search = "";
      state.deviceInfo = null;
      state.deviceInfoStatus = "idle";
      state.deviceInfoError = null;
      deviceInfoAutoSerial = null;
      inspectorAutoSerial = null;
      state.inspector.status = "idle";
      state.inspector.error = null;
      state.inspector.root = null;
      state.inspector.nodes = [];
      state.inspector.selectedId = null;
      state.inspector.updatedAt = null;
      state.inspector.contentUrl = null;
      state.inspector.source = null;
      inspectorSnapshotRequest++;
      resetPerfState();
      state.logcatText = "";
      state.logcatStatus = "idle";
      state.logcatError = null;
      state.toolOutput = "";
      state.confirmClearPackage = null;
    }

    if (notify) {
      const current = online.find((device) => device.serial === serial);
      if (current) {
        toast(
          "success",
          tr("toast.deviceOnline", { model: current.model || current.serial }),
        );
      } else if (devices.length > 0) {
        toast(
          "info",
          countText("toast.devicesFound", "toast.devicesFoundOne", devices.length),
        );
      } else {
        toast("info", tr("status.noDevice"));
      }
    }

    render();

    if (state.serial && (changed || state.packagesStatus === "idle")) {
      void loadPackages(state.packagesThirdParty, false);
    }
  } catch (error) {
    state.devices = [];
    state.devicesStatus = "error";
    state.devicesError = errorText(error);
    render();
    if (notify) {
      toast("error", tr("toast.scanFailed"));
    }
    console.error(error);
  }
}

function selectSerial(serial: string): void {
  if (serial === state.serial) {
    return;
  }
  state.serial = serial;
  saveSerial(serial);
  state.packages = [];
  state.packagesStatus = "idle";
  state.packagesError = null;
  state.focusPackage = "";
  state.search = "";
  state.deviceInfo = null;
  state.deviceInfoStatus = "idle";
  state.deviceInfoError = null;
  deviceInfoAutoSerial = null;
  inspectorAutoSerial = null;
  state.inspector.status = "idle";
  state.inspector.error = null;
  state.inspector.root = null;
  state.inspector.nodes = [];
  state.inspector.selectedId = null;
  state.inspector.updatedAt = null;
  state.inspector.contentUrl = null;
  state.inspector.source = null;
  inspectorSnapshotRequest++;
  resetPerfState();
  state.logcatText = "";
  state.logcatStatus = "idle";
  state.logcatError = null;
  state.toolOutput = "";
  state.confirmClearPackage = null;
  render();
  if (serial) {
    void loadPackages(state.packagesThirdParty, true);
  }
}

async function loadPackages(
  thirdPartyOnly = state.packagesThirdParty,
  notify = false,
): Promise<void> {
  const serial = state.serial;
  if (!serial) {
    return;
  }
  const request = ++catalogRequest;
  state.packagesThirdParty = thirdPartyOnly;
  state.packagesStatus = "loading";
  state.packagesError = null;
  render();

  try {
    const apps = await api.listApps(serial, thirdPartyOnly);
    if (request !== catalogRequest || state.serial !== serial) {
      return;
    }
    state.packages = [...apps].sort((left, right) =>
      left.label.localeCompare(right.label, undefined, { sensitivity: "base" }),
    );
    state.packagesStatus = "ready";
    if (
      state.focusPackage &&
      !state.packages.some((app) => app.package === state.focusPackage)
    ) {
      state.focusPackage = "";
    }
    if (notify) {
      toast(
        "success",
        countText("toast.catalogLoaded", "toast.catalogLoadedOne", apps.length),
      );
    }
    render();
  } catch (error) {
    if (request !== catalogRequest || state.serial !== serial) {
      return;
    }
    state.packagesStatus = "error";
    state.packagesError = errorText(error);
    render();
    if (notify) {
      toast("error", tr("toast.catalogFailed"));
    }
    console.error(error);
  }
}

/* ------------------------------------------------------------------ */
/* Session actions                                                     */
/* ------------------------------------------------------------------ */

async function openPackage(
  packageName: string,
  button?: HTMLButtonElement,
): Promise<void> {
  const device = currentDevice();
  if (!device) {
    toast("error", tr("common.deviceRequired"));
    return;
  }

  if (button) {
    button.disabled = true;
    button.classList.add("is-busy");
  }

  try {
    const info = await api.launchPlayer({
      serial: device.serial,
      appPackage: packageName,
      width: state.settings.appWidth,
      height: state.settings.appHeight,
      dpi: state.settings.dpi,
      maxFps: state.settings.fps,
      bitRate: state.settings.bitrate * 1_000_000,
    });
    log(
      "success",
      tr("toast.windowOpened", { package: info.package }) +
        ` · pid ${info.pid} · ${info.width}×${info.height}`,
    );
    toast("success", tr("toast.windowOpened", { package: info.package }));
    await refreshSessions();
  } catch (error) {
    const detail = errorText(error);
    log("error", `${tr("toast.windowOpenFailed", { package: packageName })} ${detail}`);
    toastWithDetail(
      tr("toast.windowOpenFailed", { package: packageName }),
      detail,
    );
    console.error(error);
  } finally {
    if (button) {
      button.disabled = false;
      button.classList.remove("is-busy");
    }
  }
}

async function openDesktop(): Promise<void> {
  const device = currentDevice();
  if (!device) {
    toast("error", tr("common.deviceRequired"));
    return;
  }
  if (state.selectedApps.length === 0) {
    toast("error", tr("common.noAppsSelected"));
    navigate("apps");
    return;
  }
  if (state.launchingDesktop) {
    return;
  }

  state.launchingDesktop = true;
  render();

  try {
    const pid = await api.launchDesktop({
      serial: device.serial,
      apps: state.selectedApps,
      width: state.settings.desktopWidth,
      height: state.settings.desktopHeight,
      appWidth: state.settings.appWidth,
      appHeight: state.settings.appHeight,
      dpi: state.settings.dpi,
      maxFps: state.settings.fps,
      bitRate: state.settings.bitrate * 1_000_000,
    });
    state.desktopPid = pid;
    const openedMessage = countText(
      "toast.desktopOpened",
      "toast.desktopOpenedOne",
      state.selectedApps.length,
    );
    log("success", `${openedMessage} · pid ${pid}`);
    toast("success", openedMessage);
  } catch (error) {
    const detail = errorText(error);
    log("error", `${tr("toast.desktopFailed")} ${detail}`);
    toastWithDetail(tr("toast.desktopFailed"), detail);
    console.error(error);
  } finally {
    state.launchingDesktop = false;
    render();
  }
}

/* ------------------------------------------------------------------ */
/* Boot                                                                */
/* ------------------------------------------------------------------ */

export function boot(): void {
  appRoot = document.getElementById("app");
  toastRoot = document.getElementById("toast-stack");
  if (!appRoot) {
    throw new Error("Android Desktop: missing #app root element");
  }

  state.route = routeFromHash();
  state.locale = loadLocale();
  state.settings = loadSettings();

  window.addEventListener("hashchange", () => {
    const next = routeFromHash();
    if (next === state.route) {
      return;
    }
    state.route = next;
    render();
    scrollWorkspaceTop();
  });

  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") {
      void refreshSessions();
    }
  });

  render();
  renderToasts();
  void hydrateSettings();
  void scanDevices();
  void refreshSessions(true);

  window.setInterval(() => {
    if (document.visibilityState === "visible") {
      void refreshSessions();
    }
  }, 3000);
}
