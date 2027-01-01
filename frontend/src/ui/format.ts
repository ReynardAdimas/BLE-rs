export interface DeviceLike {
  address: string;
  name?: string | null;
  alias?: string | null;
  rssi?: number | null;
}

export function deviceName(device: Pick<DeviceLike, "name" | "alias" | "address">): string {
  return device.name || device.alias || device.address;
}

/** Uppercase hex bytes to printable ASCII; non-printable bytes become `·`. */
export function hexToAscii(hex: string): string {
  const clean = hex.replace(/\s+/g, "");
  let s = "";
  for (let i = 0; i < clean.length; i += 2) {
    const byte = parseInt(clean.slice(i, i + 2), 16);
    s += byte >= 0x20 && byte <= 0x7e ? String.fromCharCode(byte) : "·";
  }
  return s;
}

/** Local `HH:MM:SS.mmm` from backend epoch milliseconds. */
export function formatTimestamp(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number, w = 2) => String(n).padStart(w, "0");
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
}

/** Signal bar count (1–4) for an RSSI value in dBm. */
export function rssiBars(rssi: number): number {
  if (rssi >= -55) return 4;
  if (rssi >= -67) return 3;
  if (rssi >= -78) return 2;
  return 1;
}

export function sortDevices<T extends DeviceLike>(devices: readonly T[]): T[] {
  return [...devices].sort((a, b) => {
    const an = deviceName(a).toLowerCase();
    const bn = deviceName(b).toLowerCase();
    if (an !== bn) return an < bn ? -1 : 1;

    const ar = a.rssi ?? null;
    const br = b.rssi ?? null;
    if (ar !== br) {
      if (ar === null) return 1;
      if (br === null) return -1;
      return br - ar;
    }

    if (a.address !== b.address) return a.address < b.address ? -1 : 1;
    return 0;
  });
}

export function filterDevices<T extends DeviceLike>(devices: readonly T[], query: string): T[] {
  const q = query.trim().toLowerCase();
  if (q === "") return [...devices];
  return devices.filter(
    (d) =>
      (d.name ?? "").toLowerCase().includes(q) ||
      (d.alias ?? "").toLowerCase().includes(q) ||
      d.address.toLowerCase().includes(q),
  );
}
