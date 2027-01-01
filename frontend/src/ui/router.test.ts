import { describe, expect, it, vi } from "vitest";
import type { DeviceInfo, StateEvent } from "../api";
import { createStore, initialState } from "../state";
import { applyRoute, formatRoute, parseRoute } from "./router";

function device(id: string): DeviceInfo {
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
  };
}

function snapshot(devices: DeviceInfo[]): StateEvent {
  return { type: "state", adapter: null, devices };
}

describe("parseRoute / formatRoute", () => {
  it("parses the devices route and empty/root hashes as the list", () => {
    for (const hash of ["", "#", "#/", "#/devices"]) {
      expect(parseRoute(hash)).toEqual({ kind: "devices" });
    }
  });

  it("round-trips URL-encoded device ids", () => {
    const id = "hci0:AA:BB:CC:DD:EE:FF";
    const hash = formatRoute({ kind: "device", id });
    expect(hash).toBe("#/devices/hci0%3AAA%3ABB%3ACC%3ADD%3AEE%3AFF");
    expect(parseRoute(hash)).toEqual({ kind: "device", id });
    expect(parseRoute("#/devices/hci0%3AAA")).toEqual({ kind: "device", id: "hci0:AA" });
  });

  it("rejects malformed routes", () => {
    for (const hash of [
      "#/foo",
      "#/devices/",
      "#/devices/a/b",
      "#/devices/%E0%A4%A",
      "#/devices/%",
    ]) {
      expect(parseRoute(hash)).toEqual({ kind: "invalid" });
    }
  });
});

describe("applyRoute", () => {
  it("waits for the first snapshot before validating a device route", () => {
    const store = createStore(initialState(), { fetchGatt: vi.fn() });
    expect(applyRoute(store, { kind: "device", id: "hci0:A" })).toEqual({
      redirect: null,
      toast: null,
    });
    expect(applyRoute(store, { kind: "invalid" })).toEqual({ redirect: null, toast: null });
    expect(store.getState().tabs).toEqual({});
  });

  it("opens and focuses an existing device tab after the snapshot", () => {
    const store = createStore(initialState(), { fetchGatt: vi.fn() });
    store.dispatch(snapshot([device("hci0:A")]));
    const result = applyRoute(store, { kind: "device", id: "hci0:A" });
    expect(result).toEqual({ redirect: null, toast: null });
    expect("hci0:A" in store.getState().tabs).toBe(true);
    expect(store.getState().activeTab).toBe("hci0:A");

    applyRoute(store, { kind: "devices" });
    expect(store.getState().activeTab).toBeNull();
    expect("hci0:A" in store.getState().tabs).toBe(true);
  });

  it("redirects invalid and unknown-device routes to the list with a toast", () => {
    const store = createStore(initialState(), { fetchGatt: vi.fn() });
    store.dispatch(snapshot([device("hci0:A")]));

    const unknown = applyRoute(store, { kind: "device", id: "hci0:NOPE" });
    expect(unknown.redirect).toBe("#/devices");
    expect(unknown.toast?.kind).toBe("error");
    expect(unknown.toast?.message).toContain("hci0:NOPE");
    expect(store.getState().activeTab).toBeNull();

    const invalid = applyRoute(store, { kind: "invalid" });
    expect(invalid.redirect).toBe("#/devices");
    expect(invalid.toast?.kind).toBe("error");
  });
});
