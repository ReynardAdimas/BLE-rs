import type { Store, Toast, ToastKind } from "../state";

export type Route =
  | { kind: "devices" }
  | { kind: "device"; id: string }
  | { kind: "invalid" };

export const DEVICES_HASH = "#/devices";

export function parseRoute(hash: string): Route {
  if (hash === "" || hash === "#" || hash === "#/" || hash === DEVICES_HASH) {
    return { kind: "devices" };
  }
  if (!hash.startsWith("#/devices/")) return { kind: "invalid" };
  const encoded = hash.slice("#/devices/".length);
  if (encoded === "" || encoded.includes("/")) return { kind: "invalid" };
  try {
    const id = decodeURIComponent(encoded);
    return id === "" ? { kind: "invalid" } : { kind: "device", id };
  } catch {
    return { kind: "invalid" };
  }
}

export function formatRoute(route: Route): string {
  if (route.kind === "device") return `#/devices/${encodeURIComponent(route.id)}`;
  return DEVICES_HASH;
}

export interface RouteResult {
  /** Hash to replace the address bar with (list fallback), or null. */
  redirect: string | null;
  toast: Pick<Toast, "kind" | "message"> | null;
}

/**
 * Applies a parsed route to the store. A device route waits until the first
 * snapshot is available before validating the device id.
 */
export function applyRoute(store: Store, route: Route): RouteResult {
  const state = store.getState();
  if (route.kind === "devices") {
    store.dispatch({ type: "set_active_tab", id: null });
    return { redirect: null, toast: null };
  }
  if (!state.hasSnapshot) {
    return { redirect: null, toast: null };
  }
  if (route.kind === "invalid") {
    store.dispatch({ type: "set_active_tab", id: null });
    return {
      redirect: DEVICES_HASH,
      toast: { kind: "error" as ToastKind, message: "Invalid route" },
    };
  }
  if (!(route.id in state.devices)) {
    store.dispatch({ type: "set_active_tab", id: null });
    return {
      redirect: DEVICES_HASH,
      toast: { kind: "error" as ToastKind, message: `Unknown device: ${route.id}` },
    };
  }
  store.dispatch({ type: "open_tab", id: route.id });
  return { redirect: null, toast: null };
}
