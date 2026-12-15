export type Device = {
  serial: string;
  state: string;
  model?: string | null;
};

export type Packet = {
  size: number;
  keyFrame: boolean;
  config: boolean;
  pts: number;
};

export type ProbeResult = {
  serial: string;
  displayId?: number | null;
  codec: string;
  width: number;
  height: number;
  packets: Packet[];
};

export type PlayerInfo = {
  pid: number;
  package: string;
  title: string;
  x: number;
  y: number;
  width: number;
  height: number;
};

export type AppInfo = {
  package: string;
  label: string;
  versionName: string;
  versionCode: number;
  system: boolean;
  icon?: string | null;
};

export type DeviceDetails = {
  serial: string;
  manufacturer: string;
  model: string;
  device: string;
  androidVersion: string;
  sdk: number;
  abi: string;
  buildType: string;
  debuggable: boolean;
  securityPatch: string;
  resolution: string;
  density: number;
  batteryLevel: number;
  batteryStatus: string;
  batteryTemperatureC: number;
  storageFreeBytes: number;
  storageTotalBytes: number;
  wireless: boolean;
};

export type Locale = "en" | "zh-CN";

export type Route =
  | "overview"
  | "apps"
  | "windows"
  | "inspector"
  | "tools"
  | "settings";

export type UiBounds = {
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
};

export type UiNode = {
  id: number;
  depth: number;
  childIndex: number;
  className: string;
  shortClass: string;
  packageName: string;
  text: string;
  resourceId: string;
  contentDesc: string;
  bounds: UiBounds;
  clickable: boolean;
  longClickable: boolean;
  scrollable: boolean;
  checkable: boolean;
  checked: boolean;
  enabled: boolean;
  focused: boolean;
  selected: boolean;
  password: boolean;
  children: UiNode[];
  parentId: number | null;
};

export type UiSource = "views" | "accessibility";

export type LoadStatus = "idle" | "loading" | "ready" | "error";

export type Settings = {
  desktopWidth: number;
  desktopHeight: number;
  appWidth: number;
  appHeight: number;
  dpi: number;
  fps: 30 | 60;
  bitrate: number;
};

export type ToastKind = "success" | "error" | "info";

export type Toast = {
  id: number;
  kind: ToastKind;
  message: string;
};

export type LogLevel = "info" | "success" | "warn" | "error";

export type LogEntry = {
  id: number;
  time: string;
  level: LogLevel;
  message: string;
};
