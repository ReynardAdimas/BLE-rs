import type { DeviceInfo } from "../api";
import type { AppState } from "../state";
import { deviceName } from "./format";
import { createGattTreeView, type GattTreeHandlers } from "./gattTree";
import { createLogPanel, type LogPanelHandlers } from "./logPanel";

export interface DeviceDetailHandlers extends GattTreeHandlers, LogPanelHandlers {
  onConnect(id: string): void;
  onDisconnect(id: string): void;
  onPair(id: string): void;
}

export interface DeviceDetailView {
  element: HTMLElement;
  render(state: AppState, id: string): void;
}

function makeBadge(text: string, tone: "success" | "accent" | "warning" | "muted"): HTMLSpanElement {
  const badge = document.createElement("span");
  const tones = {
    success: "border-success/30 bg-success/15 text-success",
    accent: "border-accent/30 bg-accent/15 text-accent",
    warning: "border-warning/30 bg-warning/15 text-warning",
    muted: "border-white/10 bg-white/5 text-ink-secondary",
  };
  badge.className = `inline-flex shrink-0 items-center rounded-full border px-2 py-0.5 text-[11px] font-medium ${tones[tone]}`;
  badge.textContent = text;
  return badge;
}

function makeSpinner(): HTMLSpanElement {
  const spinner = document.createElement("span");
  spinner.className =
    "inline-block h-3.5 w-3.5 shrink-0 animate-spin rounded-full border-2 border-current border-t-transparent";
  spinner.setAttribute("aria-hidden", "true");
  return spinner;
}

function makeActionButton(
  label: string,
  busy: boolean,
  disabled: boolean,
  primary: boolean,
  onClick: () => void,
): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.disabled = disabled;
  if (busy) button.setAttribute("aria-busy", "true");
  button.className = [
    "inline-flex h-9 items-center justify-center gap-2 rounded-full px-4 text-sm font-medium transition-colors",
    "disabled:cursor-not-allowed disabled:opacity-40",
    primary
      ? "bg-accent font-semibold text-white hover:bg-accent/90"
      : "border border-white/10 bg-white/5 text-ink hover:bg-white/10",
  ].join(" ");
  if (busy) button.append(makeSpinner());
  const text = document.createElement("span");
  text.textContent = busy ? `${label}…` : label;
  button.append(text);
  button.addEventListener("click", onClick);
  return button;
}

function makeRow(label: string, value: string, mono = false): HTMLElement {
  const row = document.createElement("div");
  row.className =
    "flex flex-wrap items-baseline justify-between gap-x-4 gap-y-0.5 border-b border-white/5 pb-2 last:border-b-0 last:pb-0";

  const dt = document.createElement("dt");
  dt.className = "text-xs text-ink-secondary";
  dt.textContent = label;

  const dd = document.createElement("dd");
  dd.className = `min-w-0 max-w-full break-words text-sm text-ink ${
    mono ? "font-mono text-xs" : ""
  }`;
  dd.textContent = value;

  row.append(dt, dd);
  return row;
}

function makeListBlock(label: string, items: string[]): HTMLElement {
  const block = document.createElement("div");
  block.className = "mt-3 border-t border-white/5 pt-3";

  const heading = document.createElement("div");
  heading.className = "text-xs text-ink-secondary";
  heading.textContent = label;

  const list = document.createElement("ul");
  list.className = "mt-1.5 flex flex-col gap-1";
  for (const item of items) {
    const li = document.createElement("li");
    li.className = "break-all font-mono text-xs text-ink";
    li.textContent = item;
    list.append(li);
  }

  block.append(heading, list);
  return block;
}

function renderHeader(
  device: DeviceInfo,
  state: AppState,
  id: string,
  handlers: DeviceDetailHandlers,
): HTMLElement {
  const card = document.createElement("section");
  card.className = "rounded-xl border border-white/10 bg-card p-4 shadow-sm md:p-5";

  const top = document.createElement("div");
  top.className = "flex flex-wrap items-start justify-between gap-4";

  const identity = document.createElement("div");
  identity.className = "min-w-0 flex-1";

  const name = document.createElement("h1");
  name.className = "truncate text-lg font-semibold tracking-tight";
  const displayName = deviceName(device);
  name.textContent = displayName;
  name.title = displayName;

  const meta = document.createElement("div");
  meta.className = "mt-1 flex flex-wrap items-center gap-2";

  const address = document.createElement("span");
  address.className = "truncate font-mono text-xs text-ink-secondary";
  address.textContent = device.address;
  address.title = device.address;
  meta.append(address);

  meta.append(
    device.connected ? makeBadge("Connected", "success") : makeBadge("Disconnected", "muted"),
  );
  if (device.paired) meta.append(makeBadge("Paired", "accent"));
  if (state.adapter?.discovering) meta.append(makeBadge("Discovering", "warning"));

  identity.append(name, meta);

  const tab = state.tabs[id];
  const actionBusy = tab?.actionBusy ?? {};
  const headerBusy =
    actionBusy.connect === true ||
    actionBusy.disconnect === true ||
    actionBusy.pair === true;

  const actions = document.createElement("div");
  actions.className = "flex shrink-0 flex-wrap items-center gap-2";

  if (device.connected) {
    actions.append(
      makeActionButton(
        "Disconnect",
        actionBusy.disconnect === true,
        headerBusy,
        false,
        () => handlers.onDisconnect(id),
      ),
    );
  } else {
    actions.append(
      makeActionButton(
        "Connect",
        actionBusy.connect === true,
        headerBusy,
        true,
        () => handlers.onConnect(id),
      ),
    );
  }
  if (!device.paired) {
    actions.append(
      makeActionButton(
        "Pair",
        actionBusy.pair === true,
        headerBusy,
        false,
        () => handlers.onPair(id),
      ),
    );
  }

  top.append(identity, actions);
  card.append(top);
  return card;
}

function renderProperties(device: DeviceInfo): HTMLElement {
  const card = document.createElement("section");
  card.className = "rounded-xl border border-white/10 bg-card p-4 shadow-sm md:p-5";

  const heading = document.createElement("h2");
  heading.className = "text-xs font-semibold tracking-wider text-ink-secondary uppercase";
  heading.textContent = "Properties";

  const dl = document.createElement("dl");
  dl.className = "mt-3 flex flex-col gap-2";

  dl.append(
    makeRow("Address", `${device.address} (${device.addressType})`, true),
  );
  if (device.rssi !== null) dl.append(makeRow("RSSI", `${device.rssi} dBm`));
  if (device.txPower !== null) dl.append(makeRow("TX Power", `${device.txPower} dBm`));
  dl.append(makeRow("Connected", device.connected ? "Yes" : "No"));
  dl.append(makeRow("Paired", device.paired ? "Yes" : "No"));
  dl.append(makeRow("Bonded", device.bonded ? "Yes" : "No"));
  dl.append(makeRow("Trusted", device.trusted ? "Yes" : "No"));

  if (device.class !== null) {
    const hex = device.class.toString(16).toUpperCase().padStart(4, "0");
    dl.append(makeRow("Class", `0x${hex} (${device.class})`, true));
  }
  if (device.icon) dl.append(makeRow("Icon", device.icon));
  if (device.modalias) dl.append(makeRow("Modalias", device.modalias, true));

  card.append(heading, dl);

  if (device.uuids.length > 0) {
    card.append(makeListBlock("UUIDs", device.uuids));
  }
  if (device.manufacturerData.length > 0) {
    card.append(
      makeListBlock(
        "Manufacturer data",
        device.manufacturerData.map((entry) => {
          const company = `0x${entry.companyId.toString(16).toUpperCase().padStart(4, "0")}`;
          return entry.data ? `${company} · ${entry.data}` : company;
        }),
      ),
    );
  }
  if (device.serviceData.length > 0) {
    card.append(
      makeListBlock(
        "Service data",
        device.serviceData.map((entry) => (entry.data ? `${entry.uuid} · ${entry.data}` : entry.uuid)),
      ),
    );
  }

  return card;
}

export function createDeviceDetailView(handlers: DeviceDetailHandlers): DeviceDetailView {
  const element = document.createElement("div");
  element.className = "mx-auto flex w-full max-w-4xl flex-col gap-4";
  const headerHost = document.createElement("div");
  const propertiesHost = document.createElement("div");
  const gattTree = createGattTreeView(handlers);
  const logPanel = createLogPanel(handlers);
  element.append(headerHost, propertiesHost, gattTree.element, logPanel.element);

  return {
    element,
    render(state, id) {
      const device = state.devices[id];
      gattTree.render(state, id);
      logPanel.render(state, id);
      if (!device) {
        const message = document.createElement("div");
        message.className =
          "rounded-xl border border-white/10 bg-card p-4 text-sm text-ink-secondary shadow-sm";
        message.textContent = "Device no longer available.";
        headerHost.replaceChildren(message);
        propertiesHost.replaceChildren();
        return;
      }
      headerHost.replaceChildren(renderHeader(device, state, id, handlers));
      propertiesHost.replaceChildren(renderProperties(device));
    },
  };
}
