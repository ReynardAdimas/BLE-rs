import { afterEach, describe, expect, it, vi } from "vitest";
import {
  connectDevice,
  getGatt,
  parseServerEvent,
  setPower,
  startScan,
  writeGatt,
} from "./api";

afterEach(() => {
  vi.unstubAllGlobals();
});

function stubFetch(status: number, body: unknown) {
  const fetchMock = vi.fn(async (_path: string, _init?: RequestInit) => ({
    ok: status >= 200 && status < 300,
    status,
    json: async () => body,
  }));
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

describe("API client", () => {
  it("URL-encodes device ids and sends bodyless POSTs without a JSON body", async () => {
    const fetchMock = stubFetch(200, { ok: true });
    await connectDevice("hci0:AA:BB:CC:DD:EE:FF");
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/devices/hci0%3AAA%3ABB%3ACC%3ADD%3AEE%3AFF/connect",
      { method: "POST" },
    );

    await startScan();
    expect(fetchMock).toHaveBeenLastCalledWith("/api/scan/start", { method: "POST" });

    await getGatt("hci0:AA:BB:CC:DD:EE:FF");
    expect(fetchMock).toHaveBeenLastCalledWith(
      "/api/devices/hci0%3AAA%3ABB%3ACC%3ADD%3AEE%3AFF/gatt",
      undefined,
    );
  });

  it("sends JSON bodies for power and gatt write", async () => {
    const fetchMock = stubFetch(200, { ok: true });
    await setPower(true);
    expect(fetchMock).toHaveBeenCalledWith("/api/adapter/power", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ powered: true }),
    });

    await writeGatt("/p/char", "characteristic", "0102", "command");
    expect(fetchMock).toHaveBeenLastCalledWith("/api/gatt/write", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        path: "/p/char",
        kind: "characteristic",
        valueHex: "0102",
        writeType: "command",
      }),
    });

    await writeGatt("/p/char", "characteristic", "0102");
    const body = (fetchMock.mock.lastCall?.[1] as RequestInit).body as string;
    expect(JSON.parse(body)).toEqual({ path: "/p/char", kind: "characteristic", valueHex: "0102" });
  });

  it("surfaces the backend error field and falls back for non-JSON errors", async () => {
    stubFetch(409, { error: "Device is not connected" });
    await expect(getGatt("hci0:AA")).rejects.toThrow("Device is not connected");

    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: false, status: 503, json: async () => { throw new Error("no"); } })));
    await expect(startScan()).rejects.toThrow("Request failed (503)");
  });
});

describe("parseServerEvent", () => {
  it("parses all known event types, including adapter: null", () => {
    expect(parseServerEvent('{"type":"state","adapter":null,"devices":[]}')).toEqual({
      type: "state",
      adapter: null,
      devices: [],
    });
    expect(parseServerEvent('{"type":"adapter","adapter":null}')).toEqual({
      type: "adapter",
      adapter: null,
    });
    expect(parseServerEvent('{"type":"device","device":{}}')).toEqual({
      type: "device",
      device: {},
    });
    expect(parseServerEvent('{"type":"device_removed","id":"x"}')).toEqual({
      type: "device_removed",
      id: "x",
    });
    expect(
      parseServerEvent('{"type":"gatt_value","deviceId":"d","path":"p","value":"AA","timestamp":1}'),
    ).toEqual({ type: "gatt_value", deviceId: "d", path: "p", value: "AA", timestamp: 1 });
    expect(
      parseServerEvent('{"type":"gatt_props","deviceId":"d","path":"p","notifying":true}'),
    ).toEqual({ type: "gatt_props", deviceId: "d", path: "p", notifying: true });
    expect(parseServerEvent('{"type":"gatt_changed","deviceId":"d"}')).toEqual({
      type: "gatt_changed",
      deviceId: "d",
    });
  });

  it("ignores malformed JSON, keepalive text and unknown event types", () => {
    expect(parseServerEvent("keepalive")).toBeNull();
    expect(parseServerEvent("{not json")).toBeNull();
    expect(parseServerEvent("null")).toBeNull();
    expect(parseServerEvent('{"type":"error","error":"x"}')).toBeNull();
    expect(parseServerEvent('{"type":"nope"}')).toBeNull();
  });
});
