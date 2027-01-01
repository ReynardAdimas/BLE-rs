import type {
  AdapterInfo,
  CharacteristicInfo,
  DescriptorInfo,
  DeviceInfo,
  ServerEvent,
  ServiceInfo,
} from "./api";
import { getGatt } from "./api";

export type ToastKind = "error" | "info";

export interface Toast {
  kind: ToastKind;
  message: string;
}

export type SseStatus = "connecting" | "connected" | "reconnecting";

export type LogDirection = "read" | "notify";

export interface LogEntry {
  /** Backend epoch milliseconds (read response or gatt_value event). */
  timestamp: number;
  direction: LogDirection;
  path: string;
  name: string | null;
  valueHex: string;
}

export const MAX_LOG = 200;

export interface DeviceTabState {
  services: ServiceInfo[];
  loading: boolean;
  error: string | null;
  log: LogEntry[];
  selectedPath: string | null;
  notifyBusy: Record<string, boolean>;
  actionBusy: Record<string, boolean>;
  /** Token of the in-flight tree request, or null. */
  refreshToken: number | null;
  /** A restart is requested while a request is in flight (or queued to start). */
  refreshQueued: boolean;
}

export interface AppState {
  adapter: AdapterInfo | null;
  devices: Record<string, DeviceInfo>;
  /** Open detail tabs, in insertion order. */
  tabs: Record<string, DeviceTabState>;
  /** Active detail device id, or null while on the device list. */
  activeTab: string | null;
  toast: Toast | null;
  sseStatus: SseStatus;
  /** In-flight actions, e.g. `power`, `scan`. */
  busy: Record<string, boolean>;
  /** True once a state snapshot has arrived from fetch or SSE. */
  hasSnapshot: boolean;
  /** Monotonic token source for tree refresh requests. */
  nextToken: number;
}

export type Action =
  | ServerEvent
  | { type: "sse_status"; status: SseStatus }
  | { type: "busy"; action: string; busy: boolean }
  | { type: "toast"; kind: ToastKind; message: string }
  | { type: "dismiss_toast" }
  | { type: "open_tab"; id: string }
  | { type: "close_tab"; id: string }
  | { type: "set_active_tab"; id: string | null }
  | { type: "gatt_refresh_request"; id: string }
  | { type: "gatt_refresh_begin"; id: string }
  | { type: "gatt_refresh_success"; id: string; token: number; services: ServiceInfo[] }
  | { type: "gatt_refresh_error"; id: string; token: number; error: string }
  | { type: "gatt_read_result"; id: string; path: string; valueHex: string; timestamp: number }
  | { type: "log_clear"; id: string }
  | { type: "select_path"; id: string; path: string | null }
  | { type: "notify_busy"; id: string; path: string; busy: boolean }
  | { type: "action_busy"; id: string; action: string; busy: boolean };

export function initialState(): AppState {
  return {
    adapter: null,
    devices: {},
    tabs: {},
    activeTab: null,
    toast: null,
    sseStatus: "connecting",
    busy: {},
    hasSnapshot: false,
    nextToken: 0,
  };
}

function newTab(): DeviceTabState {
  return {
    services: [],
    loading: false,
    error: null,
    log: [],
    selectedPath: null,
    notifyBusy: {},
    actionBusy: {},
    refreshToken: null,
    refreshQueued: false,
  };
}

function devicesToRecord(devices: DeviceInfo[]): Record<string, DeviceInfo> {
  const out: Record<string, DeviceInfo> = {};
  for (const device of devices) out[device.id] = device;
  return out;
}

function updateTab(
  state: AppState,
  id: string,
  fn: (tab: DeviceTabState) => DeviceTabState,
): AppState {
  const tab = state.tabs[id];
  if (!tab) return state;
  const next = fn(tab);
  if (next === tab) return state;
  return { ...state, tabs: { ...state.tabs, [id]: next } };
}

function clearTreeTab(tab: DeviceTabState): DeviceTabState {
  if (
    tab.services.length === 0 &&
    !tab.loading &&
    tab.error === null &&
    tab.refreshToken === null &&
    !tab.refreshQueued
  ) {
    return tab;
  }
  return {
    ...tab,
    services: [],
    loading: false,
    error: null,
    selectedPath: null,
    refreshToken: null,
    refreshQueued: false,
  };
}

function queueRefreshTab(tab: DeviceTabState): DeviceTabState {
  if (tab.refreshQueued) return tab;
  return { ...tab, refreshQueued: true, loading: true };
}

function queueRefresh(state: AppState, id: string): AppState {
  const tab = state.tabs[id];
  if (!tab || !state.devices[id]?.connected) return state;
  const next = queueRefreshTab(tab);
  if (next === tab) return state;
  return { ...state, tabs: { ...state.tabs, [id]: next } };
}

function findCharacteristic(services: ServiceInfo[], path: string): CharacteristicInfo | null {
  for (const service of services) {
    for (const characteristic of service.characteristics) {
      if (characteristic.path === path) return characteristic;
    }
  }
  return null;
}

function setNotifying(
  services: ServiceInfo[],
  path: string,
  notifying: boolean,
): ServiceInfo[] | null {
  let changed = false;
  const next = services.map((service) => {
    let serviceChanged = false;
    const characteristics = service.characteristics.map((characteristic) => {
      if (characteristic.path !== path || characteristic.notifying === notifying) {
        return characteristic;
      }
      serviceChanged = true;
      return { ...characteristic, notifying };
    });
    if (!serviceChanged) return service;
    changed = true;
    return { ...service, characteristics };
  });
  return changed ? next : null;
}

function withValueHex(
  services: ServiceInfo[],
  path: string,
  valueHex: string,
): { services: ServiceInfo[]; name: string | null; found: boolean } {  let found = false;
  let changed = false;
  let name: string | null = null;
  const next = services.map((service) => {
    let serviceChanged = false;
    const characteristics = service.characteristics.map((characteristic) => {
      if (characteristic.path === path) {
        found = true;
        name = characteristic.name;
        if (characteristic.valueHex === valueHex) return characteristic;
        serviceChanged = true;
        return { ...characteristic, valueHex };
      }
      let charChanged = false;
      const descriptors = characteristic.descriptors.map((descriptor) => {
        if (descriptor.path === path) {
          found = true;
          name = descriptor.name;
          if (descriptor.valueHex === valueHex) return descriptor;
          charChanged = true;
          return { ...descriptor, valueHex };
        }
        return descriptor;
      });
      if (!charChanged) return characteristic;
      serviceChanged = true;
      return { ...characteristic, descriptors };
    });
    if (!serviceChanged) return service;
    changed = true;
    return { ...service, characteristics };
  });
  return { services: changed ? next : services, name, found };
}

function appendLog(tab: DeviceTabState, entry: LogEntry): DeviceTabState {
  const log = [...tab.log, entry];
  return { ...tab, log: log.length > MAX_LOG ? log.slice(-MAX_LOG) : log };
}

function findNodeName(services: ServiceInfo[], path: string): string | null {
  for (const service of services) {
    for (const characteristic of service.characteristics) {
      if (characteristic.path === path) return characteristic.name;
      for (const descriptor of characteristic.descriptors) {
        if (descriptor.path === path) return descriptor.name;
      }
    }
  }
  return null;
}

function hasNodePath(services: ServiceInfo[], path: string): boolean {
  for (const service of services) {
    for (const characteristic of service.characteristics) {
      if (characteristic.path === path) return true;
      for (const descriptor of characteristic.descriptors) {
        if (descriptor.path === path) return true;
      }
    }
  }
  return false;
}

function closeTabsForMissingDevices(
  state: AppState,
  devices: Record<string, DeviceInfo>,
): Pick<AppState, "tabs" | "activeTab" | "toast"> {
  const tabs: Record<string, DeviceTabState> = {};
  const removed: string[] = [];
  for (const id of Object.keys(state.tabs)) {
    const device = devices[id];
    if (!device) {
      removed.push(id);
      continue;
    }
    let tab = state.tabs[id];
    const oldDevice = state.devices[id];
    if (!device.connected) tab = clearTreeTab(tab);
    else if (!oldDevice?.connected) tab = queueRefreshTab(tab);
    tabs[id] = tab;
  }
  const activeTab =
    state.activeTab !== null && state.activeTab in tabs ? state.activeTab : null;
  const toast =
    removed.length > 0
      ? {
          kind: "info" as const,
          message: `Closed tab for removed device${removed.length > 1 ? "s" : ""}: ${removed.join(", ")}`,
        }
      : state.toast;
  return { tabs, activeTab, toast };
}

function reduceServerEvent(state: AppState, event: ServerEvent): AppState {
  switch (event.type) {
    case "state": {
      const devices = devicesToRecord(event.devices);
      const reconciled = closeTabsForMissingDevices(state, devices);
      return {
        ...state,
        adapter: event.adapter,
        devices,
        tabs: reconciled.tabs,
        activeTab: reconciled.activeTab,
        toast: reconciled.toast,
        hasSnapshot: true,
      };
    }
    case "adapter": {
      let next: AppState = { ...state, adapter: event.adapter };
      if (!event.adapter || !event.adapter.powered) {
        for (const id of Object.keys(next.tabs)) {
          next = updateTab(next, id, clearTreeTab);
        }
      }
      return next;
    }
    case "device": {
      const oldDevice = state.devices[event.device.id];
      let next: AppState = {
        ...state,
        devices: { ...state.devices, [event.device.id]: event.device },
      };
      const tab = next.tabs[event.device.id];
      if (tab) {
        if (!event.device.connected) next = updateTab(next, event.device.id, clearTreeTab);
        else if (!oldDevice?.connected) next = queueRefresh(next, event.device.id);
      }
      return next;
    }
    case "device_removed": {
      if (!(event.id in state.devices)) return state;
      const devices = { ...state.devices };
      delete devices[event.id];
      const tabs = { ...state.tabs };
      const hadTab = event.id in tabs;
      if (hadTab) delete tabs[event.id];
      const activeTab = state.activeTab === event.id ? null : state.activeTab;
      const toast = hadTab
        ? { kind: "info" as const, message: `Device removed: ${event.id}` }
        : state.toast;
      return { ...state, devices, tabs, activeTab, toast };
    }
    case "gatt_value":
      return updateTab(state, event.deviceId, (tab) => {
        const characteristic = findCharacteristic(tab.services, event.path);
        if (!characteristic || !characteristic.notifying) return tab;
        return appendLog(tab, {
          timestamp: event.timestamp,
          direction: "notify",
          path: event.path,
          name: characteristic.name,
          valueHex: event.value,
        });
      });
    case "gatt_props":
      return updateTab(state, event.deviceId, (tab) => {
        const services = setNotifying(tab.services, event.path, event.notifying);
        return services ? { ...tab, services } : tab;
      });
    case "gatt_changed":
      return queueRefresh(state, event.deviceId);
  }
}

export function reduce(state: AppState, action: Action): AppState {
  switch (action.type) {
    case "state":
    case "adapter":
    case "device":
    case "device_removed":
    case "gatt_value":
    case "gatt_props":
    case "gatt_changed":
      return reduceServerEvent(state, action);
    case "sse_status":
      return state.sseStatus === action.status ? state : { ...state, sseStatus: action.status };
    case "busy": {
      if ((state.busy[action.action] ?? false) === action.busy) return state;
      const busy = { ...state.busy };
      if (action.busy) busy[action.action] = true;
      else delete busy[action.action];
      return { ...state, busy };
    }
    case "toast":
      return { ...state, toast: { kind: action.kind, message: action.message } };
    case "dismiss_toast":
      return state.toast === null ? state : { ...state, toast: null };
    case "open_tab": {
      const device = state.devices[action.id];
      if (!device) return state;
      if (action.id in state.tabs) {
        return state.activeTab === action.id ? state : { ...state, activeTab: action.id };
      }
      let tab = newTab();
      if (device.connected) tab = queueRefreshTab(tab);
      return {
        ...state,
        tabs: { ...state.tabs, [action.id]: tab },
        activeTab: action.id,
      };
    }
    case "close_tab": {
      if (!(action.id in state.tabs)) return state;
      const tabs = { ...state.tabs };
      delete tabs[action.id];
      return { ...state, tabs, activeTab: state.activeTab === action.id ? null : state.activeTab };
    }
    case "set_active_tab": {
      const activeTab = action.id !== null && action.id in state.tabs ? action.id : null;
      return state.activeTab === activeTab ? state : { ...state, activeTab };
    }
    case "gatt_refresh_request":
      return queueRefresh(state, action.id);
    case "gatt_refresh_begin": {
      const tab = state.tabs[action.id];
      if (
        !tab ||
        !state.devices[action.id]?.connected ||
        tab.refreshToken !== null ||
        !tab.refreshQueued
      ) {
        return state;
      }
      const token = state.nextToken + 1;
      const nextTab: DeviceTabState = {
        ...tab,
        refreshToken: token,
        refreshQueued: false,
        loading: true,
        error: null,
      };
      return {
        ...state,
        nextToken: token,
        tabs: { ...state.tabs, [action.id]: nextTab },
      };
    }
    case "gatt_refresh_success": {
      const tab = state.tabs[action.id];
      if (
        !tab ||
        tab.refreshToken !== action.token ||
        !state.devices[action.id]?.connected
      ) {
        return state;
      }
      const nextTab: DeviceTabState = {
        ...tab,
        services: action.services,
        refreshToken: null,
        error: null,
        loading: tab.refreshQueued,
        selectedPath:
          tab.selectedPath !== null && hasNodePath(action.services, tab.selectedPath)
            ? tab.selectedPath
            : null,
      };
      return { ...state, tabs: { ...state.tabs, [action.id]: nextTab } };
    }
    case "gatt_refresh_error": {
      const tab = state.tabs[action.id];
      if (
        !tab ||
        tab.refreshToken !== action.token ||
        !state.devices[action.id]?.connected
      ) {
        return state;
      }
      const nextTab: DeviceTabState = {
        ...tab,
        services: [],
        refreshToken: null,
        error: action.error,
        loading: tab.refreshQueued,
        selectedPath: null,
      };
      return { ...state, tabs: { ...state.tabs, [action.id]: nextTab } };
    }
    case "gatt_read_result":
      return updateTab(state, action.id, (tab) => {
        const updated = withValueHex(tab.services, action.path, action.valueHex);
        const name = updated.found ? updated.name : findNodeName(tab.services, action.path);
        const next = updated.services === tab.services ? tab : { ...tab, services: updated.services };
        return appendLog(next, {
          timestamp: action.timestamp,
          direction: "read",
          path: action.path,
          name,
          valueHex: action.valueHex,
        });
      });
    case "log_clear":
      return updateTab(state, action.id, (tab) =>
        tab.log.length === 0 ? tab : { ...tab, log: [] },
      );
    case "select_path":
      return updateTab(state, action.id, (tab) =>
        tab.selectedPath === action.path ? tab : { ...tab, selectedPath: action.path },
      );
    case "notify_busy":
      return updateTab(state, action.id, (tab) => {
        if ((tab.notifyBusy[action.path] ?? false) === action.busy) return tab;
        const notifyBusy = { ...tab.notifyBusy };
        if (action.busy) notifyBusy[action.path] = true;
        else delete notifyBusy[action.path];
        return { ...tab, notifyBusy };
      });
    case "action_busy":
      return updateTab(state, action.id, (tab) => {
        if ((tab.actionBusy[action.action] ?? false) === action.busy) return tab;
        const actionBusy = { ...tab.actionBusy };
        if (action.busy) actionBusy[action.action] = true;
        else delete actionBusy[action.action];
        return { ...tab, actionBusy };
      });
  }
}

export interface Store {
  getState(): AppState;
  dispatch(action: Action): void;
  subscribe(listener: () => void): () => void;
}

export interface StoreOptions {
  fetchGatt?: (id: string) => Promise<{ services: ServiceInfo[] }>;
}

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function createStore(initial: AppState = initialState(), options: StoreOptions = {}): Store {
  const fetchGatt = options.fetchGatt ?? getGatt;
  let state = initial;
  const listeners = new Set<() => void>();

  function apply(action: Action): boolean {
    const next = reduce(state, action);
    if (next === state) return false;
    state = next;
    for (const listener of listeners) listener();
    return true;
  }

  function pumpGattRefreshes(): void {
    for (;;) {
      const current = state;
      const id = Object.keys(current.tabs).find((tabId) => {
        const tab = current.tabs[tabId];
        return (
          tab.refreshQueued &&
          tab.refreshToken === null &&
          current.devices[tabId]?.connected === true
        );
      });
      if (id === undefined) return;

      apply({ type: "gatt_refresh_begin", id });
      const token = state.tabs[id]?.refreshToken;
      if (token == null) return;

      let promise: Promise<{ services: ServiceInfo[] }>;
      try {
        promise = fetchGatt(id);
      } catch (err) {
        apply({ type: "gatt_refresh_error", id, token, error: errorMessage(err) });
        continue;
      }
      promise.then(
        (result) => {
          apply({ type: "gatt_refresh_success", id, token, services: result.services });
          pumpGattRefreshes();
        },
        (err) => {
          apply({ type: "gatt_refresh_error", id, token, error: errorMessage(err) });
          pumpGattRefreshes();
        },
      );
    }
  }

  return {
    getState: () => state,
    dispatch(action) {
      apply(action);
      pumpGattRefreshes();
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}
