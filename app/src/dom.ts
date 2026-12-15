export type Child = Node | string | number | null | undefined | false;

type Props = {
  class?: string;
  text?: string;
  attrs?: Record<string, string | number | boolean | null | undefined>;
  dataset?: Record<string, string>;
  on?: Partial<Record<keyof HTMLElementEventMap, (event: Event) => void>>;
};

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Props = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (props.class) {
    node.className = props.class;
  }
  if (props.text !== undefined) {
    node.textContent = props.text;
  }
  if (props.attrs) {
    for (const [name, value] of Object.entries(props.attrs)) {
      if (value === undefined || value === null || value === false) {
        continue;
      }
      node.setAttribute(name, value === true ? "" : String(value));
    }
  }
  if (props.dataset) {
    for (const [name, value] of Object.entries(props.dataset)) {
      node.dataset[name] = value;
    }
  }
  if (props.on) {
    for (const [name, handler] of Object.entries(props.on)) {
      node.addEventListener(name, handler as EventListener);
    }
  }
  for (const child of children) {
    if (child === null || child === undefined || child === false) {
      continue;
    }
    node.append(child instanceof Node ? child : String(child));
  }
  return node;
}

export type IconName =
  | "overview"
  | "apps"
  | "windows"
  | "settings"
  | "phone"
  | "monitor"
  | "play"
  | "refresh"
  | "search"
  | "close"
  | "check"
  | "alert"
  | "info"
  | "usb"
  | "focus"
  | "trash"
  | "chevron"
  | "globe"
  | "terminal"
  | "copy"
  | "layout"
  | "arrow"
  | "shield"
  | "grid"
  | "activity"
  | "layers";

const ICONS: Record<IconName, string> = {
  overview:
    '<rect x="3" y="3" width="7.5" height="7.5" rx="1.8"/><rect x="13.5" y="3" width="7.5" height="7.5" rx="1.8"/><rect x="3" y="13.5" width="7.5" height="7.5" rx="1.8"/><rect x="13.5" y="13.5" width="7.5" height="7.5" rx="1.8"/>',
  apps: '<rect x="3" y="3" width="18" height="18" rx="3"/><path d="M3 9h18"/><path d="M9 9v12"/><path d="M9 3v3"/>',
  windows:
    '<rect x="3" y="4" width="18" height="16" rx="2.6"/><path d="M3 9h18"/><path d="M9.5 9v11"/>',
  settings:
    '<path d="M4 6h8"/><path d="M17 6h3"/><circle cx="14.5" cy="6" r="2.2"/><path d="M4 12h3"/><path d="M12 12h8"/><circle cx="9.5" cy="12" r="2.2"/><path d="M4 18h8"/><path d="M17 18h3"/><circle cx="14.5" cy="18" r="2.2"/>',
  phone: '<rect x="6" y="2.4" width="12" height="19.2" rx="2.6"/><path d="M10.4 18.6h3.2"/>',
  monitor:
    '<rect x="2.5" y="3.5" width="19" height="13" rx="2"/><path d="M8.5 20.5h7"/><path d="M12 16.5v4"/>',
  play: '<path d="M8 5.4v13.2L18.4 12z"/>',
  refresh: '<path d="M21 12a9 9 0 1 1-2.64-6.36"/><path d="M21 3v6h-6"/>',
  search: '<circle cx="11" cy="11" r="7"/><path d="M20 20l-3.6-3.6"/>',
  close: '<path d="M18 6 6 18"/><path d="M6 6l12 12"/>',
  check: '<path d="M20 6 9 17l-5-5"/>',
  alert:
    '<path d="M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z"/><path d="M12 9v4"/><path d="M12 17h.01"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5"/><path d="M12 8h.01"/>',
  usb: '<path d="M9 2.5v5"/><path d="M15 2.5v5"/><path d="M6 7.5h12v3.5a6 6 0 0 1-12 0z"/><path d="M12 17v4.5"/>',
  focus:
    '<path d="M8.5 3.5H5.5a2 2 0 0 0-2 2v3"/><path d="M15.5 3.5h3a2 2 0 0 1 2 2v3"/><path d="M8.5 20.5h-3a2 2 0 0 1-2-2v-3"/><path d="M15.5 20.5h3a2 2 0 0 0 2-2v-3"/>',
  trash:
    '<path d="M3.5 6h17"/><path d="M9 6V3.8h6V6"/><path d="M18.6 6 17.7 20H6.3L5.4 6"/><path d="M10 10.5v5.5"/><path d="M14 10.5v5.5"/>',
  chevron: '<path d="m6 9 6 6 6-6"/>',
  globe:
    '<circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3c2.5 2.6 3.8 5.7 3.8 9S14.5 18.4 12 21c-2.5-2.6-3.8-5.7-3.8-9S9.5 5.6 12 3z"/>',
  terminal: '<path d="m4 17 6-6-6-6"/><path d="M12 19h8"/>',
  copy: '<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V5a2 2 0 0 1 2-2h10"/>',
  layout:
    '<rect x="3" y="3" width="18" height="18" rx="2.6"/><path d="M3 9h18"/><path d="M9 21V9"/>',
  arrow: '<path d="M5 12h14"/><path d="m13 6 6 6-6 6"/>',
  shield: '<path d="M12 3 4.5 6v6c0 4.2 3 7.4 7.5 9 4.5-1.6 7.5-4.8 7.5-9V6z"/><path d="m9 12 2 2 4-4"/>',
  grid: '<rect x="3" y="3" width="8" height="8" rx="1.6"/><rect x="13" y="3" width="8" height="8" rx="1.6"/><rect x="3" y="13" width="8" height="8" rx="1.6"/><rect x="13" y="13" width="8" height="8" rx="1.6"/>',
  activity: '<path d="M3 12h4l2.5-7 5 14 2.5-7h4"/>',
  layers: '<path d="m12 3 9 5-9 5-9-5 9-5z"/><path d="m3 12 9 5 9-5"/><path d="m3 16 9 5 9-5"/>',
};

export function icon(name: IconName, className = "icon"): HTMLSpanElement {
  const span = document.createElement("span");
  span.className = className;
  span.setAttribute("aria-hidden", "true");
  span.innerHTML = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">${ICONS[name]}</svg>`;
  return span;
}

export function spinner(className = "spinner"): HTMLSpanElement {
  const span = document.createElement("span");
  span.className = className;
  span.setAttribute("aria-hidden", "true");
  return span;
}

export function formatClock(date: Date, locale: string): string {
  return date.toLocaleTimeString(locale, {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}
