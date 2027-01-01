// Standalone mock of the WebBLE backend API + SSE for frontend testing without
// a Bluetooth adapter. Run: npm run mock (listens on 127.0.0.1:3000).
import http from "node:http";

const HOST = process.env.HOST || "127.0.0.1";
const PORT = Number(process.env.PORT || 3000);
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

class HttpError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

const adapter = {
  id: "hci0",
  path: "/org/bluez/hci0",
  address: "4C:50:DD:9B:61:6D",
  addressType: "public",
  name: "mock0",
  alias: "mock0",
  powered: true,
  discovering: false,
  discoverable: false,
  pairable: true,
};

const devices = new Map();
const gattTrees = new Map();
const notifyTimers = new Map();
const sseClients = new Set();
let tickCounter = 0;

function toHex(bytes) {
  let out = "";
  for (const byte of bytes) out += byte.toString(16).toUpperCase().padStart(2, "0");
  return out;
}

function makeDevice(address, overrides = {}) {
  const basePath = `/org/bluez/hci0/dev_${address.replaceAll(":", "_")}`;
  return {
    id: `hci0:${address}`,
    path: basePath,
    adapter: "hci0",
    address,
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
    uuidNames: {},
    manufacturerData: [],
    serviceData: [],
    class: null,
    icon: null,
    modalias: null,
    lastSeen: Date.now(),
    ...overrides,
  };
}

function buildTree(device) {
  const base = device.path;
  const batterySvc = `${base}/service0010`;
  const batteryChar = `${batterySvc}/char0011`;
  const batteryCcc = `${batteryChar}/desc0012`;
  const mockSvc = `${base}/service0020`;
  const ledChar = `${mockSvc}/char0021`;
  const commandChar = `${mockSvc}/char0023`;
  const streamChar = `${mockSvc}/char0025`;
  const streamCcc = `${streamChar}/desc0026`;

  const services = [
    {
      path: batterySvc,
      uuid: "0000180f-0000-1000-8000-00805f9b34fb",
      name: "Battery Service",
      primary: true,
      handle: 0x0010,
      characteristics: [
        {
          path: batteryChar,
          uuid: "00002a19-0000-1000-8000-00805f9b34fb",
          name: "Battery Level",
          flags: ["read", "notify"],
          handle: 0x0011,
          valueHex: "64",
          notifying: false,
          writeType: null,
          descriptors: [
            {
              path: batteryCcc,
              uuid: "00002902-0000-1000-8000-00805f9b34fb",
              name: "CCC",
              flags: ["read", "write"],
              handle: 0x0012,
              valueHex: "0000",
            },
          ],
        },
      ],
    },
    {
      path: mockSvc,
      uuid: "12345678-1234-5678-1234-56789abcdef0",
      name: "WebBLE Mock Control",
      primary: true,
      handle: 0x0020,
      characteristics: [
        {
          path: ledChar,
          uuid: "12345678-1234-5678-1234-56789abcdef1",
          name: "LED Control",
          flags: ["read", "write"],
          handle: 0x0021,
          valueHex: "00",
          notifying: false,
          writeType: null,
          descriptors: [],
        },
        {
          path: commandChar,
          uuid: "12345678-1234-5678-1234-56789abcdef2",
          name: "Command (no response)",
          flags: ["write-without-response"],
          handle: 0x0023,
          valueHex: null,
          notifying: false,
          writeType: null,
          descriptors: [],
        },
        {
          path: streamChar,
          uuid: "12345678-1234-5678-1234-56789abcdef3",
          name: "Data Stream",
          flags: ["read", "write", "write-without-response", "notify", "indicate"],
          handle: 0x0025,
          valueHex: "48656C6C6F",
          notifying: false,
          writeType: null,
          descriptors: [
            {
              path: streamCcc,
              uuid: "00002902-0000-1000-8000-00805f9b34fb",
              name: "CCC",
              flags: ["read", "write"],
              handle: 0x0026,
              valueHex: "0000",
            },
          ],
        },
      ],
    },
  ];
  gattTrees.set(device.id, services);
}

function addDevice(address, overrides) {
  const device = makeDevice(address, overrides);
  devices.set(device.id, device);
  buildTree(device);
  return device;
}

addDevice("AA:BB:CC:DD:EE:01", {
  name: "Mock Sensor",
  alias: "Mock Sensor",
  rssi: -52,
  txPower: 4,
  uuids: [
    "0000180f-0000-1000-8000-00805f9b34fb",
    "12345678-1234-5678-1234-56789abcdef0",
  ],
  manufacturerData: [{ companyId: 0x004c, data: "010203" }],
  serviceData: [{ uuid: "0000180f-0000-1000-8000-00805f9b34fb", data: "64" }],
  modalias: "usb:v1D6Bp0246d0532",
});

addDevice("AA:BB:CC:DD:EE:02", {
  name: "Mock Button",
  alias: "Mock Button",
  rssi: null,
  paired: true,
  bonded: true,
  uuids: ["0000180f-0000-1000-8000-00805f9b34fb"],
  class: 0x002580,
  icon: "input-mouse",
});

addDevice("AA:BB:CC:DD:EE:03", {
  name: "Very Long Mock Device Name That Should Truncate Nicely On Narrow Screens",
  alias: "Very Long Mock Device Name That Should Truncate Nicely On Narrow Screens",
  rssi: -79,
  manufacturerData: [{ companyId: 0x0059, data: "AABBCC" }],
});

function stateEvent() {
  return { type: "state", adapter: { ...adapter }, devices: [...devices.values()] };
}

function broadcast(event) {
  const frame = `data: ${JSON.stringify(event)}\n\n`;
  for (const client of sseClients) {
    try {
      client.write(frame);
    } catch {
      sseClients.delete(client);
    }
  }
}

function sendJson(res, status, body) {
  if (res.writableEnded) return;
  res.writeHead(status, { "Content-Type": "application/json", "Cache-Control": "no-store" });
  res.end(JSON.stringify(body));
}

async function readJson(req) {
  let data = "";
  for await (const chunk of req) data += chunk;
  if (!data) throw new HttpError(400, "Invalid request: missing JSON body");
  try {
    return JSON.parse(data);
  } catch (err) {
    throw new HttpError(400, `Invalid request: ${err.message}`);
  }
}

function findNodeByPath(path) {
  for (const [deviceId, services] of gattTrees) {
    for (const service of services) {
      for (const characteristic of service.characteristics) {
        if (characteristic.path === path) {
          return { deviceId, kind: "characteristic", node: characteristic, characteristic };
        }
        for (const descriptor of characteristic.descriptors) {
          if (descriptor.path === path) {
            return { deviceId, kind: "descriptor", node: descriptor, characteristic };
          }
        }
      }
    }
  }
  return null;
}

function findNode(deviceId, path) {
  const found = findNodeByPath(path);
  return found && found.deviceId === deviceId ? found : null;
}

function parseHexInput(input) {
  if (typeof input !== "string") throw new HttpError(400, "Invalid request: valueHex must be a string");
  const tokens = input.split(/[\s,:-]+/).filter((token) => token !== "");
  let hex = "";
  for (const rawToken of tokens) {
    const token = rawToken.trim();
    const digits =
      token.startsWith("0x") || token.startsWith("0X") ? token.slice(2) : token;
    if (digits === "") throw new HttpError(400, `“${token}” is not a valid hex byte`);
    if (!/^[0-9A-Fa-f]+$/.test(digits)) {
      throw new HttpError(400, `“${token}” contains characters that are not hex digits`);
    }
    if (digits.length === 1) hex += `0${digits}`;
    else if (digits.length % 2 === 0) hex += digits;
    else {
      throw new HttpError(
        400,
        `“${token}” has an odd number of hex digits (use pairs like “0A” or single digits like “0xA”)`,
      );
    }
  }
  return hex.toUpperCase();
}

function stopNotifyTimer(deviceId, path) {
  const key = `${deviceId}|${path}`;
  const timer = notifyTimers.get(key);
  if (timer) {
    clearInterval(timer);
    notifyTimers.delete(key);
  }
}

function startNotifyTimer(deviceId, path) {
  stopNotifyTimer(deviceId, path);
  const timer = setInterval(() => {
    const device = devices.get(deviceId);
    const found = findNode(deviceId, path);
    if (!device?.connected || !found || !found.node.notifying) {
      stopNotifyTimer(deviceId, path);
      return;
    }
    tickCounter++;
    const value = toHex(new TextEncoder().encode(`Tick ${tickCounter}`));
    found.node.valueHex = value;
    broadcast({ type: "gatt_value", deviceId, path, value, timestamp: Date.now() });
  }, 1000);
  timer.unref?.();
  notifyTimers.set(`${deviceId}|${path}`, timer);
}

function stopDeviceNotifies(deviceId) {
  for (const key of [...notifyTimers.keys()]) {
    if (key.startsWith(`${deviceId}|`)) {
      const [, path] = key.split("|");
      stopNotifyTimer(deviceId, path);
    }
  }
  for (const found of gattTrees.get(deviceId) ?? []) {
    for (const characteristic of found.characteristics) {
      characteristic.notifying = false;
    }
  }
}

async function handle(req, res) {
  const url = new URL(req.url ?? "/", `http://${req.headers.host ?? "localhost"}`);
  const path = url.pathname;

  if (req.method === "GET" && path === "/api/state") {
    sendJson(res, 200, stateEvent());
    return;
  }

  if (req.method === "GET" && path === "/api/events") {
    res.writeHead(200, {
      "Content-Type": "text/event-stream",
      "Cache-Control": "no-cache",
      Connection: "keep-alive",
      "X-Accel-Buffering": "no",
    });
    res.write(`data: ${JSON.stringify(stateEvent())}\n\n`);
    sseClients.add(res);
    const keepAlive = setInterval(() => {
      try {
        res.write("data: keepalive\n\n");
      } catch {
        clearInterval(keepAlive);
        sseClients.delete(res);
      }
    }, 15000);
    keepAlive.unref?.();
    req.on("close", () => {
      clearInterval(keepAlive);
      sseClients.delete(res);
    });
    return;
  }

  if (req.method === "POST" && path === "/api/adapter/power") {
    const body = await readJson(req);
    if (typeof body.powered !== "boolean") {
      throw new HttpError(400, "Invalid request: powered must be a boolean");
    }
    await delay(200);
    adapter.powered = body.powered;
    if (!adapter.powered) adapter.discovering = false;
    const disconnected = [];
    if (!adapter.powered) {
      for (const device of devices.values()) {
        if (device.connected) {
          stopDeviceNotifies(device.id);
          device.connected = false;
          device.servicesResolved = false;
          disconnected.push(device);
        }
      }
    }
    sendJson(res, 200, { ok: true, powered: adapter.powered });
    setTimeout(() => {
      broadcast({ type: "adapter", adapter: { ...adapter } });
      for (const device of disconnected) broadcast({ type: "device", device });
    }, 50);
    return;
  }

  if (req.method === "POST" && path === "/api/scan/start") {
    if (!adapter.powered) {
      throw new HttpError(
        409,
        "Bluetooth adapter is not ready. Is the adapter powered on?",
      );
    }
    if (adapter.discovering) throw new HttpError(409, "Operation already in progress");
    await delay(100);
    adapter.discovering = true;
    sendJson(res, 200, { ok: true });
    setTimeout(() => broadcast({ type: "adapter", adapter: { ...adapter } }), 50);
    setTimeout(() => {
      if (!adapter.discovering || devices.has("hci0:AA:BB:CC:DD:EE:04")) return;
      const beacon = addDevice("AA:BB:CC:DD:EE:04", {
        name: "Mock Beacon",
        alias: "Mock Beacon",
        rssi: -88,
        txPower: 2,
        manufacturerData: [{ companyId: 0x004c, data: "0215" }],
      });
      broadcast({ type: "device", device: beacon });
    }, 1500);
    return;
  }

  if (req.method === "POST" && path === "/api/scan/stop") {
    if (!adapter.powered) {
      throw new HttpError(
        409,
        "Bluetooth adapter is not ready. Is the adapter powered on?",
      );
    }
    if (!adapter.discovering) throw new HttpError(409, "No discovery in progress");
    await delay(100);
    adapter.discovering = false;
    sendJson(res, 200, { ok: true });
    setTimeout(() => broadcast({ type: "adapter", adapter: { ...adapter } }), 50);
    return;
  }

  const deviceMatch = path.match(/^\/api\/devices\/([^/]+)\/(connect|disconnect|pair|gatt)$/);
  if (deviceMatch) {
    let id;
    try {
      id = decodeURIComponent(deviceMatch[1]);
    } catch {
      throw new HttpError(400, "Invalid device id");
    }
    const device = devices.get(id);
    if (!device) throw new HttpError(404, `Unknown device: ${id}`);
    const action = deviceMatch[2];

    if (req.method === "GET" && action === "gatt") {
      if (!device.connected) throw new HttpError(409, "Device is not connected");
      await delay(150);
      sendJson(res, 200, { services: gattTrees.get(device.id) ?? [] });
      return;
    }

    if (req.method === "POST" && action === "connect") {
      if (device.connected) throw new HttpError(409, "Already connected");
      await delay(300);
      device.connected = true;
      device.servicesResolved = true;
      device.lastSeen = Date.now();
      sendJson(res, 200, { ok: true });
      setTimeout(() => broadcast({ type: "device", device }), 50);
      return;
    }

    if (req.method === "POST" && action === "disconnect") {
      if (!device.connected) throw new HttpError(409, "Device is not connected");
      await delay(200);
      stopDeviceNotifies(device.id);
      device.connected = false;
      device.servicesResolved = false;
      sendJson(res, 200, { ok: true });
      setTimeout(() => broadcast({ type: "device", device }), 50);
      return;
    }

    if (req.method === "POST" && action === "pair") {
      if (device.paired) throw new HttpError(409, "Already exists");
      await delay(300);
      device.paired = true;
      device.bonded = true;
      sendJson(res, 200, { ok: true });
      setTimeout(() => broadcast({ type: "device", device }), 50);
      return;
    }
  }

  if (req.method === "POST" && path === "/api/gatt/read") {
    const body = await readJson(req);
    const found = findNodeByPath(String(body.path ?? ""));
    if (!found) {
      throw new HttpError(
        404,
        "The Bluetooth object no longer exists. Reconnect the device and try again.",
      );
    }
    const device = devices.get(found.deviceId);
    if (!device?.connected) throw new HttpError(409, "Device is not connected");
    await delay(180);
    const valueHex = found.node.valueHex ?? "";
    sendJson(res, 200, { valueHex, timestamp: Date.now() });
    return;
  }

  if (req.method === "POST" && path === "/api/gatt/write") {
    const body = await readJson(req);
    const found = findNodeByPath(String(body.path ?? ""));
    if (!found) {
      throw new HttpError(
        404,
        "The Bluetooth object no longer exists. Reconnect the device and try again.",
      );
    }
    const device = devices.get(found.deviceId);
    if (!device?.connected) throw new HttpError(409, "Device is not connected");
    const valueHex = parseHexInput(body.valueHex);
    const byteCount = valueHex.length / 2;
    await delay(180);
    found.node.valueHex = valueHex;
    sendJson(res, 200, { ok: true, byteCount });
    setTimeout(() => {
      broadcast({
        type: "gatt_value",
        deviceId: found.deviceId,
        path: body.path,
        value: valueHex,
        timestamp: Date.now(),
      });
    }, 50);
    return;
  }

  if (req.method === "POST" && path === "/api/gatt/notify") {
    const body = await readJson(req);
    const found = findNodeByPath(String(body.path ?? ""));
    if (!found) {
      throw new HttpError(
        404,
        "The Bluetooth object no longer exists. Reconnect the device and try again.",
      );
    }
    if (found.kind !== "characteristic") {
      throw new HttpError(400, "Operation not supported");
    }
    const device = devices.get(found.deviceId);
    if (!device?.connected) throw new HttpError(409, "Device is not connected");
    const enable = body.enable === true;
    await delay(150);
    found.node.notifying = enable;
    if (enable) startNotifyTimer(found.deviceId, found.node.path);
    else stopNotifyTimer(found.deviceId, found.node.path);
    sendJson(res, 200, { ok: true, notifying: enable });
    setTimeout(() => {
      broadcast({
        type: "gatt_props",
        deviceId: found.deviceId,
        path: found.node.path,
        notifying: enable,
      });
    }, 150);
    return;
  }

  throw new HttpError(404, "Not found");
}

const server = http.createServer((req, res) => {
  handle(req, res).catch((err) => {
    const status = err instanceof HttpError ? err.status : 500;
    const message = err instanceof Error ? err.message : "Internal error";
    if (!res.headersSent) sendJson(res, status, { error: message });
    else if (!res.writableEnded) res.end();
  });
});

server.on("error", (err) => {
  if (err.code === "EADDRINUSE") {
    console.error(
      `[mock] Port ${PORT} is already in use. Stop cargo run or another server first.`,
    );
  } else {
    console.error("[mock] Server error:", err);
  }
  process.exit(1);
});

server.listen(PORT, HOST, () => {
  console.log(`[mock] WebBLE mock API listening on http://${HOST}:${PORT}`);
  console.log("[mock] Start Vite (npm run dev) and open http://localhost:5173/");
});
