import { describe, expect, it, vi } from "vitest";
import type { AdapterInfo, DeviceInfo, StateEvent } from "./api";
import { createStore, initialState, reduce, type AppState, type DeviceTabState } from "./state";

function device(id: string, overrides: Partial<DeviceInfo> = {}): DeviceInfo {
  return {
    id,
    path: `/org/bluez/${id}`,
    adapter: "hci0",
    address: "AA:BB:CC:DD:EE:FF",
    addressType: "public",
    name: null,
    alias: null,
    rssi: null,
    txPower: null,
    connected: false,
    paired: false,
    bonded: false,
    trusted: false,
    blocked: false,
    servicesResolved: false,
    legacyPairing: false,
    uuids: [],
    manufacturerData: [],
    serviceData: [],
    class: null,
    icon: null,
    modalias: null,
    lastSeen: 0,
    ...overrides,
  };
}

function adapter(overrides: Partial<AdapterInfo> = {}): AdapterInfo {
  return {
    id: "hci0",
    path: "/org/bluez/hci0",
    address: "00:11:22:33:44:55",
    addressType: "public",
    name: "hci0",
    alias: "hci0",
    powered: true,
    discovering: false,
    discoverable: false,
    pairable: true,
    ...overrides,
  };
}

function stateEvent(devices: DeviceInfo[], a: AdapterInfo | null = adapter()): StateEvent {
  return { type: "state", adapter: a, devices };
}

function withTabs(tabIds: string[], active: string | null, devices: DeviceInfo[]): AppState {
  let s: AppState = reduce(initialState(), stateEvent(devices));
  for (const id of tabIds) s = reduce(s, { type: "open_tab", id });
  return reduce(s, { type: "set_active_tab", id: active });
}

describe("snapshot & device events", () => {
  it("starts empty with connecting SSE and no snapshot", () => {
    const s = initialState();
    expect(s.adapter).toBeNull();
    expect(s.devices).toEqual({});
    expect(s.tabs).toEqual({});
    expect(s.toast).toBeNull();
    expect(s.sseStatus).toBe("connecting");
    expect(s.hasSnapshot).toBe(false);
  });

  it("replaces the full snapshot on state", () => {
    let s = reduce(initialState(), stateEvent([device("hci0:A")]));
    expect(s.hasSnapshot).toBe(true);
    expect(Object.keys(s.devices)).toEqual(["hci0:A"]);

    s = reduce(s, stateEvent([device("hci0:B"), device("hci0:C")]));
    expect(Object.keys(s.devices).sort()).toEqual(["hci0:B", "hci0:C"]);
  });

  it("replaces adapter including null", () => {
    let s = reduce(initialState(), { type: "adapter", adapter: adapter() });
    expect(s.adapter?.powered).toBe(true);
    s = reduce(s, { type: "adapter", adapter: null });
    expect(s.adapter).toBeNull();
  });

  it("upserts devices", () => {
    let s = reduce(initialState(), stateEvent([device("hci0:A", { name: "Old" })]));
    s = reduce(s, { type: "device", device: device("hci0:A", { name: "New" }) });
    expect(s.devices["hci0:A"].name).toBe("New");
    s = reduce(s, { type: "device", device: device("hci0:B") });
    expect(Object.keys(s.devices).sort()).toEqual(["hci0:A", "hci0:B"]);
  });

  it("removes a device and closes its tab with an info toast", () => {
    const devices = [device("hci0:A"), device("hci0:B")];
    let s = withTabs(["hci0:A", "hci0:B"], "hci0:A", devices);
    s = reduce(s, { type: "device_removed", id: "hci0:A" });

    expect(s.devices["hci0:A"]).toBeUndefined();
    expect("hci0:A" in s.tabs).toBe(false);
    expect("hci0:B" in s.tabs).toBe(true);
    expect(s.activeTab).toBeNull();
    expect(s.toast?.kind).toBe("info");
    expect(s.toast?.message).toContain("hci0:A");
  });

  it("keeps the active tab when removing another device's tab", () => {
    const devices = [device("hci0:A"), device("hci0:B")];
    let s = withTabs(["hci0:A", "hci0:B"], "hci0:A", devices);
    s = reduce(s, { type: "device_removed", id: "hci0:B" });
    expect(s.activeTab).toBe("hci0:A");
    expect(s.toast?.kind).toBe("info");
  });

  it("removing a device without an open tab does not toast", () => {
    let s = reduce(initialState(), stateEvent([device("hci0:A")]));
    s = reduce(s, { type: "device_removed", id: "hci0:A" });
    expect(s.devices).toEqual({});
    expect(s.toast).toBeNull();
  });
});

describe("resync state", () => {
  it("closes tabs for devices missing from the snapshot and keeps the rest", () => {
    const devices = [device("hci0:A"), device("hci0:B"), device("hci0:C")];
    let s = withTabs(["hci0:A", "hci0:B"], "hci0:A", devices);
    s = reduce(s, stateEvent([device("hci0:A"), device("hci0:C")]));

    expect("hci0:A" in s.tabs).toBe(true);
    expect("hci0:B" in s.tabs).toBe(false);
    expect("hci0:C" in s.devices).toBe(true);
    expect(s.activeTab).toBe("hci0:A");
    expect(s.toast?.kind).toBe("info");
    expect(s.toast?.message).toContain("hci0:B");
  });

  it("falls back to the list when the active tab disappears", () => {
    let s = withTabs(["hci0:A"], "hci0:A", [device("hci0:A")]);
    s = reduce(s, stateEvent([]));
    expect(s.tabs).toEqual({});
    expect(s.activeTab).toBeNull();
    expect(s.toast?.kind).toBe("info");
  });

  it("keeps tabs and log placeholders for disconnected devices", () => {
    const connected = device("hci0:A", { connected: true });
    let s = withTabs(["hci0:A"], "hci0:A", [connected]);
    s = reduce(s, stateEvent([device("hci0:A", { connected: false })]));
    expect("hci0:A" in s.tabs).toBe(true);
    expect(s.activeTab).toBe("hci0:A");
    expect(s.toast).toBeNull();
  });
});

describe("tabs", () => {
  it("opens an existing device tab and focuses it", () => {
    let s = reduce(initialState(), stateEvent([device("hci0:A")]));
    s = reduce(s, { type: "open_tab", id: "hci0:A" });
    expect("hci0:A" in s.tabs).toBe(true);
    expect(s.activeTab).toBe("hci0:A");
  });

  it("does not open a tab for an unknown device", () => {
    const s = reduce(initialState(), { type: "open_tab", id: "nope" });
    expect(s.tabs).toEqual({});
    expect(s.activeTab).toBeNull();
  });

  it("keeps an existing tab object when re-opened", () => {
    let s = reduce(initialState(), stateEvent([device("hci0:A")]));
    s = reduce(s, { type: "open_tab", id: "hci0:A" });
    const tab: DeviceTabState = s.tabs["hci0:A"];
    s = reduce(s, { type: "open_tab", id: "hci0:A" });
    expect(s.tabs["hci0:A"]).toBe(tab);
  });

  it("closes tabs and returns to the list when closing the active tab", () => {
    const devices = [device("hci0:A"), device("hci0:B")];
    let s = withTabs(["hci0:A", "hci0:B"], "hci0:A", devices);
    s = reduce(s, { type: "close_tab", id: "hci0:B" });
    expect("hci0:B" in s.tabs).toBe(false);
    expect(s.activeTab).toBe("hci0:A");
    s = reduce(s, { type: "close_tab", id: "hci0:A" });
    expect(s.tabs).toEqual({});
    expect(s.activeTab).toBeNull();
  });

  it("sets the active tab only to an open tab or null", () => {
    let s = withTabs(["hci0:A"], "hci0:A", [device("hci0:A")]);
    s = reduce(s, { type: "set_active_tab", id: null });
    expect(s.activeTab).toBeNull();
    s = reduce(s, { type: "set_active_tab", id: "nope" });
    expect(s.activeTab).toBeNull();
    s = reduce(s, { type: "set_active_tab", id: "hci0:A" });
    expect(s.activeTab).toBe("hci0:A");
  });
});

describe("toast, busy and SSE status", () => {
  it("keeps only the latest toast, dismisses manually and never auto-dismisses", () => {
    let s = reduce(initialState(), { type: "toast", kind: "error", message: "first" });
    s = reduce(s, { type: "toast", kind: "info", message: "second" });
    expect(s.toast).toEqual({ kind: "info", message: "second" });
    s = reduce(s, { type: "device", device: device("hci0:A") });
    expect(s.toast?.message).toBe("second");
    s = reduce(s, { type: "dismiss_toast" });
    expect(s.toast).toBeNull();
  });

  it("tracks busy actions independently", () => {
    let s = reduce(initialState(), { type: "busy", action: "power", busy: true });
    s = reduce(s, { type: "busy", action: "scan", busy: true });
    expect(s.busy).toEqual({ power: true, scan: true });
    s = reduce(s, { type: "busy", action: "power", busy: false });
    expect(s.busy).toEqual({ scan: true });
  });

  it("tracks SSE status changes", () => {
    let s = reduce(initialState(), { type: "sse_status", status: "connected" });
    expect(s.sseStatus).toBe("connected");
    s = reduce(s, { type: "sse_status", status: "reconnecting" });
    expect(s.sseStatus).toBe("reconnecting");
    s = reduce(s, { type: "sse_status", status: "connected" });
    expect(s.sseStatus).toBe("connected");
  });
});

describe("store", () => {
  it("notifies subscribers only when state changes", () => {
    const store = createStore();
    const listener = vi.fn();
    const unsubscribe = store.subscribe(listener);
    store.dispatch({ type: "sse_status", status: "connected" });
    expect(listener).toHaveBeenCalledTimes(1);
    store.dispatch({ type: "sse_status", status: "connected" });
    expect(listener).toHaveBeenCalledTimes(1);
    unsubscribe();
    store.dispatch({ type: "busy", action: "scan", busy: true });
    expect(listener).toHaveBeenCalledTimes(1);
  });
});
