import { getState, openEventStream } from "./api";
import { createStore } from "./state";
import { applyRoute, DEVICES_HASH, formatRoute, parseRoute, type Route } from "./ui/router";
import "./style.css";

const app = document.querySelector<HTMLDivElement>("#app");
const store = createStore();

let pre: HTMLPreElement | null = null;
let applyingRoute = false;
let lastHasSnapshot = store.getState().hasSnapshot;

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function render(): void {
  if (!app) return;
  if (!pre) {
    pre = document.createElement("pre");
    app.replaceChildren(pre);
  }
  const s = store.getState();
  const lines = [
    `WebBLE — ${location.hash || DEVICES_HASH}`,
    `SSE: ${s.sseStatus}${s.sseStatus === "reconnecting" ? " (Reconnecting…)" : ""}`,
    `Adapter: ${
      s.adapter
        ? `${s.adapter.name || s.adapter.alias || s.adapter.id} (${s.adapter.address})`
        : "none"
    }`,
    `Devices: ${Object.keys(s.devices).length}`,
    `Tabs: ${Object.keys(s.tabs).join(", ") || "none"}`,
    `Active: ${s.activeTab ?? "devices"}`,
    s.toast ? `Toast [${s.toast.kind}]: ${s.toast.message}` : "",
  ].filter(Boolean);
  pre.textContent = lines.join("\n");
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
      replaceHash(formatRoute({ kind: "devices" }));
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
