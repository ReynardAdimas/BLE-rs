use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio::sync::{broadcast, watch};
use zbus::Connection;

use crate::bluez::{AdapterInfo, DeviceInfo};

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub adapter: Option<AdapterInfo>,
    /// Every adapter BlueZ has reported, in internal preference order.
    pub adapters: Vec<AdapterInfo>,
    pub devices: HashMap<String, DeviceInfo>,
}

/// Events pushed to connected browser clients over SSE.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum ServerEvent {
    /// Full state. Sent once whenever an SSE client (re)connects, and after a lagged queue.
    State {
        adapter: Option<AdapterInfo>,
        devices: Vec<DeviceInfo>,
    },
    Adapter {
        adapter: Option<AdapterInfo>,
    },
    Device {
        device: DeviceInfo,
    },
    DeviceRemoved {
        id: String,
    },
    GattValue {
        device_id: String,
        path: String,
        value: String,
        timestamp: u64,
    },
    GattProps {
        device_id: String,
        path: String,
        notifying: bool,
    },
    GattChanged {
        device_id: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AgentStatus {
    #[default]
    Unregistered,
    Registered,
    Failed(String),
}

/// Single active user-initiated pairing window.
#[derive(Clone, Default)]
pub struct PairingWindow {
    active: Arc<AtomicBool>,
}

impl PairingWindow {
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub fn try_open(&self) -> Option<PairingGuard> {
        self.active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        Some(PairingGuard {
            active: self.active.clone(),
        })
    }
}

pub struct PairingGuard {
    active: Arc<AtomicBool>,
}

impl Drop for PairingGuard {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
    }
}

/// Mirrored BlueZ state, the event channel and the shutdown signal; everything
/// the signal handlers touch, without the D-Bus connection.
#[derive(Clone)]
pub struct Store {
    snapshot: Arc<RwLock<Snapshot>>,
    agent: Arc<RwLock<AgentStatus>>,
    pairing: PairingWindow,
    events: broadcast::Sender<ServerEvent>,
    shutdown: watch::Sender<bool>,
}

impl Store {
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(1024);
        let (shutdown, _) = watch::channel(false);
        Self {
            snapshot: Arc::new(RwLock::new(Snapshot::default())),
            agent: Arc::new(RwLock::new(AgentStatus::default())),
            pairing: PairingWindow::default(),
            events,
            shutdown,
        }
    }

    /// Tell every open SSE stream to end so graceful shutdown can finish.
    pub fn shutdown(&self) {
        let _ = self.shutdown.send(true);
    }

    pub fn shutdown_rx(&self) -> watch::Receiver<bool> {
        self.shutdown.subscribe()
    }

    pub fn read_snapshot(&self) -> std::sync::RwLockReadGuard<'_, Snapshot> {
        self.snapshot.read().unwrap_or_else(|e| e.into_inner())
    }

    pub fn write_snapshot(&self) -> std::sync::RwLockWriteGuard<'_, Snapshot> {
        self.snapshot.write().unwrap_or_else(|e| e.into_inner())
    }

    pub fn publish(&self, event: ServerEvent) {
        // No receivers (no browsers connected) is not an error.
        let _ = self.events.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ServerEvent> {
        self.events.subscribe()
    }

    pub fn adapter(&self) -> Option<AdapterInfo> {
        self.read_snapshot().adapter.clone()
    }

    pub fn device(&self, id: &str) -> Option<DeviceInfo> {
        self.read_snapshot().devices.get(id).cloned()
    }

    pub fn agent_status(&self) -> AgentStatus {
        self.agent.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_agent_status(&self, status: AgentStatus) {
        *self.agent.write().unwrap_or_else(|e| e.into_inner()) = status;
    }

    pub fn pairing_window(&self) -> PairingWindow {
        self.pairing.clone()
    }

    pub fn begin_pairing(&self) -> Option<PairingGuard> {
        self.pairing.try_open()
    }

    /// Full state event with devices in deterministic order.
    pub fn state_event(&self) -> ServerEvent {
        let snap = self.read_snapshot();
        let mut devices: Vec<DeviceInfo> = snap.devices.values().cloned().collect();
        devices.sort_by(|a, b| a.id.cmp(&b.id));
        ServerEvent::State {
            adapter: snap.adapter.clone(),
            devices,
        }
    }
}

/// The D-Bus connection plus the mirrored state. Derefs to [`Store`] so callers
/// can use the snapshot and event methods directly on `AppState`.
#[derive(Clone)]
pub struct AppState {
    pub conn: Connection,
    store: Store,
}

impl AppState {
    pub fn new(conn: Connection) -> Self {
        Self {
            conn,
            store: Store::new(),
        }
    }
}

impl std::ops::Deref for AppState {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bluez::AdapterInfo;
    use serde_json::json;

    fn adapter(id: &str) -> AdapterInfo {
        AdapterInfo {
            id: id.to_string(),
            path: format!("/org/bluez/{id}"),
            address: "00:11:22:33:44:55".into(),
            address_type: "public".into(),
            name: Some("Adapter".into()),
            alias: None,
            powered: true,
            discovering: false,
            discoverable: false,
            pairable: true,
        }
    }

    fn device(id: &str) -> DeviceInfo {
        let (adapter, address) = id.split_once(':').unwrap();
        DeviceInfo {
            id: id.to_string(),
            path: format!(
                "/org/bluez/{adapter}/dev_{}",
                address.replace(':', "_")
            ),
            adapter: adapter.to_string(),
            address: address.to_string(),
            address_type: "public".into(),
            name: Some("Sensor".into()),
            alias: None,
            rssi: Some(-50),
            tx_power: None,
            connected: false,
            paired: false,
            bonded: false,
            trusted: false,
            blocked: false,
            services_resolved: false,
            legacy_pairing: false,
            uuids: Vec::new(),
            uuid_names: HashMap::new(),
            manufacturer_data: Vec::new(),
            service_data: Vec::new(),
            class: None,
            icon: None,
            modalias: None,
            last_seen: 1000,
        }
    }

    #[test]
    fn default_snapshot_is_empty() {
        let snap = Snapshot::default();
        assert!(snap.adapter.is_none());
        assert!(snap.devices.is_empty());
    }

    #[test]
    fn state_event_sorts_devices_by_id_and_includes_adapter() {
        let store = Store::new();
        {
            let mut snap = store.write_snapshot();
            snap.adapter = Some(adapter("hci0"));
            for id in ["hci0:AA:00:00:00:00:03", "hci0:AA:00:00:00:00:01", "hci0:AA:00:00:00:00:02"] {
                snap.devices.insert(id.to_string(), device(id));
            }
        }

        let ServerEvent::State { adapter, devices } = store.state_event() else {
            panic!("expected a State event");
        };
        assert_eq!(adapter.map(|a| a.id), Some("hci0".to_string()));
        let ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "hci0:AA:00:00:00:00:01",
                "hci0:AA:00:00:00:00:02",
                "hci0:AA:00:00:00:00:03"
            ]
        );
    }

    #[test]
    fn state_event_without_adapter_or_devices() {
        let store = Store::new();
        let ServerEvent::State { adapter, devices } = store.state_event() else {
            panic!("expected a State event");
        };
        assert!(adapter.is_none());
        assert!(devices.is_empty());
    }

    #[test]
    fn lookup_helpers_read_from_the_shared_snapshot() {
        let store = Store::new();
        assert!(store.adapter().is_none());
        assert!(store.device("hci0:AA:00:00:00:00:01").is_none());

        store.write_snapshot().adapter = Some(adapter("hci0"));
        store
            .write_snapshot()
            .devices
            .insert("hci0:AA:00:00:00:00:01".into(), device("hci0:AA:00:00:00:00:01"));

        assert_eq!(store.adapter().unwrap().id, "hci0");
        assert_eq!(
            store.device("hci0:AA:00:00:00:00:01").unwrap().address,
            "AA:00:00:00:00:01"
        );
        assert!(store.device("hci0:AA:00:00:00:00:02").is_none());
    }

    #[test]
    fn clones_share_the_same_snapshot_and_channel() {
        let store = Store::new();
        let clone = store.clone();
        let mut rx = clone.subscribe();
        store.publish(ServerEvent::DeviceRemoved {
            id: "hci0:AA:00:00:00:00:01".into(),
        });
        assert!(matches!(
            rx.try_recv().unwrap(),
            ServerEvent::DeviceRemoved { id } if id == "hci0:AA:00:00:00:00:01"
        ));

        store.write_snapshot().adapter = Some(adapter("hci0"));
        assert_eq!(clone.adapter().unwrap().id, "hci0");
    }

    #[test]
    fn publish_reaches_every_subscriber() {
        let store = Store::new();
        let mut first = store.subscribe();
        let mut second = store.subscribe();
        store.publish(ServerEvent::GattChanged {
            device_id: "hci0:AA:00:00:00:00:01".into(),
        });
        for rx in [&mut first, &mut second] {
            assert!(matches!(
                rx.try_recv().unwrap(),
                ServerEvent::GattChanged { device_id } if device_id == "hci0:AA:00:00:00:00:01"
            ));
        }
    }

    #[test]
    fn publish_without_subscribers_is_not_an_error() {
        let store = Store::new();
        store.publish(ServerEvent::GattChanged {
            device_id: "hci0:AA:00:00:00:00:01".into(),
        });
    }

    #[tokio::test]
    async fn shutdown_notifies_existing_and_late_subscribers() {
        let store = Store::new();
        let mut early = store.shutdown_rx();
        assert!(!*early.borrow());

        store.shutdown();
        early.changed().await.unwrap();
        assert!(*early.borrow());

        let late = store.shutdown_rx();
        assert!(*late.borrow(), "late subscribers should already see shutdown");
    }

    #[test]
    fn server_events_match_the_frontend_json_contract() {
        assert_eq!(
            serde_json::to_value(ServerEvent::State {
                adapter: None,
                devices: Vec::new(),
            })
            .unwrap(),
            json!({ "type": "state", "adapter": null, "devices": [] })
        );
        assert_eq!(
            serde_json::to_value(ServerEvent::Adapter { adapter: None }).unwrap(),
            json!({ "type": "adapter", "adapter": null })
        );
        assert_eq!(
            serde_json::to_value(ServerEvent::DeviceRemoved { id: "hci0:AA".into() }).unwrap(),
            json!({ "type": "device_removed", "id": "hci0:AA" })
        );
        assert_eq!(
            serde_json::to_value(ServerEvent::GattValue {
                device_id: "hci0:AA".into(),
                path: "/org/bluez/hci0/dev_AA/service0010/char0011".into(),
                value: "0102".into(),
                timestamp: 42,
            })
            .unwrap(),
            json!({
                "type": "gatt_value",
                "deviceId": "hci0:AA",
                "path": "/org/bluez/hci0/dev_AA/service0010/char0011",
                "value": "0102",
                "timestamp": 42
            })
        );
        assert_eq!(
            serde_json::to_value(ServerEvent::GattProps {
                device_id: "hci0:AA".into(),
                path: "/p".into(),
                notifying: true,
            })
            .unwrap(),
            json!({
                "type": "gatt_props",
                "deviceId": "hci0:AA",
                "path": "/p",
                "notifying": true
            })
        );
        assert_eq!(
            serde_json::to_value(ServerEvent::GattChanged {
                device_id: "hci0:AA".into(),
            })
            .unwrap(),
            json!({ "type": "gatt_changed", "deviceId": "hci0:AA" })
        );
    }

    #[test]
    fn device_events_use_camel_case_fields() {
        let value = serde_json::to_value(ServerEvent::Device {
            device: device("hci0:AA:00:00:00:00:01"),
        })
        .unwrap();
        assert_eq!(value["type"], "device");
        let d = &value["device"];
        assert_eq!(d["id"], "hci0:AA:00:00:00:00:01");
        assert_eq!(d["addressType"], "public");
        assert_eq!(d["txPower"], serde_json::Value::Null);
        assert_eq!(d["manufacturerData"], json!([]));
        assert_eq!(d["lastSeen"], 1000);
        assert!(d.get("address_type").is_none());
    }

    #[test]
    fn pairing_window_allows_only_one_guard_and_releases_on_drop() {
        let store = Store::new();
        assert!(!store.pairing_window().is_active());
        let guard = store.begin_pairing().unwrap();
        assert!(store.pairing_window().is_active());
        assert!(store.begin_pairing().is_none());
        drop(guard);
        assert!(!store.pairing_window().is_active());
        assert!(store.begin_pairing().is_some());
    }

    #[test]
    fn now_ms_tracks_wall_clock() {
        let before = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let now = now_ms();
        assert!(now >= before);
        assert!(now < before + 5_000);
    }
}
