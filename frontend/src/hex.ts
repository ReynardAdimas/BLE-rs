export type WriteMode = "hex" | "ascii" | "text";

/** Mirror of backend `parse_hex` (src/hexutil.rs). */
export function parseHex(input: string): Uint8Array {
  const out: number[] = [];
  for (const raw of input.split(/[\s,:-]/)) {
    const token = raw.trim();
    if (token === "") continue;
    const digits = token.startsWith("0x")
      ? token.slice(2)
      : token.startsWith("0X")
        ? token.slice(2)
        : token;
    if (digits === "") {
      throw new Error(`“${token}” is not a valid hex byte`);
    }
    if (!/^[0-9A-Fa-f]+$/.test(digits)) {
      throw new Error(`“${token}” contains characters that are not hex digits`);
    }
    if (digits.length === 1) {
      out.push(parseInt(digits, 16));
    } else if (digits.length % 2 === 0) {
      for (let i = 0; i < digits.length; i += 2) {
        out.push(parseInt(digits.slice(i, i + 2), 16));
      }
    } else {
      throw new Error(
        `“${token}” has an odd number of hex digits (use pairs like “0A” or single digits like “0xA”)`,
      );
    }
  }
  return Uint8Array.from(out);
}

/** Printable ASCII only (0x20–0x7E), one char per byte. */
export function asciiToBytes(input: string): Uint8Array {
  const out = new Uint8Array(input.length);
  for (let i = 0; i < input.length; i++) {
    const code = input.charCodeAt(i);
    if (code < 0x20 || code > 0x7e) {
      const hex = code.toString(16).toUpperCase().padStart(4, "0");
      throw new Error(`Character U+${hex} is outside printable ASCII (0x20–0x7E)`);
    }
    out[i] = code;
  }
  return out;
}

export function textToBytes(input: string): Uint8Array {
  return new TextEncoder().encode(input);
}

export function bytesToHex(bytes: Uint8Array): string {
  let s = "";
  for (const b of bytes) {
    s += b.toString(16).toUpperCase().padStart(2, "0");
  }
  return s;
}

export function encodeWrite(mode: WriteMode, input: string): Uint8Array {
  switch (mode) {
    case "hex":
      return parseHex(input);
    case "ascii":
      return asciiToBytes(input);
    case "text":
      return textToBytes(input);
  }
}

export function writePreview(mode: WriteMode, input: string): { hex: string; byteCount: number } {
  const bytes = encodeWrite(mode, input);
  return { hex: bytesToHex(bytes), byteCount: bytes.length };
}
