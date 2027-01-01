import { describe, expect, it } from "vitest";
import {
  deviceName,
  filterDevices,
  formatTimestamp,
  hexToAscii,
  rssiBars,
  sortDevices,
} from "./format";

describe("deviceName", () => {
  it("falls back name -> alias -> address", () => {
    expect(deviceName({ name: "Sensor", alias: "S", address: "AA:BB" })).toBe("Sensor");
    expect(deviceName({ name: null, alias: "S", address: "AA:BB" })).toBe("S");
    expect(deviceName({ alias: null, address: "AA:BB" })).toBe("AA:BB");
  });
});

describe("hexToAscii", () => {
  it("renders printable bytes and replaces others with ·", () => {
    expect(hexToAscii("48656C6C6F")).toBe("Hello");
    expect(hexToAscii("00FF7E20")).toBe("··~ ");
    expect(hexToAscii("")).toBe("");
  });
});

describe("formatTimestamp", () => {
  it("formats local HH:MM:SS.mmm with padding", () => {
    expect(formatTimestamp(new Date(2024, 0, 2, 3, 4, 5, 7).getTime())).toBe("03:04:05.007");
    expect(formatTimestamp(new Date(2024, 0, 2, 23, 59, 58, 999).getTime())).toBe("23:59:58.999");
  });
});

describe("sortDevices", () => {
  it("sorts by name case-insensitive, RSSI desc (null last), then address", () => {
    const list = [
      { address: "AA:02", name: "beta", rssi: -70 },
      { address: "AA:01", name: "Alpha", rssi: -60 },
      { address: "AA:03", name: "alpha", rssi: -50 },
      { address: "AA:00", name: "alpha", rssi: null },
      { address: "AA:04", name: null, alias: "Zed", rssi: -10 },
    ];
    expect(sortDevices(list).map((d) => d.address)).toEqual([
      "AA:03",
      "AA:01",
      "AA:00",
      "AA:02",
      "AA:04",
    ]);
  });

  it("uses alias/address as name fallback and tie-breaks address", () => {
    const list = [
      { address: "CC", name: null, alias: "Same", rssi: -40 },
      { address: "BB", name: "Same", alias: null, rssi: -40 },
      { address: "AA", name: null, alias: null, rssi: -40 },
    ];
    expect(sortDevices(list).map((d) => d.address)).toEqual(["AA", "BB", "CC"]);
  });

  it("does not mutate input", () => {
    const list = [
      { address: "B", name: "b" },
      { address: "A", name: "a" },
    ];
    sortDevices(list);
    expect(list.map((d) => d.address)).toEqual(["B", "A"]);
  });
});

describe("filterDevices", () => {
  const list = [
    { address: "AA:BB:CC", name: "Temperature", alias: "Temp" },
    { address: "DD:EE:FF", name: null, alias: "Heart Rate" },
    { address: "11:22:33", name: null, alias: null },
  ];

  it("matches name, alias, address case-insensitively", () => {
    expect(filterDevices(list, "temp").map((d) => d.address)).toEqual(["AA:BB:CC"]);
    expect(filterDevices(list, "heart").map((d) => d.address)).toEqual(["DD:EE:FF"]);
    expect(filterDevices(list, "11:22").map((d) => d.address)).toEqual(["11:22:33"]);
  });

  it("trims query and empty query returns all", () => {
    expect(filterDevices(list, "  TEMP  ").map((d) => d.address)).toEqual(["AA:BB:CC"]);
    expect(filterDevices(list, "").length).toBe(3);
    expect(filterDevices(list, "   ").length).toBe(3);
  });

  it("returns empty when nothing matches", () => {
    expect(filterDevices(list, "nope")).toEqual([]);
  });
});

describe("rssiBars", () => {
  it("maps dBm to 1-4 bars", () => {
    expect(rssiBars(-40)).toBe(4);
    expect(rssiBars(-55)).toBe(4);
    expect(rssiBars(-56)).toBe(3);
    expect(rssiBars(-67)).toBe(3);
    expect(rssiBars(-68)).toBe(2);
    expect(rssiBars(-78)).toBe(2);
    expect(rssiBars(-79)).toBe(1);
    expect(rssiBars(-100)).toBe(1);
  });
});
