import { getState, openEventStream } from "./api";
import { createStore } from "./state";
import { deviceName } from "./ui/format";
import { createLayout, renderSidebar, type Layout } from "./ui/layout";
import { applyRoute, DEVICES_HASH, parseRoute, type Route } from "./ui/router";
import "./style.css";

const app = document.querySelector<HTMLDivElement>("#app");
const store = createStore();
const layout: Layout | null = app ? createLayout(app) : null;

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
  if (state.sseStatus !== "reconnecting") {
    layout.banners.replaceChildren();
    return;
  }
  const banner = document.createElement("div");
  banner.className =
    "border-b border-warning/30 bg-warning/10 px-4 py-2 text-center text-sm font-medium text-warning";
  banner.setAttribute("role", "status");
  banner.textContent = "Reconnecting…";
  layout.banners.replaceChildren(banner);
}

function renderToast(state: ReturnType<typeof store.getState>): void {
  if (!layout) return;
  const toast = state.toast;
  if (!toast) {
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
}

function renderContent(state: ReturnType<typeof store.getState>): void {
  if (!layout) return;
  const card = document.createElement("section");
  card.className = "mx-auto max-w-3xl rounded-xl border border-white/10 bg-card p-5 shadow-sm";

  const heading = document.createElement("h1");
  heading.className = "truncate text-lg font-semibold tracking-tight";
  const sub = document.createElement("p");
  sub.className = "mt-1 text-sm text-ink-secondary";

  if (state.activeTab !== null) {
    const device = state.devices[state.activeTab];
    const name = device ? deviceName(device) : state.activeTab;
    heading.textContent = name;
    heading.title = name;
    sub.textContent = device
      ? `${device.address}${device.connected ? " · Connected" : ""}`
      : "Device no longer available";
  } else {
    heading.textContent = "Devices";
    const count = Object.keys(state.devices).length;
    const adapter = state.adapter;
    sub.textContent = adapter
      ? `${count} device${count === 1 ? "" : "s"} · Adapter ${
          adapter.name || adapter.alias || adapter.id
        }${adapter.powered ? " powered" : " powered off"}`
      : "No Bluetooth adapter or BlueZ unavailable.";
  }

  card.append(heading, sub);
  layout.content.replaceChildren(card);
}

function render(): void {
  if (!layout) return;
  const state = store.getState();
  renderSidebar(layout, state, {
    select: navigate,
    close: (id) => store.dispatch({ type: "close_tab", id }),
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
  try {
    const snapshot = await getState();
    store.dispatch(snapshot);
  } catch (err) {
    store.dispatch({ type: "toast", kind: "error", message: errorMessage(err) });
  }

  openEventStream({
    onEvent: (event) => store.dispatch(event),
    onOpen: () => store.dispatch({ type: "sse_status", status: "connected" }),
    onError: () => store.dispatch({ type: "sse_status", status: "reconnecting" }),
  });
}

void boot();
