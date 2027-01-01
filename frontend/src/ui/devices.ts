import type { DeviceInfo } from "../api";
import type { AppState } from "../state";
import { deviceName, filterDevices, rssiBars, sortDevices } from "./format";

export interface DevicesHandlers {
  onOpenDevice(id: string): void;
}

export interface DevicesView {
  element: HTMLElement;
  render(state: AppState): void;
}

function makeBadge(text: string, tone: "success" | "accent" | "warning"): HTMLSpanElement {
  const badge = document.createElement("span");
  const tones = {
    success: "border-success/30 bg-success/15 text-success",
    accent: "border-accent/30 bg-accent/15 text-accent",
    warning: "border-warning/30 bg-warning/15 text-warning",
  };
  badge.className = `inline-flex items-center rounded-full border px-2 py-0.5 text-[11px] font-medium ${tones[tone]}`;
  badge.textContent = text;
  return badge;
}

function makeSignalBars(rssi: number): HTMLDivElement {
  const bars = document.createElement("div");
  bars.className = "flex h-4 items-end gap-0.5";
  bars.setAttribute("aria-hidden", "true");
  const level = rssiBars(rssi);
  const heights = ["h-1", "h-2", "h-3", "h-4"];
  for (let i = 0; i < 4; i++) {
    const bar = document.createElement("span");
    bar.className = `w-1 rounded-sm ${heights[i]} ${
      i < level ? "bg-accent" : "bg-white/15"
    }`;
    bars.append(bar);
  }
  return bars;
}

function makeDeviceItem(
  device: DeviceInfo,
  discovering: boolean,
  onOpen: () => void,
): HTMLButtonElement {
  const item = document.createElement("button");
  item.type = "button";
  item.className =
    "flex w-full items-center gap-3 rounded-xl border border-white/10 bg-card px-4 py-3 text-left shadow-sm transition-colors hover:bg-white/[0.06]";
  item.addEventListener("click", onOpen);

  const main = document.createElement("div");
  main.className = "min-w-0 flex-1";

  const name = document.createElement("div");
  name.className = "truncate text-sm font-medium text-ink";
  const displayName = deviceName(device);
  name.textContent = displayName;
  name.title = displayName;

  const address = document.createElement("div");
  address.className = "mt-0.5 truncate font-mono text-xs text-ink-secondary";
  address.textContent = device.address;
  address.title = device.address;

  main.append(name, address);

  const badges: HTMLSpanElement[] = [];
  if (device.connected) badges.push(makeBadge("Connected", "success"));
  if (device.paired) badges.push(makeBadge("Paired", "accent"));
  if (discovering) badges.push(makeBadge("Discovering", "warning"));
  if (badges.length > 0) {
    const badgeRow = document.createElement("div");
    badgeRow.className = "mt-1.5 flex flex-wrap items-center gap-1.5";
    badgeRow.append(...badges);
    main.append(badgeRow);
  }

  const signal = document.createElement("div");
  signal.className = "flex shrink-0 flex-col items-end gap-1";
  if (device.rssi !== null) {
    const rssiText = document.createElement("span");
    rssiText.className = "font-mono text-xs text-ink-secondary";
    rssiText.textContent = `${device.rssi} dBm`;
    signal.append(rssiText, makeSignalBars(device.rssi));
  } else {
    const none = document.createElement("span");
    none.className = "text-xs text-ink-secondary";
    none.textContent = "—";
    signal.append(none);
  }

  item.append(main, signal);
  return item;
}

function makeEmptyState(title: string, hint: string): HTMLElement {
  const wrap = document.createElement("div");
  wrap.className =
    "flex flex-col items-center justify-center rounded-xl border border-dashed border-white/10 bg-card/50 px-4 py-12 text-center";
  wrap.setAttribute("role", "status");

  const heading = document.createElement("div");
  heading.className = "text-sm font-medium text-ink";
  heading.textContent = title;

  const sub = document.createElement("div");
  sub.className = "mt-1 max-w-sm text-sm text-ink-secondary";
  sub.textContent = hint;

  wrap.append(heading, sub);
  return wrap;
}

export function createDevicesView(handlers: DevicesHandlers): DevicesView {
  const element = document.createElement("div");
  element.className = "mx-auto flex w-full max-w-4xl flex-col gap-3";

  const search = document.createElement("input");
  search.type = "search";
  search.placeholder = "Search devices";
  search.setAttribute("aria-label", "Search devices");
  search.className =
    "h-9 w-full rounded-[10px] border border-white/10 bg-card px-3 text-sm text-ink placeholder:text-ink-secondary/70 outline-none focus:border-accent/70";

  const list = document.createElement("div");
  list.className = "flex flex-col gap-2";

  element.append(search, list);

  let query = "";
  let lastState: AppState | null = null;

  function renderList(state: AppState): void {
    const adapter = state.adapter;
    const discovering = adapter?.discovering === true;
    const all = sortDevices(Object.values(state.devices));
    const filtered = filterDevices(all, query);

    if (query.trim() !== "" && filtered.length === 0) {
      list.replaceChildren(makeEmptyState("No devices match", "Try a different name or address."));
      return;
    }

    if (all.length === 0) {
      if (adapter === null) {
        list.replaceChildren(
          makeEmptyState(
            "No Bluetooth adapter or BlueZ unavailable.",
            "Check that BlueZ is running and an adapter is present.",
          ),
        );
      } else if (!adapter.powered) {
        list.replaceChildren(
          makeEmptyState("Bluetooth is off", "Turn on the adapter to scan for devices."),
        );
      } else if (adapter.discovering) {
        list.replaceChildren(
          makeEmptyState("Searching…", "Looking for nearby Bluetooth LE devices."),
        );
      } else {
        list.replaceChildren(
          makeEmptyState("No devices yet", "Start a scan to discover nearby Bluetooth LE devices."),
        );
      }
      return;
    }

    const fragment = document.createDocumentFragment();
    for (const device of filtered) {
      fragment.append(
        makeDeviceItem(device, discovering, () => handlers.onOpenDevice(device.id)),
      );
    }
    list.replaceChildren(fragment);
  }

  search.addEventListener("input", () => {
    query = search.value;
    if (lastState) renderList(lastState);
  });

  return {
    element,
    render(state) {
      lastState = state;
      renderList(state);
    },
  };
}
