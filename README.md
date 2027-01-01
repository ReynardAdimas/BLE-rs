# WebBLE

A web-based Bluetooth LE explorer (nRF Connect style) for Linux, backed by BlueZ.
A small Rust server exposes the local Bluetooth adapter over HTTP + SSE, and a
browser UI connects to it.

## Features

- Adapter status and power toggle
- BLE scanning (LE transport, duplicate data) with live device list
- Device details: RSSI, address, UUIDs, manufacturer/service data, pairing/bonding state
- Connect, disconnect, and pair devices
- GATT explorer: services, characteristics, descriptors with UUID names
- Read / write characteristics and descriptors (write with or without response)
- Enable/disable notifications and indications with live value updates
- Real-time updates over Server-Sent Events (SSE) with automatic resync
- Friendly error messages mapped from BlueZ D-Bus errors

## Requirements

- Linux with BlueZ (`bluetoothd`) running on the system D-Bus
- Rust (edition 2021)
- Node.js + npm (only to build the frontend)

## Build & Run

```sh
cd frontend && npm install && npm run build   # outputs frontend/dist
cargo run --release                            # serves http://127.0.0.1:3000
```

Environment variables:

| Variable              | Default          | Description                                                   |
| --------------------- | ---------------- | ------------------------------------------------------------- |
| `WEBBLE_ADDR`         | `127.0.0.1:3000` | Address to listen on                                          |
| `WEBBLE_ALLOW_REMOTE` | unset            | Set to `1` to allow binding beyond loopback (unauthenticated) |
| `WEBBLE_STATIC_DIR`   | `frontend/dist`  | Directory with the built frontend                             |

Without a frontend build, the server still runs and the JSON API is available
under `/api`.

## API overview

| Method | Path                                                | Description                                 |
| ------ | --------------------------------------------------- | ------------------------------------------- |
| GET    | `/api/state`                                        | Current adapter and devices snapshot        |
| GET    | `/api/events`                                       | SSE stream of state changes and GATT values |
| POST   | `/api/adapter/power`                                | Power the adapter on/off                    |
| POST   | `/api/scan/start`, `/api/scan/stop`                 | Start / stop BLE scanning                   |
| POST   | `/api/devices/{id}/connect`, `/disconnect`, `/pair` | Device operations                           |
| GET    | `/api/devices/{id}/gatt`                            | GATT tree for a connected device            |
| POST   | `/api/gatt/read`, `/write`, `/notify`               | GATT operations                             |

Device ids look like `hci0:AA:BB:CC:DD:EE:FF`.

## Development milestones

- [x] **M0 — Backend core**: BlueZ D-Bus integration, in-memory state mirror,
      SSE event stream, REST API, GATT tree builder, error mapping, unit tests
- [x] **M1 — Frontend SPA**: Vite + TypeScript UI — device list, device detail,
      GATT tree, read/write/notify, live value log
- [ ] **M2 — Backend hardening**: BlueZ pairing agent, multi-adapter support,
      forget/trust device, integration tests for the GATT tree

## M2 implementation checklist

Detailed plan: `plan.md`.

- [x] 0. Design decisions confirmed
- [x] 1. Internal adapter registry and lowest `hciN` selection
- [x] 2. Adapter failover wired into the event loop
- [x] 3. Pairing agent registration and shutdown lifecycle
- [ ] 4. User pairing window and agent request policy
- [ ] 5. `POST /api/devices/{id}/trust`
- [ ] 6. `POST /api/devices/{id}/forget`
- [ ] 7. GATT tree integration tests through the API router
- [ ] 8. Documentation updated (`README.md`, `backend.md`)
- [ ] 9. Final checks (`cargo fmt`, `cargo clippy`, `cargo test`)

## License

MIT
