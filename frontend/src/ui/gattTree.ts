import type {
  CharacteristicInfo,
  DescriptorInfo,
  GattKind,
  ServiceInfo,
} from "../api";
import type { AppState, DeviceTabState } from "../state";
import { hexToAscii } from "./format";
import {
  createWriteForm,
  type GattWriteType,
  type WriteTarget,
} from "./writeForm";

export interface GattTreeHandlers {
  onRefresh(id: string): void;
  onRead(id: string, path: string, kind: GattKind): void;
  onNotify(id: string, path: string, enable: boolean): void;
  onWrite(id: string, path: string, kind: GattKind): void;
  onCloseWrite(id: string): void;
  onWriteSubmit(
    id: string,
    path: string,
    kind: GattKind,
    valueHex: string,
    writeType: GattWriteType,
  ): Promise<number | null>;
}

export interface GattTreeView {
  element: HTMLElement;
  render(state: AppState, id: string): void;
}

function hasFlag(flags: string[], ...names: string[]): boolean {
  return names.some((name) => flags.includes(name));
}

function handleLabel(handle: number | null): string | null {
  return handle === null ? null : `0x${handle.toString(16).toUpperCase().padStart(4, "0")}`;
}

function makeSpinner(small = false): HTMLSpanElement {
  const spinner = document.createElement("span");
  spinner.className = `inline-block shrink-0 animate-spin rounded-full border-2 border-current border-t-transparent ${
    small ? "h-3 w-3" : "h-3.5 w-3.5"
  }`;
  spinner.setAttribute("aria-hidden", "true");
  return spinner;
}

function makeSmallButton(
  label: string,
  busy: boolean,
  selected: boolean,
  disabled: boolean,
  onClick: () => void,
): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.disabled = disabled;
  if (busy) button.setAttribute("aria-busy", "true");
  button.className = [
    "inline-flex h-7 items-center justify-center gap-1.5 rounded-full border px-3 text-xs font-medium transition-colors",
    "disabled:cursor-not-allowed disabled:opacity-40",
    selected
      ? "border-accent/50 bg-accent/15 text-accent"
      : "border-white/10 bg-white/5 text-ink hover:bg-white/10",
  ].join(" ");
  if (busy) button.append(makeSpinner(true));
  const text = document.createElement("span");
  text.textContent = busy ? `${label}…` : label;
  button.append(text);
  button.addEventListener("click", onClick);
  return button;
}

function makeIdentity(name: string | null, uuid: string): HTMLElement {
  const wrap = document.createElement("div");
  wrap.className = "min-w-0";
  if (name) {
    const nameEl = document.createElement("div");
    nameEl.className = "truncate text-sm font-medium text-ink";
    nameEl.textContent = name;
    nameEl.title = name;
    wrap.append(nameEl);
  }
  const uuidEl = document.createElement("div");
  uuidEl.className = name
    ? "break-all font-mono text-xs text-ink-secondary"
    : "break-all font-mono text-xs text-ink";
  uuidEl.textContent = uuid;
  uuidEl.title = uuid;
  wrap.append(uuidEl);
  return wrap;
}

function makeValueBlock(valueHex: string): HTMLElement {
  const wrap = document.createElement("div");
  wrap.className = "space-y-0.5";

  const hex = document.createElement("div");
  hex.className = "font-mono text-xs break-all whitespace-pre-wrap text-ink";
  hex.textContent = valueHex;

  const ascii = document.createElement("div");
  ascii.className = "font-mono text-xs break-all whitespace-pre-wrap text-ink-secondary";
  ascii.textContent = hexToAscii(valueHex);

  wrap.append(hex, ascii);
  return wrap;
}

function appendMeta(
  container: HTMLElement,
  flags: string[],
  handle: number | null,
): void {
  const meta = document.createElement("div");
  meta.className = "flex flex-wrap items-center gap-1.5";

  const handleText = handleLabel(handle);
  if (handleText) {
    const handleEl = document.createElement("span");
    handleEl.className = "font-mono text-[11px] text-ink-secondary";
    handleEl.textContent = handleText;
    meta.append(handleEl);
  }

  for (const flag of flags) {
    const badge = document.createElement("span");
    badge.className =
      "rounded-[5px] border border-white/10 bg-white/5 px-1.5 py-0.5 font-mono text-[10px] leading-none text-ink-secondary";
    badge.textContent = flag;
    meta.append(badge);
  }

  if (meta.childElementCount > 0) container.append(meta);
}

function makeBadge(text: string, tone: "accent" | "muted"): HTMLSpanElement {
  const badge = document.createElement("span");
  badge.className = `inline-flex shrink-0 items-center rounded-full border px-2 py-0.5 text-[10px] font-medium ${
    tone === "accent"
      ? "border-accent/30 bg-accent/15 text-accent"
      : "border-white/10 bg-white/5 text-ink-secondary"
  }`;
  badge.textContent = text;
  return badge;
}

function makeNotifyToggle(
  label: string,
  notifying: boolean,
  busy: boolean,
  onToggle: () => void,
): HTMLElement {
  const wrap = document.createElement("div");
  wrap.className = "flex items-center gap-1.5";

  if (busy) wrap.append(makeSpinner(true));

  const text = document.createElement("span");
  text.className = "text-[11px] text-ink-secondary";
  text.textContent = "Notify";

  const toggle = document.createElement("button");
  toggle.type = "button";
  toggle.setAttribute("role", "switch");
  toggle.setAttribute("aria-label", `Notify ${label}`);
  toggle.setAttribute("aria-checked", String(notifying));
  if (busy) toggle.setAttribute("aria-busy", "true");
  toggle.disabled = busy;
  toggle.className = [
    "relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border border-white/10 transition-colors",
    "disabled:cursor-not-allowed disabled:opacity-40",
    notifying ? "bg-accent" : "bg-white/15",
  ].join(" ");
  const thumb = document.createElement("span");
  thumb.className = `inline-block h-4 w-4 rounded-full bg-white shadow transition-transform ${
    notifying ? "translate-x-4" : "translate-x-0.5"
  }`;
  toggle.append(thumb);
  toggle.addEventListener("click", onToggle);

  wrap.append(text, toggle);
  return wrap;
}

function nodeLabel(info: { name: string | null; uuid: string }): string {
  return info.name ?? info.uuid;
}

function findWriteTarget(id: string, services: ServiceInfo[], path: string): WriteTarget | null {
  for (const service of services) {
    for (const characteristic of service.characteristics) {
      if (characteristic.path === path) {
        return {
          id,
          path,
          kind: "characteristic",
          name: characteristic.name,
          uuid: characteristic.uuid,
          flags: characteristic.flags,
        };
      }
      for (const descriptor of characteristic.descriptors) {
        if (descriptor.path === path) {
          return {
            id,
            path,
            kind: "descriptor",
            name: descriptor.name,
            uuid: descriptor.uuid,
            flags: descriptor.flags,
          };
        }
      }
    }
  }
  return null;
}

function renderDescriptor(
  descriptor: DescriptorInfo,
  tab: DeviceTabState,
  id: string,
  handlers: GattTreeHandlers,
): HTMLElement {
  const node = document.createElement("div");
  const selected = tab.selectedPath === descriptor.path;
  node.className = [
    "rounded-[10px] border border-white/10 bg-window/40 p-3",
    selected ? "ring-1 ring-accent/50" : "",
  ].join(" ");

  const row = document.createElement("div");
  row.className = "flex flex-wrap items-start justify-between gap-2";

  const info = document.createElement("div");
  info.className = "min-w-0 flex-1 space-y-1.5";
  info.append(makeIdentity(descriptor.name, descriptor.uuid));
  appendMeta(info, descriptor.flags, descriptor.handle);
  if (descriptor.valueHex) info.append(makeValueBlock(descriptor.valueHex));

  const actions = document.createElement("div");
  actions.className = "flex shrink-0 flex-wrap items-center gap-1.5";

  if (hasFlag(descriptor.flags, "read")) {
    const key = `read:${descriptor.path}`;
    const busy = tab.actionBusy[key] === true;
    actions.append(
      makeSmallButton("Read", busy, false, busy, () =>
        handlers.onRead(id, descriptor.path, "descriptor"),
      ),
    );
  }
  if (hasFlag(descriptor.flags, "write", "write-without-response")) {
    actions.append(
      makeSmallButton("Write", false, selected, false, () =>
        handlers.onWrite(id, descriptor.path, "descriptor"),
      ),
    );
  }

  row.append(info);
  if (actions.childElementCount > 0) row.append(actions);
  node.append(row);
  return node;
}

function renderCharacteristic(
  characteristic: CharacteristicInfo,
  tab: DeviceTabState,
  id: string,
  handlers: GattTreeHandlers,
): HTMLElement {
  const wrapper = document.createElement("div");
  const selected = tab.selectedPath === characteristic.path;
  wrapper.className = [
    "rounded-[10px] border border-white/10 bg-window/40 p-3",
    selected ? "ring-1 ring-accent/50" : "",
  ].join(" ");

  const row = document.createElement("div");
  row.className = "flex flex-wrap items-start justify-between gap-2";

  const info = document.createElement("div");
  info.className = "min-w-0 flex-1 space-y-1.5";
  info.append(makeIdentity(characteristic.name, characteristic.uuid));
  appendMeta(info, characteristic.flags, characteristic.handle);
  if (characteristic.valueHex) info.append(makeValueBlock(characteristic.valueHex));

  const actions = document.createElement("div");
  actions.className = "flex shrink-0 flex-wrap items-center gap-1.5";

  if (hasFlag(characteristic.flags, "read")) {
    const key = `read:${characteristic.path}`;
    const busy = tab.actionBusy[key] === true;
    actions.append(
      makeSmallButton("Read", busy, false, busy, () =>
        handlers.onRead(id, characteristic.path, "characteristic"),
      ),
    );
  }
  if (hasFlag(characteristic.flags, "write", "write-without-response")) {
    actions.append(
      makeSmallButton("Write", false, selected, false, () =>
        handlers.onWrite(id, characteristic.path, "characteristic"),
      ),
    );
  }
  if (hasFlag(characteristic.flags, "notify", "indicate")) {
    const busy = tab.notifyBusy[characteristic.path] === true;
    actions.append(
      makeNotifyToggle(
        nodeLabel(characteristic),
        characteristic.notifying,
        busy,
        () => handlers.onNotify(id, characteristic.path, !characteristic.notifying),
      ),
    );
  }

  row.append(info);
  if (actions.childElementCount > 0) row.append(actions);
  wrapper.append(row);

  if (characteristic.descriptors.length > 0) {
    const descriptors = document.createElement("div");
    descriptors.className = "mt-3 ml-2 flex flex-col gap-2 border-l border-white/10 pl-3";
    for (const descriptor of characteristic.descriptors) {
      descriptors.append(renderDescriptor(descriptor, tab, id, handlers));
    }
    wrapper.append(descriptors);
  }

  return wrapper;
}

export function createGattTreeView(handlers: GattTreeHandlers): GattTreeView {
  const element = document.createElement("section");
  element.className = "rounded-xl border border-white/10 bg-card p-4 shadow-sm md:p-5";

  const topHost = document.createElement("div");
  const bodyHost = document.createElement("div");
  const writeForm = createWriteForm({
    onSubmit: (target, valueHex, writeType) =>
      handlers.onWriteSubmit(
        target.id,
        target.path,
        target.kind,
        valueHex,
        writeType,
      ),
    onClose: () => {
      if (lastId !== null) handlers.onCloseWrite(lastId);
    },
  });
  element.append(topHost, bodyHost, writeForm.element);

  const expanded = new Set<string>();
  let lastState: AppState | null = null;
  let lastId: string | null = null;

  function renderCurrent(): void {
    if (lastState && lastId !== null) render(lastState, lastId);
  }

  function renderService(
    service: ServiceInfo,
    tab: DeviceTabState,
    id: string,
  ): HTMLElement {
    const isOpen = expanded.has(service.path);
    const serviceEl = document.createElement("div");
    serviceEl.className =
      "overflow-hidden rounded-[10px] border border-white/10 bg-window/40";

    const header = document.createElement("div");
    header.className = "flex items-center gap-2 px-3 py-2";

    const toggle = document.createElement("button");
    toggle.type = "button";
    toggle.className = "flex min-w-0 flex-1 items-center gap-2 text-left";
    toggle.setAttribute("aria-expanded", String(isOpen));
    toggle.addEventListener("click", () => {
      if (expanded.has(service.path)) expanded.delete(service.path);
      else expanded.add(service.path);
      renderCurrent();
    });

    const chevron = document.createElement("span");
    chevron.className = "w-3 shrink-0 text-xs text-ink-secondary";
    chevron.setAttribute("aria-hidden", "true");
    chevron.textContent = isOpen ? "▾" : "▸";

    toggle.append(chevron, makeIdentity(service.name, service.uuid));
    if (service.primary) toggle.append(makeBadge("Primary", "accent"));
    header.append(toggle);

    const handleText = handleLabel(service.handle);
    if (handleText) {
      const handleEl = document.createElement("span");
      handleEl.className = "shrink-0 font-mono text-[11px] text-ink-secondary";
      handleEl.textContent = handleText;
      header.append(handleEl);
    }

    serviceEl.append(header);

    if (isOpen) {
      const children = document.createElement("div");
      children.className = "flex flex-col gap-2 border-t border-white/5 p-3";
      if (service.characteristics.length === 0) {
        const empty = document.createElement("div");
        empty.className = "px-1 text-xs text-ink-secondary";
        empty.textContent = "No characteristics";
        children.append(empty);
      } else {
        for (const characteristic of service.characteristics) {
          children.append(renderCharacteristic(characteristic, tab, id, handlers));
        }
      }
      serviceEl.append(children);
    }

    return serviceEl;
  }

  function render(state: AppState, id: string): void {
    lastState = state;
    lastId = id;

    const device = state.devices[id];
    const tab = state.tabs[id];
    const connected = device?.connected === true && tab !== undefined;
    const services = tab?.services ?? [];
    const loading = tab?.loading === true;
    const error = tab?.error ?? null;

    if (!connected || services.length === 0) {
      expanded.clear();
    } else {
      const existing = new Set(services.map((service) => service.path));
      for (const path of [...expanded]) {
        if (!existing.has(path)) expanded.delete(path);
      }
    }

    const top = document.createElement("div");
    top.className = "flex flex-wrap items-center justify-between gap-2";

    const heading = document.createElement("h2");
    heading.className = "text-xs font-semibold tracking-wider text-ink-secondary uppercase";
    heading.textContent = "GATT";
    top.append(heading);

    if (connected && tab) {
      const controls = document.createElement("div");
      controls.className = "flex flex-wrap items-center gap-1.5";
      controls.append(
        makeSmallButton("Expand all", false, false, services.length === 0, () => {
          for (const service of services) expanded.add(service.path);
          renderCurrent();
        }),
        makeSmallButton("Collapse all", false, false, services.length === 0, () => {
          expanded.clear();
          renderCurrent();
        }),
        makeSmallButton("Refresh", loading, false, loading, () => handlers.onRefresh(id)),
      );
      top.append(controls);
    }

    topHost.replaceChildren(top);
    bodyHost.replaceChildren();

    if (!connected || !tab) {
      const hint = document.createElement("div");
      hint.className =
        "mt-3 rounded-[10px] border border-dashed border-white/10 px-3 py-6 text-center text-sm text-ink-secondary";
      hint.textContent = "Connect the device to view GATT services";
      bodyHost.append(hint);
    } else if (error !== null) {
      const errorBox = document.createElement("div");
      errorBox.className =
        "mt-3 flex flex-wrap items-center justify-between gap-3 rounded-[10px] border border-danger/30 bg-danger/10 p-3";
      errorBox.setAttribute("role", "alert");

      const message = document.createElement("div");
      message.className = "min-w-0 flex-1 text-sm break-words text-danger";
      message.textContent = error;

      const retry = makeSmallButton("Retry", loading, false, loading, () =>
        handlers.onRefresh(id),
      );
      errorBox.append(message, retry);
      bodyHost.append(errorBox);
    } else if (loading && services.length === 0) {
      const loadingBox = document.createElement("div");
      loadingBox.className =
        "mt-3 flex items-center justify-center gap-2 rounded-[10px] border border-dashed border-white/10 px-3 py-6 text-sm text-ink-secondary";
      loadingBox.setAttribute("role", "status");
      loadingBox.append(makeSpinner(), document.createTextNode("Loading GATT services…"));
      bodyHost.append(loadingBox);
    } else if (services.length === 0) {
      const empty = document.createElement("div");
      empty.className =
        "mt-3 rounded-[10px] border border-dashed border-white/10 px-3 py-6 text-center text-sm text-ink-secondary";
      empty.textContent = "No GATT services found.";
      bodyHost.append(empty);
    } else {
      const list = document.createElement("div");
      list.className = "mt-3 flex flex-col gap-2";
      for (const service of services) {
        list.append(renderService(service, tab, id));
      }
      bodyHost.append(list);
    }

    const target =
      connected && tab?.selectedPath
        ? findWriteTarget(id, services, tab.selectedPath)
        : null;
    const writeBusy =
      target !== null && tab !== undefined
        ? tab.actionBusy[`write:${target.path}`] === true
        : false;
    writeForm.render(target, writeBusy);
  }

  return { element, render };
}
