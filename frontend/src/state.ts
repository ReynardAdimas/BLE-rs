import type { AdapterInfo, DeviceInfo, ServerEvent } from "./api";

export type ToastKind = "error" | "info";

export interface Toast {
  kind: ToastKind;
  message: string;
}

export type SseStatus = "connecting" | "connected" | "reconnecting";

export interface DeviceTabState {
  // Per-device fields (GATT tree, log, busy) are added in step 5.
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
}

export type Action =
  | ServerEvent
  | { type: "sse_status"; status: SseStatus }
  | { type: "busy"; action: string; busy: boolean }
  | { type: "toast"; kind: ToastKind; message: string }
  | { type: "dismiss_toast" }
  | { type: "open_tab"; id: string }
  | { type: "close_tab"; id: string }
  | { type: "set_active_tab"; id: string | null };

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
  };
}

function devicesToRecord(devices: DeviceInfo[]): Record<string, DeviceInfo> {
  const out: Record<string, DeviceInfo> = {};
  for (const device of devices) out[device.id] = device;
  return out;
}

function closeTabsForMissingDevices(
  state: AppState,
  presentIds: Set<string>,
): Pick<AppState, "tabs" | "activeTab" | "toast"> {
  const tabs: Record<string, DeviceTabState> = {};
  const removed: string[] = [];
  for (const id of Object.keys(state.tabs)) {
    if (presentIds.has(id)) tabs[id] = state.tabs[id];
    else removed.push(id);
  }
  const activeTab = state.activeTab !== null && !presentIds.has(state.activeTab) ? null : state.activeTab;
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
      const reconciled = closeTabsForMissingDevices(state, new Set(Object.keys(devices)));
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
    case "adapter":
      return { ...state, adapter: event.adapter };
    case "device":
      return { ...state, devices: { ...state.devices, [event.device.id]: event.device } };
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
    // Per-device GATT events are handled in step 5.
    case "gatt_value":
    case "gatt_props":
    case "gatt_changed":
      return state;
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
      if (!(action.id in state.devices)) return state;
      const tabs = action.id in state.tabs ? state.tabs : { ...state.tabs, [action.id]: {} };
      return { ...state, tabs, activeTab: action.id };
    }
    case "close_tab": {
      if (!(action.id in state.tabs)) return state;
      const tabs = { ...state.tabs };
      delete tabs[action.id];
      return { ...state, tabs, activeTab: state.activeTab === action.id ? null : state.activeTab };
    }
    case "set_active_tab": {
      const activeTab = action.id !== null && action.id in state.tabs ? action.id : null;
      return { ...state, activeTab };
    }
  }
}

export interface Store {
  getState(): AppState;
  dispatch(action: Action): void;
  subscribe(listener: () => void): () => void;
}

export function createStore(initial: AppState = initialState()): Store {
  let state = initial;
  const listeners = new Set<() => void>();
  return {
    getState: () => state,
    dispatch(action) {
      const next = reduce(state, action);
      if (next === state) return;
      state = next;
      for (const listener of listeners) listener();
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}
