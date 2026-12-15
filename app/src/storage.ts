import type { Locale, Settings } from "./types";

const PREFIX = "android-desktop";

const KEYS = {
  settings: `${PREFIX}.settings.v1`,
  selection: `${PREFIX}.selection.v1`,
  locale: `${PREFIX}.locale.v1`,
  serial: `${PREFIX}.serial.v1`,
} as const;

export const DEFAULT_SETTINGS: Settings = {
  desktopWidth: 1440,
  desktopHeight: 900,
  appWidth: 960,
  appHeight: 600,
  dpi: 240,
  fps: 30,
  bitrate: 6,
};

function readRaw(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeRaw(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Storage can be unavailable in hardened webviews; settings still work in memory.
  }
}

function removeRaw(key: string): void {
  try {
    window.localStorage.removeItem(key);
  } catch {
    // Ignored for the same reason as above.
  }
}

function readJson(key: string): unknown {
  const raw = readRaw(key);
  if (!raw) {
    return null;
  }
  try {
    return JSON.parse(raw) as unknown;
  } catch {
    return null;
  }
}

function clampInt(
  value: unknown,
  minimum: number,
  maximum: number,
  fallback: number,
): number {
  const numeric = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(numeric)) {
    return fallback;
  }
  return Math.min(maximum, Math.max(minimum, Math.round(numeric)));
}

export function hasStoredSettings(): boolean {
  return readRaw(KEYS.settings) !== null;
}

export function loadSettings(): Settings {
  const raw = readJson(KEYS.settings);
  if (!raw || typeof raw !== "object") {
    return { ...DEFAULT_SETTINGS };
  }
  const record = raw as Partial<Record<keyof Settings, unknown>>;
  return {
    desktopWidth: clampInt(record.desktopWidth, 800, 3840, DEFAULT_SETTINGS.desktopWidth),
    desktopHeight: clampInt(record.desktopHeight, 600, 2160, DEFAULT_SETTINGS.desktopHeight),
    appWidth: clampInt(record.appWidth, 480, 1920, DEFAULT_SETTINGS.appWidth),
    appHeight: clampInt(record.appHeight, 360, 1200, DEFAULT_SETTINGS.appHeight),
    dpi: clampInt(record.dpi, 120, 480, DEFAULT_SETTINGS.dpi),
    fps: record.fps === 60 ? 60 : 30,
    bitrate: clampInt(record.bitrate, 2, 20, DEFAULT_SETTINGS.bitrate),
  };
}

export function saveSettings(settings: Settings): void {
  writeRaw(KEYS.settings, JSON.stringify(settings));
}

export function loadSelection(): string[] {
  const raw = readJson(KEYS.selection);
  if (!Array.isArray(raw)) {
    return [];
  }
  const unique = new Set<string>();
  for (const item of raw) {
    if (typeof item === "string" && item.length > 0 && item.length <= 255) {
      unique.add(item);
    }
  }
  return [...unique];
}

export function saveSelection(selection: string[]): void {
  writeRaw(KEYS.selection, JSON.stringify(selection));
}

export function loadLocale(): Locale {
  const raw = readRaw(KEYS.locale);
  if (raw === "zh-CN" || raw === "en") {
    return raw;
  }
  return navigator.language.toLowerCase().startsWith("zh") ? "zh-CN" : "en";
}

export function saveLocale(locale: Locale): void {
  writeRaw(KEYS.locale, locale);
}

export function loadSerial(): string | null {
  const raw = readRaw(KEYS.serial);
  return raw && raw.length > 0 ? raw : null;
}

export function saveSerial(serial: string | null): void {
  if (serial) {
    writeRaw(KEYS.serial, serial);
  } else {
    removeRaw(KEYS.serial);
  }
}
