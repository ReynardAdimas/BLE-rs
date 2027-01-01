import { describe, expect, it, vi } from "vitest";
import type {
  AdapterInfo,
  CharacteristicInfo,
  DescriptorInfo,
  DeviceInfo,
  ServiceInfo,
  StateEvent,
} from "./api";
import {
  createStore,
  initialState,
  MAX_LOG,
  reduce,
  type AppState,
  type DeviceTabState,
} from "./state";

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

const CHAR_PATH = "/char";
const DESC_PATH = "/char/desc";

function characteristic(overrides: Partial<CharacteristicInfo> = {}): CharacteristicInfo {
  return {
    path: CHAR_PATH,
    uuid: "00002a19-0000-1000-8000-00805f9b34fb",
    name: "Battery Level",
    flags: ["read", "notify"],
    handle: 0x0011,
    valueHex: null,
    notifying: false,
    writeType: null,
    descriptors: [descriptor()],
    ...overrides,
  };
}

function descriptor(overrides: Partial<DescriptorInfo> = {}): DescriptorInfo {
  return {
    path: DESC_PATH,
    uuid: "00002902-0000-1000-8000-00805f9b34fb",
    name: "CCC",
    flags: ["read", "write"],
    handle: 0x0012,
    valueHex: null,
    ...overrides,
  };
}

function tree(overrides: Partial<CharacteristicInfo> = {}): ServiceInfo[] {
  return [
    {
      path: "/service",
      uuid: "0000180f-0000-1000-8000-00805f9b34fb",
      name: "Battery",
      primary: true,
      handle: 0x0010,
      characteristics: [characteristic(overrides)],
    },
  ];
}

function openedTab(connected: boolean, services?: ServiceInfo[]): AppState {
  let s = reduce(initialState(), stateEvent([device("hci0:A", { connected })]));
  s = reduce(s, { type: "open_tab", id: "hci0:A" });
  if (connected && services) {
    s = reduce(s, { type: "gatt_refresh_begin", id: "hci0:A" });
    const token = s.tabs["hci0:A"].refreshToken!;
    s = reduce(s, { type: "gatt_refresh_success", id: "hci0:A", token, services });
  }
  return s;
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
}

describe("per-device GATT state", () => {
  it("updates notifying via gatt_props and only logs gatt_value for notifying tree paths", () => {
    let s = openedTab(true, tree({ notifying: false }));
    s = reduce(s, { type: "gatt_value", deviceId: "hci0:A", path: CHAR_PATH, value: "01", timestamp: 1 });
    expect(s.tabs["hci0:A"].log).toHaveLength(0);

    s = reduce(s, { type: "gatt_value", deviceId: "hci0:A", path: "/unknown", value: "01", timestamp: 2 });
    s = reduce(s, { type: "gatt_value", deviceId: "hci0:A", path: DESC_PATH, value: "01", timestamp: 3 });
    expect(s.tabs["hci0:A"].log).toHaveLength(0);

    s = reduce(s, { type: "gatt_props", deviceId: "hci0:A", path: CHAR_PATH, notifying: true });
    expect(s.tabs["hci0:A"].services[0].characteristics[0].notifying).toBe(true);

    s = reduce(s, { type: "gatt_value", deviceId: "hci0:A", path: CHAR_PATH, value: "AABB", timestamp: 42 });
    expect(s.tabs["hci0:A"].log).toEqual([
      { timestamp: 42, direction: "notify", path: CHAR_PATH, name: "Battery Level", valueHex: "AABB" },
    ]);
  });

  it("ignores events for unopened devices and leaves other tabs untouched", () => {
    let s = reduce(
      initialState(),
      stateEvent([device("hci0:A", { connected: true }), device("hci0:B", { connected: true })]),
    );
    s = reduce(s, { type: "open_tab", id: "hci0:A" });
    s = reduce(s, { type: "gatt_refresh_begin", id: "hci0:A" });
    const token = s.tabs["hci0:A"].refreshToken!;
    s = reduce(s, { type: "gatt_refresh_success", id: "hci0:A", token, services: tree({ notifying: true }) });
    const tabA = s.tabs["hci0:A"];

    s = reduce(s, { type: "gatt_props", deviceId: "hci0:B", path: CHAR_PATH, notifying: true });
    s = reduce(s, { type: "gatt_value", deviceId: "hci0:B", path: CHAR_PATH, value: "AA", timestamp: 1 });
    s = reduce(s, { type: "gatt_changed", deviceId: "hci0:B" });
    expect(s.tabs["hci0:A"]).toBe(tabA);
    expect("hci0:B" in s.tabs).toBe(false);

    s = reduce(s, { type: "gatt_props", deviceId: "hci0:A", path: "/nope", notifying: true });
    expect(s.tabs["hci0:A"]).toBe(tabA);
  });

  it("caps the log at 200 entries and drops the oldest", () => {
    let s = openedTab(true, tree({ notifying: true }));
    for (let i = 1; i <= MAX_LOG + 5; i++) {
      s = reduce(s, {
        type: "gatt_value",
        deviceId: "hci0:A",
        path: CHAR_PATH,
        value: i.toString(16).padStart(2, "0").toUpperCase(),
        timestamp: i,
      });
    }
    const log = s.tabs["hci0:A"].log;
    expect(log).toHaveLength(MAX_LOG);
    expect(log[0].timestamp).toBe(6);
    expect(log[log.length - 1].timestamp).toBe(MAX_LOG + 5);
  });

  it("logs read results for characteristics and descriptors, updates valueHex, and clears log", () => {
    let s = openedTab(true, tree({ notifying: false, valueHex: null }));
    s = reduce(s, {
      type: "gatt_read_result",
      id: "hci0:A",
      path: CHAR_PATH,
      valueHex: "4869",
      timestamp: 777,
    });
    expect(s.tabs["hci0:A"].services[0].characteristics[0].valueHex).toBe("4869");
    expect(s.tabs["hci0:A"].log).toEqual([
      { timestamp: 777, direction: "read", path: CHAR_PATH, name: "Battery Level", valueHex: "4869" },
    ]);

    s = reduce(s, {
      type: "gatt_read_result",
      id: "hci0:A",
      path: DESC_PATH,
      valueHex: "0100",
      timestamp: 778,
    });
    expect(s.tabs["hci0:A"].services[0].characteristics[0].descriptors[0].valueHex).toBe("0100");
    expect(s.tabs["hci0:A"].log[1]).toEqual({
      timestamp: 778,
      direction: "read",
      path: DESC_PATH,
      name: "CCC",
      valueHex: "0100",
    });

    s = reduce(s, { type: "log_clear", id: "hci0:A" });
    expect(s.tabs["hci0:A"].log).toEqual([]);
    expect(s.tabs["hci0:A"].services).toHaveLength(1);
  });

  it("clears the tree on disconnect but keeps tab and log", () => {
    let s = openedTab(true, tree({ notifying: true }));
    s = reduce(s, { type: "gatt_value", deviceId: "hci0:A", path: CHAR_PATH, value: "11", timestamp: 1 });
    s = reduce(s, { type: "device", device: device("hci0:A", { connected: false }) });
    const tab = s.tabs["hci0:A"];
    expect(tab.services).toEqual([]);
    expect(tab.loading).toBe(false);
    expect(tab.error).toBeNull();
    expect(tab.log).toHaveLength(1);
    expect(s.activeTab).toBe("hci0:A");
  });

  it("clears open trees when the adapter powers off but keeps tabs and logs", () => {
    let s = openedTab(true, tree({ notifying: true }));
    s = reduce(s, { type: "gatt_value", deviceId: "hci0:A", path: CHAR_PATH, value: "11", timestamp: 1 });
    s = reduce(s, { type: "adapter", adapter: adapter({ powered: false }) });
    const tab = s.tabs["hci0:A"];
    expect(tab.services).toEqual([]);
    expect(tab.loading).toBe(false);
    expect(tab.log).toHaveLength(1);
    expect(s.adapter?.powered).toBe(false);
  });

  it("clears the tree on resync disconnect and queues refresh on reconnect", () => {
    let s = openedTab(true, tree({ notifying: true }));
    s = reduce(s, { type: "gatt_value", deviceId: "hci0:A", path: CHAR_PATH, value: "11", timestamp: 1 });
    s = reduce(s, stateEvent([device("hci0:A", { connected: false })]));
    expect(s.tabs["hci0:A"].services).toEqual([]);
    expect(s.tabs["hci0:A"].log).toHaveLength(1);
    expect(s.tabs["hci0:A"].refreshQueued).toBe(false);

    s = reduce(s, stateEvent([device("hci0:A", { connected: true })]));
    expect(s.tabs["hci0:A"].refreshQueued).toBe(true);
    expect(s.tabs["hci0:A"].loading).toBe(true);
  });

  it("tracks selectedPath, notifyBusy and actionBusy per device", () => {
    let s = openedTab(false);
    s = reduce(s, { type: "select_path", id: "hci0:A", path: CHAR_PATH });
    s = reduce(s, { type: "notify_busy", id: "hci0:A", path: CHAR_PATH, busy: true });
    s = reduce(s, { type: "action_busy", id: "hci0:A", action: "connect", busy: true });
    expect(s.tabs["hci0:A"].selectedPath).toBe(CHAR_PATH);
    expect(s.tabs["hci0:A"].notifyBusy).toEqual({ [CHAR_PATH]: true });
    expect(s.tabs["hci0:A"].actionBusy).toEqual({ connect: true });
    s = reduce(s, { type: "notify_busy", id: "hci0:A", path: CHAR_PATH, busy: false });
    s = reduce(s, { type: "action_busy", id: "hci0:A", action: "connect", busy: false });
    expect(s.tabs["hci0:A"].notifyBusy).toEqual({});
    expect(s.tabs["hci0:A"].actionBusy).toEqual({});
  });

  it("clears selectedPath when the tree is cleared or a refresh fails", () => {
    let s = openedTab(true, tree());
    s = reduce(s, { type: "select_path", id: "hci0:A", path: CHAR_PATH });
    s = reduce(s, { type: "device", device: device("hci0:A", { connected: false }) });
    expect(s.tabs["hci0:A"].selectedPath).toBeNull();

    s = reduce(s, { type: "device", device: device("hci0:A", { connected: true }) });
    s = reduce(s, { type: "gatt_refresh_begin", id: "hci0:A" });
    let token = s.tabs["hci0:A"].refreshToken!;
    s = reduce(s, { type: "gatt_refresh_success", id: "hci0:A", token, services: tree() });
    s = reduce(s, { type: "select_path", id: "hci0:A", path: CHAR_PATH });
    s = reduce(s, { type: "gatt_refresh_request", id: "hci0:A" });
    s = reduce(s, { type: "gatt_refresh_begin", id: "hci0:A" });
    token = s.tabs["hci0:A"].refreshToken!;
    s = reduce(s, { type: "gatt_refresh_error", id: "hci0:A", token, error: "404" });
    expect(s.tabs["hci0:A"].selectedPath).toBeNull();
  });
});

describe("GATT tree refresh", () => {
  function setup() {
    const calls: Array<ReturnType<typeof deferred<{ services: ServiceInfo[] }>>> = [];
    const fetchGatt = vi.fn((_id: string) => {
      const d = deferred<{ services: ServiceInfo[] }>();
      calls.push(d);
      return d.promise;
    });
    const store = createStore(initialState(), { fetchGatt });
    store.dispatch(stateEvent([device("hci0:A", { connected: true })]));
    store.dispatch({ type: "open_tab", id: "hci0:A" });
    return { store, fetchGatt, calls };
  }

  it("fetches when a connected tab first opens and does not refetch on tab switch", async () => {
    const { store, fetchGatt, calls } = setup();
    expect(fetchGatt).toHaveBeenCalledTimes(1);
    expect(store.getState().tabs["hci0:A"].loading).toBe(true);

    calls[0].resolve({ services: tree({ valueHex: "01" }) });
    await flushMicrotasks();
    expect(store.getState().tabs["hci0:A"].services).toHaveLength(1);
    expect(store.getState().tabs["hci0:A"].loading).toBe(false);

    store.dispatch({ type: "open_tab", id: "hci0:A" });
    store.dispatch({ type: "set_active_tab", id: null });
    store.dispatch({ type: "open_tab", id: "hci0:A" });
    expect(fetchGatt).toHaveBeenCalledTimes(1);
  });

  it("does not fetch while disconnected but fetches on transition to connected", async () => {
    const calls: Array<ReturnType<typeof deferred<{ services: ServiceInfo[] }>>> = [];
    const fetchGatt = vi.fn((_id: string) => {
      const d = deferred<{ services: ServiceInfo[] }>();
      calls.push(d);
      return d.promise;
    });
    const store = createStore(initialState(), { fetchGatt });
    store.dispatch(stateEvent([device("hci0:A", { connected: false })]));
    store.dispatch({ type: "open_tab", id: "hci0:A" });
    expect(fetchGatt).not.toHaveBeenCalled();
    expect(store.getState().tabs["hci0:A"].loading).toBe(false);

    store.dispatch({ type: "device", device: device("hci0:A", { connected: true }) });
    expect(fetchGatt).toHaveBeenCalledTimes(1);
    expect(store.getState().tabs["hci0:A"].loading).toBe(true);
    calls[0].resolve({ services: tree() });
    await flushMicrotasks();
    expect(store.getState().tabs["hci0:A"].services).toHaveLength(1);
  });

  it("coalesces repeated gatt_changed during an in-flight fetch into one refetch", async () => {
    const { store, fetchGatt, calls } = setup();
    expect(fetchGatt).toHaveBeenCalledTimes(1);

    store.dispatch({ type: "gatt_changed", deviceId: "hci0:A" });
    store.dispatch({ type: "gatt_changed", deviceId: "hci0:A" });
    store.dispatch({ type: "gatt_refresh_request", id: "hci0:A" });
    expect(fetchGatt).toHaveBeenCalledTimes(1);
    expect(store.getState().tabs["hci0:A"].refreshQueued).toBe(true);

    calls[0].resolve({ services: tree({ valueHex: "01" }) });
    await flushMicrotasks();
    expect(fetchGatt).toHaveBeenCalledTimes(2);
    expect(store.getState().tabs["hci0:A"].services[0].characteristics[0].valueHex).toBe("01");
    expect(store.getState().tabs["hci0:A"].loading).toBe(true);

    calls[1].resolve({ services: tree({ valueHex: "02" }) });
    await flushMicrotasks();
    expect(fetchGatt).toHaveBeenCalledTimes(2);
    const tab = store.getState().tabs["hci0:A"];
    expect(tab.services[0].characteristics[0].valueHex).toBe("02");
    expect(tab.loading).toBe(false);
    expect(tab.error).toBeNull();
  });

  it("refetches after a failed request when a change arrived in flight", async () => {
    const { store, fetchGatt, calls } = setup();
    store.dispatch({ type: "gatt_changed", deviceId: "hci0:A" });
    calls[0].reject(new Error("first failed"));
    await flushMicrotasks();

    expect(fetchGatt).toHaveBeenCalledTimes(2);
    calls[1].resolve({ services: tree({ valueHex: "02" }) });
    await flushMicrotasks();
    const tab = store.getState().tabs["hci0:A"];
    expect(tab.error).toBeNull();
    expect(tab.services[0].characteristics[0].valueHex).toBe("02");
    expect(tab.loading).toBe(false);
  });

  it("uses the latest error and clears the old tree when a refresh fails", async () => {
    const { store, calls } = setup();
    calls[0].resolve({ services: tree({ valueHex: "01" }) });
    await flushMicrotasks();

    store.dispatch({ type: "gatt_refresh_request", id: "hci0:A" });
    store.dispatch({ type: "gatt_changed", deviceId: "hci0:A" });
    calls[1].reject(new Error("first error"));
    await flushMicrotasks();
    calls[2].reject(new Error("second error"));
    await flushMicrotasks();

    const tab = store.getState().tabs["hci0:A"];
    expect(tab.error).toBe("second error");
    expect(tab.services).toEqual([]);
    expect(tab.loading).toBe(false);
  });

  it("allows retry after an error", async () => {
    const { store, fetchGatt, calls } = setup();
    calls[0].reject(new Error("404 not found"));
    await flushMicrotasks();
    expect(store.getState().tabs["hci0:A"].error).toBe("404 not found");
    expect(store.getState().tabs["hci0:A"].services).toEqual([]);

    store.dispatch({ type: "gatt_refresh_request", id: "hci0:A" });
    expect(fetchGatt).toHaveBeenCalledTimes(2);
    calls[1].resolve({ services: tree() });
    await flushMicrotasks();
    expect(store.getState().tabs["hci0:A"].error).toBeNull();
    expect(store.getState().tabs["hci0:A"].services).toHaveLength(1);
  });

  it("ignores a stale response after disconnect", async () => {
    const { store, calls } = setup();
    store.dispatch({ type: "device", device: device("hci0:A", { connected: false }) });
    expect(store.getState().tabs["hci0:A"].loading).toBe(false);

    calls[0].resolve({ services: tree() });
    await flushMicrotasks();
    expect(store.getState().tabs["hci0:A"].services).toEqual([]);
    expect(store.getState().tabs["hci0:A"].loading).toBe(false);
  });

  it("ignores a stale response from before a disconnect/reconnect cycle", async () => {
    const { store, fetchGatt, calls } = setup();
    store.dispatch({ type: "device", device: device("hci0:A", { connected: false }) });
    store.dispatch({ type: "device", device: device("hci0:A", { connected: true }) });
    expect(fetchGatt).toHaveBeenCalledTimes(2);

    calls[0].resolve({ services: tree({ valueHex: "OLD" }) });
    await flushMicrotasks();
    expect(store.getState().tabs["hci0:A"].services).toEqual([]);
    expect(store.getState().tabs["hci0:A"].loading).toBe(true);

    calls[1].resolve({ services: tree({ valueHex: "NEW" }) });
    await flushMicrotasks();
    expect(store.getState().tabs["hci0:A"].services[0].characteristics[0].valueHex).toBe("NEW");
  });

  it("ignores a stale response after the tab is closed", async () => {
    const { store, calls } = setup();
    store.dispatch({ type: "close_tab", id: "hci0:A" });
    calls[0].resolve({ services: tree() });
    await flushMicrotasks();
    expect(store.getState().tabs).toEqual({});
  });

  it("ignores stale errors after disconnect or tab close", async () => {
    const first = setup();
    first.store.dispatch({ type: "device", device: device("hci0:A", { connected: false }) });
    first.calls[0].reject(new Error("stale error"));
    await flushMicrotasks();
    expect(first.store.getState().tabs["hci0:A"].error).toBeNull();
    expect(first.store.getState().tabs["hci0:A"].loading).toBe(false);

    const second = setup();
    second.store.dispatch({ type: "close_tab", id: "hci0:A" });
    second.calls[0].reject(new Error("stale error"));
    await flushMicrotasks();
    expect(second.store.getState().tabs).toEqual({});
  });
});
