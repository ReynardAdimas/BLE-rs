import { describe, expect, it } from "vitest";
import {
  asciiToBytes,
  bytesToHex,
  encodeWrite,
  parseHex,
  textToBytes,
  writePreview,
} from "./hex";

const arr = (bytes: Uint8Array) => Array.from(bytes);

describe("parseHex", () => {
  it("parses common hex shapes", () => {
    expect(arr(parseHex("01 02 AB"))).toEqual([1, 2, 0xab]);
    expect(arr(parseHex("0x01, 0x02, 0xab"))).toEqual([1, 2, 0xab]);
    expect(arr(parseHex("0102AB"))).toEqual([1, 2, 0xab]);
    expect(arr(parseHex("0x1 0x2"))).toEqual([1, 2]);
    expect(arr(parseHex(""))).toEqual([]);
  });

  it("parses every separator and prefix", () => {
    expect(arr(parseHex("01 02\nAB\tCD,EF:12-34"))).toEqual([1, 2, 0xab, 0xcd, 0xef, 0x12, 0x34]);
    expect(arr(parseHex("01,02:AB-CD"))).toEqual([1, 2, 0xab, 0xcd]);
    expect(arr(parseHex("  01  "))).toEqual([1]);
    expect(arr(parseHex("0X0a"))).toEqual([10]);
    expect(arr(parseHex("ff"))).toEqual([255]);
    expect(arr(parseHex("0xF"))).toEqual([15]);
    expect(arr(parseHex("0x1234"))).toEqual([0x12, 0x34]);
    expect(arr(parseHex("0x1 2 0x03"))).toEqual([1, 2, 3]);
  });

  it("treats empty input and only separators as zero bytes", () => {
    expect(arr(parseHex(""))).toEqual([]);
    expect(arr(parseHex("   "))).toEqual([]);
    expect(arr(parseHex(" , : - "))).toEqual([]);
  });

  it("rejects bad hex", () => {
    for (const bad of ["0G", "0x", "ABC", "hello", "123", "0x123", "0x 01", "0x12 0xGG", "01 0x-02"]) {
      expect(() => parseHex(bad)).toThrow();
    }
  });

  it("error messages name the offending token", () => {
    expect(() => parseHex("01 ZZ")).toThrow(/ZZ/);
    expect(() => parseHex("ABC")).toThrow(/ABC/);
    expect(() => parseHex("ABC")).toThrow(/odd/);
  });
});

describe("asciiToBytes", () => {
  it("maps printable ASCII one byte per character", () => {
    expect(arr(asciiToBytes("Hello, world!"))).toEqual(Array.from("Hello, world!").map((c) => c.charCodeAt(0)));
    expect(arr(asciiToBytes(""))).toEqual([]);
    expect(arr(asciiToBytes(" ~"))).toEqual([0x20, 0x7e]);
  });

  it("rejects characters outside 0x20-0x7E", () => {
    expect(() => asciiToBytes("\n")).toThrow();
    expect(() => asciiToBytes("\t")).toThrow();
    expect(() => asciiToBytes("\x1f")).toThrow();
    expect(() => asciiToBytes("\x7f")).toThrow();
    expect(() => asciiToBytes("é")).toThrow();
    expect(() => asciiToBytes("😀")).toThrow();
  });
});

describe("textToBytes", () => {
  it("encodes UTF-8 including multi-byte emoji", () => {
    expect(arr(textToBytes("A"))).toEqual([0x41]);
    expect(arr(textToBytes("é"))).toEqual([0xc3, 0xa9]);
    expect(arr(textToBytes("😀"))).toEqual([0xf0, 0x9f, 0x98, 0x80]);
    expect(arr(textToBytes(""))).toEqual([]);
  });

  it("replaces lone surrogates with U+FFFD", () => {
    expect(arr(textToBytes("\ud800"))).toEqual([0xef, 0xbf, 0xbd]);
  });
});

describe("bytesToHex / preview", () => {
  it("formats uppercase compact hex", () => {
    expect(bytesToHex(Uint8Array.from([0, 10, 255]))).toBe("000AFF");
    expect(bytesToHex(new Uint8Array())).toBe("");
    expect(bytesToHex(Uint8Array.from([0xde, 0xad, 0xbe, 0xef]))).toBe("DEADBEEF");
  });

  it("round-trips every byte", () => {
    const all = Uint8Array.from({ length: 256 }, (_, i) => i);
    expect(arr(parseHex(bytesToHex(all)))).toEqual(Array.from(all));
  });

  it("previews hex and byte count per mode", () => {
    expect(writePreview("hex", "01 0x0a")).toEqual({ hex: "010A", byteCount: 2 });
    expect(writePreview("ascii", "AB")).toEqual({ hex: "4142", byteCount: 2 });
    expect(writePreview("text", "😀")).toEqual({ hex: "F09F9880", byteCount: 4 });
    expect(writePreview("hex", "")).toEqual({ hex: "", byteCount: 0 });
    expect(writePreview("ascii", "")).toEqual({ hex: "", byteCount: 0 });
    expect(writePreview("text", "")).toEqual({ hex: "", byteCount: 0 });
  });

  it("encodeWrite dispatches on mode", () => {
    expect(bytesToHex(encodeWrite("hex", "ff"))).toBe("FF");
    expect(bytesToHex(encodeWrite("ascii", "A"))).toBe("41");
    expect(bytesToHex(encodeWrite("text", "é"))).toBe("C3A9");
  });
});
