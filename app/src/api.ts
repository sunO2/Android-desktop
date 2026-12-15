import { invoke } from "@tauri-apps/api/core";
import type {
  AppInfo,
  Device,
  DeviceDetails,
  PerfLaunchMetrics,
  PerfRawSample,
  PerfSessionInfo,
  PlayerInfo,
  ProbeResult,
  Settings,
} from "./types";

export type LaunchPlayerInput = {
  serial: string;
  appPackage: string;
  width: number;
  height: number;
  dpi: number;
  x?: number | null;
  y?: number | null;
  windowWidth?: number | null;
  windowHeight?: number | null;
  maxFps?: number | null;
  bitRate?: number | null;
};

export type LaunchDesktopInput = {
  serial: string;
  apps: string[];
  width: number;
  height: number;
  appWidth: number;
  appHeight: number;
  dpi: number;
  maxFps?: number | null;
  bitRate?: number | null;
  layoutPath?: string | null;
};

export const api = {
  getDeviceInfo(serial: string): Promise<DeviceDetails> {
    return invoke<DeviceDetails>("device_info", { serial, adbPath: null });
  },

  readLogcat(
    serial: string,
    packageName: string,
    lines: number,
    level: string,
  ): Promise<string> {
    return invoke<string>("read_logcat", {
      serial,
      package: packageName.trim() ? packageName.trim() : null,
      lines,
      level: level.trim() ? level.trim() : null,
      adbPath: null,
    });
  },

  dumpUiHierarchy(serial: string): Promise<string> {
    return invoke<string>("dump_ui_hierarchy", { serial, adbPath: null });
  },

  dumpViewHierarchy(serial: string): Promise<string> {
    return invoke<string>("dump_view_hierarchy", { serial, adbPath: null });
  },

  perfPrepare(
    serial: string,
    packageName: string,
    resetGfx: boolean,
  ): Promise<PerfSessionInfo> {
    return invoke<PerfSessionInfo>("perf_prepare", {
      serial,
      package: packageName,
      resetGfx,
      adbPath: null,
    });
  },

  perfSample(
    serial: string,
    packageName: string,
    uid: number,
    includePower: boolean,
    surfaceLayer: string | null,
  ): Promise<PerfRawSample> {
    return invoke<PerfRawSample>("perf_sample", {
      serial,
      package: packageName,
      uid,
      includePower,
      surfaceLayer,
      adbPath: null,
    });
  },

  perfLaunch(
    serial: string,
    packageName: string,
    cold: boolean,
  ): Promise<PerfLaunchMetrics> {
    return invoke<PerfLaunchMetrics>("perf_launch", {
      serial,
      package: packageName,
      cold,
      adbPath: null,
    });
  },

  uiSnapshot(serial: string, packageName: string): Promise<string | null> {
    return invoke<string | null>("capture_ui_snapshot", {
      serial,
      package: packageName,
      adbPath: null,
    });
  },

  clearLogcat(serial: string): Promise<void> {
    return invoke<void>("clear_logcat", { serial, adbPath: null });
  },

  wirelessPair(address: string, code: string): Promise<string> {
    return invoke<string>("adb_wireless_pair", { address, code, adbPath: null });
  },

  wirelessConnect(address: string): Promise<string> {
    return invoke<string>("adb_wireless_connect", { address, adbPath: null });
  },

  wirelessDisconnect(address: string): Promise<string> {
    return invoke<string>("adb_disconnect", { address, adbPath: null });
  },

  forceStopApp(serial: string, packageName: string): Promise<void> {
    return invoke<void>("force_stop_app", {
      serial,
      package: packageName,
      adbPath: null,
    });
  },

  clearAppData(serial: string, packageName: string): Promise<void> {
    return invoke<void>("clear_app_data", {
      serial,
      package: packageName,
      adbPath: null,
    });
  },

  appPackageInfo(serial: string, packageName: string): Promise<string> {
    return invoke<string>("app_package_info", {
      serial,
      package: packageName,
      adbPath: null,
    });
  },

  pullApk(serial: string, packageName: string): Promise<string> {
    return invoke<string>("pull_apk", {
      serial,
      package: packageName,
      adbPath: null,
    });
  },

  installApk(serial: string, path: string): Promise<string> {
    return invoke<string>("install_apk", { serial, path, adbPath: null });
  },

  captureScreenshot(serial: string): Promise<string> {
    return invoke<string>("capture_screenshot", { serial, adbPath: null });
  },

  getSettings(): Promise<Settings> {
    return invoke<Settings>("get_settings");
  },

  setSettings(settings: Settings): Promise<void> {
    return invoke<void>("set_settings", { settings });
  },

  listDevices(): Promise<Device[]> {
    return invoke<Device[]>("list_devices", { adbPath: null });
  },

  listApps(serial: string, thirdPartyOnly: boolean): Promise<AppInfo[]> {
    return invoke<AppInfo[]>("list_apps", {
      serial,
      thirdPartyOnly,
      adbPath: null,
    });
  },

  listPackages(serial: string, thirdPartyOnly: boolean): Promise<string[]> {
    return invoke<string[]>("list_packages", {
      serial,
      thirdPartyOnly,
      adbPath: null,
    });
  },

  runProbe(input: {
    serial: string;
    appPackage: string;
    width: number;
    height: number;
    dpi: number;
    frames: number;
  }): Promise<ProbeResult> {
    return invoke<ProbeResult>("run_probe", { ...input, adbPath: null });
  },

  launchPlayer(input: LaunchPlayerInput): Promise<PlayerInfo> {
    return invoke<PlayerInfo>("launch_player", {
      serial: input.serial,
      appPackage: input.appPackage,
      width: input.width,
      height: input.height,
      dpi: input.dpi,
      adbPath: null,
      x: input.x ?? null,
      y: input.y ?? null,
      windowWidth: input.windowWidth ?? null,
      windowHeight: input.windowHeight ?? null,
      maxFps: input.maxFps ?? null,
      bitRate: input.bitRate ?? null,
    });
  },

  launchDesktop(input: LaunchDesktopInput): Promise<number> {
    return invoke<number>("launch_desktop", {
      serial: input.serial,
      apps: input.apps,
      width: input.width,
      height: input.height,
      appWidth: input.appWidth,
      appHeight: input.appHeight,
      dpi: input.dpi,
      adbPath: null,
      maxFps: input.maxFps ?? null,
      bitRate: input.bitRate ?? null,
      layoutPath: input.layoutPath ?? null,
    });
  },

  clearLayout(): Promise<boolean> {
    return invoke<boolean>("clear_layout");
  },

  listPlayers(): Promise<PlayerInfo[]> {
    return invoke<PlayerInfo[]>("list_players");
  },

  closePlayer(pid: number): Promise<void> {
    return invoke<void>("close_player", { pid });
  },

  focusPlayer(pid: number): Promise<void> {
    return invoke<void>("focus_player", { pid });
  },
};

export function errorText(error: unknown): string {
  if (typeof error === "string") {
    return error;
  }
  if (error instanceof Error) {
    return error.message;
  }
  try {
    return JSON.stringify(error);
  } catch {
    return String(error);
  }
}
