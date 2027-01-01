import {
  connectDevice,
  disconnectDevice,
  getState,
  notifyGatt,
  openEventStream,
  pairDevice,
  readGatt,
  setPower,
  startScan,
  stopScan,
  writeGatt,
  type GattKind,
} from "./api";
import { createStore } from "./state";
import { createDeviceDetailView, type DeviceDetailView } from "./ui/deviceDetail";
import { createDevicesView } from "./ui/devices";
import { createLayout, renderSidebar, type Layout } from "./ui/layout";
import { applyRoute, DEVICES_HASH, formatRoute, parseRoute, type Route } from "./ui/router";
import { renderToolbar } from "./ui/toolbar";
import type { GattWriteType } from "./ui/writeForm";
import "./style.css";

const app = document.querySelector<HTMLDivElement>("#app");
const store = createStore();
const layout: Layout | null = app ? createLayout(app) : null;
const devicesView = createDevicesView({
  onOpenDevice: (id) => navigate(formatRoute({ kind: "device", id })),
});
const detailViews = new Map<string, DeviceDetailView>();

let applyingRoute = false;
let lastHasSnapshot = store.getState().hasSnapshot;

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function navigate(hash: string): void {
  if (location.hash === hash) applyCurrentRoute();
  else location.hash = hash;
}

function replaceHash(hash: string): void {
  if (location.hash !== hash) history.replaceState(null, "", hash);
}

function applyCurrentRoute(): void {
  const route: Route = parseRoute(location.hash);
  applyingRoute = true;
  try {
    const result = applyRoute(store, route);
    if (result.toast) store.dispatch({ type: "toast", ...result.toast });
    if (result.redirect) replaceHash(result.redirect);
  } finally {
    applyingRoute = false;
  }
}

function renderBanners(state: ReturnType<typeof store.getState>): void {
  if (!layout) return;
  const banners: HTMLElement[] = [];
  if (state.hasSnapshot && state.adapter === null) {
    const banner = document.createElement("div");
    banner.className =
      "border-b border-danger/30 bg-danger/10 px-4 py-2 text-center text-sm font-medium text-danger";
    banner.setAttribute("role", "alert");
    banner.textContent = "No Bluetooth adapter or BlueZ unavailable.";
    banners.push(banner);
  }
  if (state.sseStatus === "reconnecting") {
    const banner = document.createElement("div");
    banner.className =
      "border-b border-warning/30 bg-warning/10 px-4 py-2 text-center text-sm font-medium text-warning";
    banner.setAttribute("role", "status");
    banner.textContent = "Reconnecting…";
    banners.push(banner);
  }
  layout.banners.replaceChildren(...banners);
}

async function runPower(powered: boolean): Promise<void> {
  if (store.getState().busy.power) return;
  store.dispatch({ type: "busy", action: "power", busy: true });
  try {
    await setPower(powered);
  } catch (err) {
    store.dispatch({ type: "toast", kind: "error", message: errorMessage(err) });
  } finally {
    store.dispatch({ type: "busy", action: "power", busy: false });
  }
}

async function runScanToggle(): Promise<void> {
  const state = store.getState();
  if (!state.adapter || state.busy.scan) return;
  const stopping = state.adapter.discovering;
  store.dispatch({ type: "busy", action: "scan", busy: true });
  try {
    if (stopping) await stopScan();
    else await startScan();
  } catch (err) {
    store.dispatch({ type: "toast", kind: "error", message: errorMessage(err) });
  } finally {
    store.dispatch({ type: "busy", action: "scan", busy: false });
  }
}

type DeviceAction = "connect" | "disconnect" | "pair";

async function runDeviceAction(id: string, action: DeviceAction): Promise<void> {
  const tab = store.getState().tabs[id];
  if (!tab) return;
  const busy = tab.actionBusy;
  if (busy.connect || busy.disconnect || busy.pair) return;
  store.dispatch({ type: "action_busy", id, action, busy: true });
  try {
    if (action === "connect") await connectDevice(id);
    else if (action === "disconnect") await disconnectDevice(id);
    else await pairDevice(id);
  } catch (err) {
    store.dispatch({ type: "toast", kind: "error", message: errorMessage(err) });
  } finally {
    store.dispatch({ type: "action_busy", id, action, busy: false });
  }
}

async function runRead(id: string, path: string, kind: GattKind): Promise<void> {
  const tab = store.getState().tabs[id];
  if (!tab) return;
  const key = `read:${path}`;
  if (tab.actionBusy[key]) return;
  store.dispatch({ type: "action_busy", id, action: key, busy: true });
  try {
    const result = await readGatt(path, kind);
    const current = store.getState();
    if (!(id in current.tabs) || !current.devices[id]?.connected) return;
    store.dispatch({
      type: "gatt_read_result",
      id,
      path,
      valueHex: result.valueHex,
      timestamp: result.timestamp,
    });
  } catch (err) {
    store.dispatch({ type: "toast", kind: "error", message: errorMessage(err) });
  } finally {
    store.dispatch({ type: "action_busy", id, action: key, busy: false });
  }
}

async function runNotify(id: string, path: string, enable: boolean): Promise<void> {
  const tab = store.getState().tabs[id];
  if (!tab || tab.notifyBusy[path]) return;
  store.dispatch({ type: "notify_busy", id, path, busy: true });
  try {
    // The response's `notifying` is ignored: status comes from the tree + gatt_props SSE.
    await notifyGatt(path, enable);
  } catch (err) {
    store.dispatch({ type: "toast", kind: "error", message: errorMessage(err) });
  } finally {
    store.dispatch({ type: "notify_busy", id, path, busy: false });
  }
}

async function runWrite(
  id: string,
  path: string,
  kind: GattKind,
  valueHex: string,
  writeType: GattWriteType,
): Promise<number | null> {
  const tab = store.getState().tabs[id];
  if (!tab) return null;
  const key = `write:${path}`;
  if (tab.actionBusy[key]) return null;
  store.dispatch({ type: "action_busy", id, action: key, busy: true });
  try {
    const result = await writeGatt(path, kind, valueHex, writeType);
    return result.byteCount;
  } catch (err) {
    store.dispatch({ type: "toast", kind: "error", message: errorMessage(err) });
    return null;
  } finally {
    store.dispatch({ type: "action_busy", id, action: key, busy: false });
  }
}

let lastToast = store.getState().toast;

type PopoverElement = HTMLElement & {
  showPopover?: () => void;
  hidePopover?: () => void;
};

function openToastPopover(element: HTMLElement): void {
  const el = element as PopoverElement;
  try {
    if (el.matches(":popover-open")) el.hidePopover?.();
  } catch {
    // :popover-open unsupported
  }
  try {
    el.showPopover?.();
  } catch {
    // Popover API unsupported; the fixed-position container still shows the toast.
  }
}

function closeToastPopover(element: HTMLElement): void {
  const el = element as PopoverElement;
  try {
    if (el.matches(":popover-open")) el.hidePopover?.();
  } catch {
    // :popover-open unsupported
  }
}

function renderToast(state: ReturnType<typeof store.getState>): void {
  if (!layout) return;
  const toast = state.toast;
  if (toast === lastToast) return;
  lastToast = toast;
  if (!toast) {
    closeToastPopover(layout.toast);
    layout.toast.replaceChildren();
    return;
  }
  const wrap = document.createElement("div");
  wrap.className =
    "pointer-events-auto flex w-full items-start gap-3 rounded-xl border border-white/10 bg-card/95 px-4 py-3 text-sm shadow-lg backdrop-blur";
  wrap.setAttribute("role", toast.kind === "error" ? "alert" : "status");

  const message = document.createElement("div");
  message.className = `min-w-0 flex-1 break-words ${
    toast.kind === "error" ? "text-danger" : "text-ink"
  }`;
  message.textContent = toast.message;

  const close = document.createElement("button");
  close.type = "button";
  close.className =
    "flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-base leading-none text-ink-secondary hover:bg-white/10 hover:text-ink";
  close.setAttribute("aria-label", "Dismiss notification");
  close.textContent = "×";
  close.addEventListener("click", () => store.dispatch({ type: "dismiss_toast" }));

  wrap.append(message, close);
  layout.toast.replaceChildren(wrap);
  openToastPopover(layout.toast);
}

function renderContent(state: ReturnType<typeof store.getState>): void {
  if (!layout) return;
  for (const id of detailViews.keys()) {
    if (!(id in state.tabs)) detailViews.delete(id);
  }

  if (state.activeTab === null) {
    if (layout.content.firstElementChild !== devicesView.element) {
      layout.content.replaceChildren(devicesView.element);
    }
    devicesView.render(state);
    return;
  }

  const id = state.activeTab;
  let view = detailViews.get(id);
  if (!view) {
    view = createDeviceDetailView({
      onConnect: (deviceId) => void runDeviceAction(deviceId, "connect"),
      onDisconnect: (deviceId) => void runDeviceAction(deviceId, "disconnect"),
      onPair: (deviceId) => void runDeviceAction(deviceId, "pair"),
      onRefresh: (deviceId) => store.dispatch({ type: "gatt_refresh_request", id: deviceId }),
      onRead: (deviceId, path, kind) => void runRead(deviceId, path, kind),
      onNotify: (deviceId, path, enable) => void runNotify(deviceId, path, enable),
      onWrite: (deviceId, path) => store.dispatch({ type: "select_path", id: deviceId, path }),
      onCloseWrite: (deviceId) =>
        store.dispatch({ type: "select_path", id: deviceId, path: null }),
      onWriteSubmit: (deviceId, path, kind, valueHex, writeType) =>
        runWrite(deviceId, path, kind, valueHex, writeType),
      onClearLog: (deviceId) => store.dispatch({ type: "log_clear", id: deviceId }),
    });
    detailViews.set(id, view);
  }
  if (layout.content.firstElementChild !== view.element) {
    layout.content.replaceChildren(view.element);
  }
  view.render(state, id);
}

function render(): void {
  if (!layout) return;
  const state = store.getState();
  renderSidebar(layout, state, {
    select: navigate,
    close: (id) => store.dispatch({ type: "close_tab", id }),
  });
  renderToolbar(layout.toolbar, state, {
    onPowerChange: (powered) => void runPower(powered),
    onScanToggle: () => void runScanToggle(),
  });
  renderBanners(state);
  renderToast(state);
  renderContent(state);
}

store.subscribe(() => {
  render();
  const s = store.getState();
  if (!lastHasSnapshot && s.hasSnapshot) {
    lastHasSnapshot = true;
    applyCurrentRoute();
    return;
  }
  if (!applyingRoute && s.hasSnapshot) {
    const route = parseRoute(location.hash);
    if (route.kind === "device" && !(route.id in s.tabs) && s.activeTab !== route.id) {
      replaceHash(DEVICES_HASH);
    }
  }
});

if (location.hash === "" || location.hash === "#" || location.hash === "#/") {
  replaceHash(DEVICES_HASH);
}

window.addEventListener("hashchange", applyCurrentRoute);
render();

async function boot(): Promise<void> {
  let sseHasState = false;
  openEventStream({
    onEvent: (event) => {
      if (event.type === "state") sseHasState = true;
      store.dispatch(event);
    },
    onOpen: () => store.dispatch({ type: "sse_status", status: "connected" }),
    onError: () => store.dispatch({ type: "sse_status", status: "reconnecting" }),
  });

  try {
    const snapshot = await getState();
    if (!sseHasState) store.dispatch(snapshot);
  } catch (err) {
    if (!sseHasState) {
      store.dispatch({ type: "toast", kind: "error", message: errorMessage(err) });
    }
  }
}

void boot();
