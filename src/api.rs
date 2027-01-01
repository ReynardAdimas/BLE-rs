use std::convert::Infallible;
use std::time::Duration;

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::{self, Stream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use tokio::sync::broadcast::error::RecvError;

use crate::bluez::{self, DeviceInfo, GattKind, ServiceInfo};
use crate::error::ApiError;
use crate::hexutil::{parse_hex, to_hex};
use crate::state::{now_ms, AppState, ServerEvent};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/state", get(get_state))
        .route("/events", get(events))
        .route("/adapter/power", post(set_power))
        .route("/scan/start", post(start_scan))
        .route("/scan/stop", post(stop_scan))
        .route("/devices/{id}/connect", post(connect_device))
        .route("/devices/{id}/disconnect", post(disconnect_device))
        .route("/devices/{id}/pair", post(pair_device))
        .route("/devices/{id}/gatt", get(get_gatt))
        .route("/gatt/read", post(read_gatt))
        .route("/gatt/write", post(write_gatt))
        .route("/gatt/notify", post(set_notify))
}

fn json_body<T>(body: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    match body {
        Ok(Json(value)) => Ok(value),
        Err(rejection) => Err(ApiError::bad_request(format!(
            "Invalid request: {}",
            rejection.body_text()
        ))),
    }
}

fn lookup_device(state: &AppState, id: &str) -> Result<DeviceInfo, ApiError> {
    let id = bluez::normalize_device_id(id)
        .ok_or_else(|| ApiError::bad_request("Invalid device id"))?;
    state
        .device(&id)
        .ok_or_else(|| ApiError::not_found(format!("Unknown device: {id}")))
}

// ---------------------------------------------------------------------------
// State & events
// ---------------------------------------------------------------------------

async fn get_state(State(state): State<AppState>) -> Json<JsonValue> {
    let event = state.state_event();
    match serde_json::to_value(event) {
        Ok(value) => Json(value),
        Err(_) => Json(json!({ "type": "state", "adapter": null, "devices": [] })),
    }
}

fn to_sse(event: &ServerEvent) -> Event {
    let data = serde_json::to_string(event).unwrap_or_else(|_| "{\"type\":\"error\"}".to_string());
    Event::default().data(data)
}

async fn events(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    // Subscribe before taking the snapshot so no event is missed in between.
    let rx = state.subscribe();
    let initial = state.state_event();

    let first = stream::once(async move { Ok::<Event, Infallible>(to_sse(&initial)) });
    let shutdown = state.shutdown_rx();
    let live = stream::unfold((rx, state, shutdown), |(mut rx, state, mut shutdown)| async move {
        loop {
            // Shutdown may already be set if this client connected right as it fired.
            if *shutdown.borrow() {
                return None;
            }
            let item = tokio::select! {
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        return None;
                    }
                    continue;
                }
                item = rx.recv() => item,
            };
            match item {
                Ok(event) => return Some((Ok::<Event, Infallible>(to_sse(&event)), (rx, state, shutdown))),
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!("SSE client lagged ({skipped} events); sending a full resync");
                    let event = state.state_event();
                    return Some((Ok(to_sse(&event)), (rx, state, shutdown)));
                }
                Err(RecvError::Closed) => return None,
            }
        }
    });

    Sse::new(first.chain(live)).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    )
}

// ---------------------------------------------------------------------------
// Adapter & scanning
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct PowerRequest {
    powered: bool,
}

async fn set_power(
    State(state): State<AppState>,
    body: Result<Json<PowerRequest>, JsonRejection>,
) -> Result<Json<JsonValue>, ApiError> {
    let req = json_body(body)?;
    bluez::set_power(&state, req.powered).await?;
    Ok(Json(json!({ "ok": true, "powered": req.powered })))
}

async fn start_scan(State(state): State<AppState>) -> Result<Json<JsonValue>, ApiError> {
    bluez::start_scan(&state).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn stop_scan(State(state): State<AppState>) -> Result<Json<JsonValue>, ApiError> {
    bluez::stop_scan(&state).await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Device operations
// ---------------------------------------------------------------------------

async fn connect_device(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<JsonValue>, ApiError> {
    bluez::connect_device(&state, &id).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn disconnect_device(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<JsonValue>, ApiError> {
    bluez::disconnect_device(&state, &id).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn pair_device(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<JsonValue>, ApiError> {
    bluez::pair_device(&state, &id).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(serde::Serialize)]
struct GattResponse {
    services: Vec<ServiceInfo>,
}

async fn get_gatt(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GattResponse>, ApiError> {
    let device = lookup_device(&state, &id)?;
    if !device.connected {
        return Err(ApiError::conflict("Device is not connected"));
    }
    let services = bluez::fetch_gatt_tree(&state.conn, &device.path).await?;
    Ok(Json(GattResponse { services }))
}

// ---------------------------------------------------------------------------
// GATT operations
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadRequest {
    path: String,
    kind: GattKind,
}

async fn read_gatt(
    State(state): State<AppState>,
    body: Result<Json<ReadRequest>, JsonRejection>,
) -> Result<Json<JsonValue>, ApiError> {
    let req = json_body(body)?;
    let bytes = bluez::read_gatt(&state, req.kind, &req.path).await?;
    Ok(Json(json!({ "valueHex": to_hex(&bytes), "timestamp": now_ms() })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WriteRequest {
    path: String,
    kind: GattKind,
    value_hex: String,
    #[serde(default)]
    write_type: Option<String>,
}

async fn write_gatt(
    State(state): State<AppState>,
    body: Result<Json<WriteRequest>, JsonRejection>,
) -> Result<Json<JsonValue>, ApiError> {
    let req = json_body(body)?;
    let bytes = parse_hex(&req.value_hex).map_err(ApiError::bad_request)?;
    let len = bytes.len();
    bluez::write_gatt(&state, req.kind, &req.path, bytes, req.write_type.as_deref()).await?;
    Ok(Json(json!({ "ok": true, "byteCount": len })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NotifyRequest {
    path: String,
    enable: bool,
}

async fn set_notify(
    State(state): State<AppState>,
    body: Result<Json<NotifyRequest>, JsonRejection>,
) -> Result<Json<JsonValue>, ApiError> {
    let req = json_body(body)?;
    bluez::set_notify(&state, &req.path, req.enable).await?;
    Ok(Json(json!({ "ok": true, "notifying": req.enable })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::time::timeout;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use futures_util::StreamExt;
    use serde_json::json;
    use tower::ServiceExt;

    const DEVICE_ID: &str = "hci0:AA:BB:CC:DD:EE:FF";
    const CHAR_PATH: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/service0010/char0011";
    const DESC_PATH: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/service0010/char0011/desc0012";

    async fn test_state() -> AppState {
        // An in-process p2p connection gives AppState a real zbus::Connection without a bus.
        let guid = zbus::Guid::generate();
        let (client_socket, server_socket) = zbus::connection::socket::Channel::pair();
        let client = zbus::connection::Builder::authenticated_socket(client_socket, guid.clone())
            .p2p()
            .build()
            .await
            .unwrap();
        let server = zbus::connection::Builder::authenticated_socket(server_socket, guid)
            .p2p()
            .build()
            .await
            .unwrap();
        tokio::spawn(async move {
            let _server = server;
            std::future::pending::<()>().await;
        });
        AppState::new(client)
    }

    fn adapter() -> bluez::AdapterInfo {
        bluez::AdapterInfo {
            id: "hci0".into(),
            path: "/org/bluez/hci0".into(),
            address: "00:11:22:33:44:55".into(),
            address_type: "public".into(),
            name: Some("host".into()),
            alias: Some("My Host".into()),
            powered: true,
            discovering: false,
            discoverable: false,
            pairable: true,
        }
    }

    fn device(id: &str, connected: bool) -> DeviceInfo {
        let (adapter, address) = id.split_once(':').unwrap();
        DeviceInfo {
            id: id.to_string(),
            path: format!("/org/bluez/{adapter}/dev_{}", address.replace(':', "_")),
            adapter: adapter.to_string(),
            address: address.to_string(),
            address_type: "public".into(),
            name: Some("Sensor".into()),
            alias: None,
            rssi: Some(-50),
            tx_power: None,
            connected,
            paired: false,
            bonded: false,
            trusted: false,
            blocked: false,
            services_resolved: false,
            legacy_pairing: false,
            uuids: Vec::new(),
            manufacturer_data: Vec::new(),
            service_data: Vec::new(),
            class: None,
            icon: None,
            modalias: None,
            last_seen: 1000,
        }
    }

    fn app(state: AppState) -> Router {
        Router::new().nest("/api", router()).with_state(state)
    }

    async fn send_raw(
        app: &Router,
        method: &str,
        uri: &str,
        content_type: Option<&str>,
        body: &str,
    ) -> (StatusCode, JsonValue) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(content_type) = content_type {
            builder = builder.header("content-type", content_type);
        }
        let req = builder.body(Body::from(body.to_string())).unwrap();
        let response = app.clone().oneshot(req).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let json = if bytes.is_empty() {
            JsonValue::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(JsonValue::Null)
        };
        (status, json)
    }

    async fn send(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<JsonValue>,
    ) -> (StatusCode, JsonValue) {
        match body {
            Some(body) => {
                send_raw(app, method, uri, Some("application/json"), &body.to_string()).await
            }
            None => send_raw(app, method, uri, None, "").await,
        }
    }

    #[tokio::test]
    async fn get_state_returns_an_empty_state_snapshot() {
        let app = app(test_state().await);
        let (status, body) = send(&app, "GET", "/api/state", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({ "type": "state", "adapter": null, "devices": [] }));
    }

    #[tokio::test]
    async fn get_state_includes_adapter_and_sorted_devices() {
        let state = test_state().await;
        {
            let mut snap = state.write_snapshot();
            snap.adapter = Some(adapter());
            for id in ["hci0:AA:00:00:00:00:03", "hci0:AA:00:00:00:00:01"] {
                snap.devices.insert(id.to_string(), device(id, false));
            }
        }
        let app = app(state);
        let (status, body) = send(&app, "GET", "/api/state", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["type"], "state");
        assert_eq!(body["adapter"]["id"], "hci0");
        let ids: Vec<&str> = body["devices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["hci0:AA:00:00:00:00:01", "hci0:AA:00:00:00:00:03"]);
    }

    #[tokio::test]
    async fn invalid_json_bodies_are_rejected_with_bad_request() {
        let app = app(test_state().await);
        let cases = [
            ("POST", "/api/adapter/power", "{not json"),
            ("POST", "/api/adapter/power", r#"{"powered":"yes"}"#),
            ("POST", "/api/adapter/power", "{}"),
            ("POST", "/api/gatt/read", r#"{"path":"/org/bluez/hci0/char0011"}"#),
            (
                "POST",
                "/api/gatt/write",
                r#"{"path":"/org/bluez/hci0/char0011","kind":"characteristic"}"#,
            ),
            ("POST", "/api/gatt/notify", r#"{"path":"/org/bluez/hci0/char0011"}"#),
        ];
        for (method, uri, raw) in cases {
            let (status, body) =
                send_raw(&app, method, uri, Some("application/json"), raw).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri} {raw}");
            let message = body["error"].as_str().unwrap();
            assert!(message.starts_with("Invalid request:"), "{message}");
        }

        // Valid JSON without the JSON content type is also a rejected body.
        let (status, body) = send_raw(&app, "POST", "/api/adapter/power", None, r#"{"powered":true}"#).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().starts_with("Invalid request:"));
    }

    #[tokio::test]
    async fn device_routes_validate_ids_and_lookup_devices() {
        let state = test_state().await;
        state
            .write_snapshot()
            .devices
            .insert(DEVICE_ID.to_string(), device(DEVICE_ID, false));
        let app = app(state);

        for action in ["connect", "disconnect", "pair"] {
            let (status, body) = send(&app, "POST", &format!("/api/devices/not-an-id/{action}"), None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{action}");
            assert_eq!(body["error"], "Invalid device id");

            let (status, body) = send(
                &app,
                "POST",
                &format!("/api/devices/hci0:11:22:33:44:55:66/{action}"),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{action}");
            assert_eq!(body["error"], "Unknown device: hci0:11:22:33:44:55:66");
        }

        let (status, body) = send(&app, "GET", "/api/devices/not-an-id/gatt", None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "Invalid device id");

        let (status, body) = send(
            &app,
            "GET",
            "/api/devices/hci0:11:22:33:44:55:66/gatt",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"], "Unknown device: hci0:11:22:33:44:55:66");

        // Lowercase address variants resolve to the canonical stored device.
        let (status, body) = send(
            &app,
            "GET",
            "/api/devices/hci0:aa:bb:cc:dd:ee:ff/gatt",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"], "Device is not connected");
    }

    #[tokio::test]
    async fn adapter_and_scan_routes_need_an_adapter() {
        let app = app(test_state().await);

        let (status, body) =
            send(&app, "POST", "/api/adapter/power", Some(json!({ "powered": true }))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"], "No Bluetooth adapter found");

        for uri in ["/api/scan/start", "/api/scan/stop"] {
            let (status, body) = send(&app, "POST", uri, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert_eq!(body["error"], "No Bluetooth adapter found");
        }
    }

    #[tokio::test]
    async fn gatt_write_validates_hex_path_and_write_type() {
        let app = app(test_state().await);

        let (status, body) = send(
            &app,
            "POST",
            "/api/gatt/write",
            Some(json!({
                "path": CHAR_PATH,
                "kind": "characteristic",
                "valueHex": "ZZ"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().contains("ZZ"));

        let (status, body) = send(
            &app,
            "POST",
            "/api/gatt/write",
            Some(json!({
                "path": "/org/bluez/hci0/../char0011",
                "kind": "characteristic",
                "valueHex": "01 02"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "Invalid GATT object path");

        let (status, body) = send(
            &app,
            "POST",
            "/api/gatt/write",
            Some(json!({
                "path": CHAR_PATH,
                "kind": "characteristic",
                "valueHex": "01",
                "writeType": "bogus"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "writeType must be \"request\" or \"command\"");

        let (status, body) = send(
            &app,
            "POST",
            "/api/gatt/write",
            Some(json!({
                "path": DESC_PATH,
                "kind": "service",
                "valueHex": "01"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().starts_with("Invalid request:"));
    }

    #[tokio::test]
    async fn gatt_read_and_notify_validate_paths_and_kinds() {
        let app = app(test_state().await);

        for (path, kind) in [
            ("/org/bluez/hci0/../char0011", "characteristic"),
            (DESC_PATH, "characteristic"),
            (CHAR_PATH, "descriptor"),
            ("/not/bluez/hci0/char0011", "characteristic"),
        ] {
            let (status, body) = send(
                &app,
                "POST",
                "/api/gatt/read",
                Some(json!({ "path": path, "kind": kind })),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path} {kind}");
            assert_eq!(body["error"], "Invalid GATT object path");
        }

        let (status, body) = send(
            &app,
            "POST",
            "/api/gatt/notify",
            Some(json!({ "path": DESC_PATH, "enable": true })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "Invalid GATT object path");

        let (status, body) = send(
            &app,
            "POST",
            "/api/gatt/notify",
            Some(json!({ "path": CHAR_PATH, "enable": "yes" })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().starts_with("Invalid request:"));
    }

    #[tokio::test]
    async fn events_stream_initial_state_live_updates_and_shutdown() {
        let state = test_state().await;
        let app = app(state.clone());
        let req = Request::builder()
            .method("GET")
            .uri("/api/events")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "text/event-stream"
        );
        let mut stream = response.into_body().into_data_stream();

        let first = timeout(Duration::from_secs(1), stream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let first = String::from_utf8(first.to_vec()).unwrap();
        assert!(first.contains("\"type\":\"state\""), "{first}");
        assert!(first.contains("\"adapter\":null"), "{first}");

        state.publish(ServerEvent::GattChanged {
            device_id: DEVICE_ID.into(),
        });
        let next = timeout(Duration::from_secs(1), stream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let next = String::from_utf8(next.to_vec()).unwrap();
        assert!(next.contains("\"type\":\"gatt_changed\""), "{next}");
        assert!(next.contains(DEVICE_ID), "{next}");

        state.shutdown();
        let end = timeout(Duration::from_secs(1), stream.next()).await.unwrap();
        assert!(end.is_none(), "SSE stream must end after shutdown");
    }
}
