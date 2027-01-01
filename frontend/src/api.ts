export interface AdapterInfo {
  id: string;
  path: string;
  address: string;
  addressType: string;
  name: string | null;
  alias: string | null;
  powered: boolean;
  discovering: boolean;
  discoverable: boolean;
  pairable: boolean;
}

export interface ManufacturerData {
  companyId: number;
  data: string;
}

export interface ServiceData {
  uuid: string;
  data: string;
}

export interface DeviceInfo {
  id: string;
  path: string;
  adapter: string;
  address: string;
  addressType: string;
  name: string | null;
  alias: string | null;
  rssi: number | null;
  txPower: number | null;
  connected: boolean;
  paired: boolean;
  bonded: boolean;
  trusted: boolean;
  blocked: boolean;
  servicesResolved: boolean;
  legacyPairing: boolean;
  uuids: string[];
  uuidNames?: Record<string, string>;
  manufacturerData: ManufacturerData[];
  serviceData: ServiceData[];
  class: number | null;
  icon: string | null;
  modalias: string | null;
  lastSeen: number;
}

export interface DescriptorInfo {
  path: string;
  uuid: string;
  name: string | null;
  flags: string[];
  handle: number | null;
  valueHex: string | null;
}

export interface CharacteristicInfo {
  path: string;
  uuid: string;
  name: string | null;
  flags: string[];
  handle: number | null;
  valueHex: string | null;
  notifying: boolean;
  writeType: string | null;
  descriptors: DescriptorInfo[];
}

export interface ServiceInfo {
  path: string;
  uuid: string;
  name: string | null;
  primary: boolean;
  handle: number | null;
  characteristics: CharacteristicInfo[];
}

export type GattKind = "characteristic" | "descriptor";

export interface StateEvent {
  type: "state";
  adapter: AdapterInfo | null;
  devices: DeviceInfo[];
}

export type ServerEvent =
  | StateEvent
  | { type: "adapter"; adapter: AdapterInfo | null }
  | { type: "device"; device: DeviceInfo }
  | { type: "device_removed"; id: string }
  | { type: "gatt_value"; deviceId: string; path: string; value: string; timestamp: number }
  | { type: "gatt_props"; deviceId: string; path: string; notifying: boolean }
  | { type: "gatt_changed"; deviceId: string };

export interface GattReadResult {
  valueHex: string;
  timestamp: number;
}

export interface GattWriteResult {
  ok: boolean;
  byteCount: number;
}

export interface GattNotifyResult {
  ok: boolean;
  notifying: boolean;
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(path, init);
  if (!res.ok) {
    let message = `Request failed (${res.status})`;
    try {
      const body = (await res.json()) as { error?: unknown };
      if (typeof body.error === "string") message = body.error;
    } catch {
      // Non-JSON error body: fall back to the status message.
    }
    throw new Error(message);
  }
  return (await res.json()) as T;
}

function post<T>(path: string, body?: unknown): Promise<T> {
  if (body === undefined) {
    return request<T>(path, { method: "POST" });
  }
  return request<T>(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

function devicePath(id: string): string {
  return `/api/devices/${encodeURIComponent(id)}`;
}

export function getState(): Promise<StateEvent> {
  return request<StateEvent>("/api/state");
}

export function setPower(powered: boolean): Promise<{ ok: boolean; powered: boolean }> {
  return post("/api/adapter/power", { powered });
}

export function startScan(): Promise<{ ok: boolean }> {
  return post("/api/scan/start");
}

export function stopScan(): Promise<{ ok: boolean }> {
  return post("/api/scan/stop");
}

export function connectDevice(id: string): Promise<{ ok: boolean }> {
  return post(`${devicePath(id)}/connect`);
}

export function disconnectDevice(id: string): Promise<{ ok: boolean }> {
  return post(`${devicePath(id)}/disconnect`);
}

export function pairDevice(id: string): Promise<{ ok: boolean }> {
  return post(`${devicePath(id)}/pair`);
}

export function getGatt(id: string): Promise<{ services: ServiceInfo[] }> {
  return request(`${devicePath(id)}/gatt`);
}

export function readGatt(path: string, kind: GattKind): Promise<GattReadResult> {
  return post("/api/gatt/read", { path, kind });
}

export function writeGatt(
  path: string,
  kind: GattKind,
  valueHex: string,
  writeType?: string,
): Promise<GattWriteResult> {
  const body = writeType ? { path, kind, valueHex, writeType } : { path, kind, valueHex };
  return post("/api/gatt/write", body);
}

export function notifyGatt(path: string, enable: boolean): Promise<GattNotifyResult> {
  return post("/api/gatt/notify", { path, enable });
}

export function parseServerEvent(raw: string): ServerEvent | null {
  let data: unknown;
  try {
    data = JSON.parse(raw);
  } catch {
    return null;
  }
  if (typeof data !== "object" || data === null) return null;
  const type = (data as { type?: unknown }).type;
  switch (type) {
    case "state":
    case "adapter":
    case "device":
    case "device_removed":
    case "gatt_value":
    case "gatt_props":
    case "gatt_changed":
      return data as ServerEvent;
    default:
      return null;
  }
}

export interface EventStreamHandlers {
  onEvent(event: ServerEvent): void;
  onOpen?(): void;
  onError?(): void;
}

/** Opens `/api/events`; returns a function that closes the stream. */
export function openEventStream(handlers: EventStreamHandlers): () => void {
  const source = new EventSource("/api/events");
  source.onopen = () => handlers.onOpen?.();
  source.onerror = () => handlers.onError?.();
  source.onmessage = (ev) => {
    const event = parseServerEvent(ev.data);
    if (event) handlers.onEvent(event);
  };
  return () => source.close();
}
