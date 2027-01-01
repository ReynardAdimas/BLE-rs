//! In-process mock of the BlueZ D-Bus service, used only by unit tests.
//!
//! The mock runs on one end of a zbus peer-to-peer channel; tests pass the
//! other end (`Connection`) to `AppState` or to the `bluez` helpers directly.
//! No system bus, bluetoothd or Bluetooth adapter is needed.
//!
//! See `docs.md` in this folder for usage examples and the supported API.

#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use zbus::message::Type;
use zbus::{
    Connection, Message, OwnedObjectPath, OwnedVariant as OwnedValue,
    Variant as Value,
};

pub type InterfaceMap = HashMap<String, OwnedValue>;
pub type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, InterfaceMap>>;

/// One method call received by the mock service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallRecord {
    pub path: String,
    pub interface: String,
    pub member: String,
    pub args: Vec<String>,
}

#[derive(Default)]
struct MockState {
    objects: ManagedObjects,
    calls: Vec<CallRecord>,
    failures: HashMap<String, VecDeque<(String, String)>>,
    last_discovery_filter: Option<InterfaceMap>,
    last_write_type: Option<String>,
}

/// Handle to a running mock BlueZ service. Dropping the handle is fine: the
/// background task keeps serving until the client connection is dropped.
pub struct MockBluez {
    conn: Connection,
    state: Arc<Mutex<MockState>>,
}

impl MockBluez {
    /// Start a mock BlueZ peer and return `(handle, client_connection)`.
    ///
    /// Pass the client connection to `AppState::new(...)` or to any `bluez::*`
    /// function that expects a `zbus::Connection`.
    pub async fn start() -> (Self, Connection) {
        let guid = zbus::Guid::generate();
        let (client_socket, server_socket) = zbus::connection::socket::Channel::pair();
        let client = zbus::connection::Builder::authenticated_socket(client_socket, guid.clone())
            .p2p()
            .build()
            .await
            .expect("build mock BlueZ client connection");
        let server_stream = zbus::connection::Builder::authenticated_socket(server_socket, guid)
            .p2p()
            .build_message_stream()
            .await
            .expect("build mock BlueZ server connection");
        let server = Connection::from(&server_stream);
        let state = Arc::new(Mutex::new(MockState::default()));

        let task_conn = server.clone();
        let task_state = state.clone();
        tokio::spawn(async move {
            let mut stream = server_stream;
            while let Some(item) = stream.next().await {
                let Ok(msg) = item else { continue };
                if msg.header().message_type() != Type::MethodCall {
                    continue;
                }
                handle_call(&task_conn, &task_state, &msg).await;
            }
        });

        (Self { conn: server, state }, client)
    }

    /// Insert (or replace) one D-Bus object/interface in the mock's
    /// `GetManagedObjects` snapshot.
    pub fn insert_object(&self, path: &str, interface: &str, props: InterfaceMap) {
        let obj_path = OwnedObjectPath::try_from(path).expect("valid object path");
        let mut state = self.state.lock().unwrap();
        state
            .objects
            .entry(obj_path)
            .or_default()
            .insert(interface.to_string(), props);
    }

    /// Insert all objects from a `ManagedObjects` snapshot (e.g. a GATT fixture).
    pub fn insert_managed_objects(&self, objects: &ManagedObjects) {
        let mut state = self.state.lock().unwrap();
        for (path, interfaces) in objects {
            let entry = state.objects.entry(path.clone()).or_default();
            for (interface, props) in interfaces {
                entry.insert(interface.clone(), props.clone());
            }
        }
    }

    /// Remove an object from the mock snapshot.
    pub fn remove_object(&self, path: &str) {
        if let Ok(path) = OwnedObjectPath::try_from(path) {
            self.state.lock().unwrap().objects.remove(&path);
        }
    }

    /// Set one property on an existing object/interface without emitting a signal.
    pub fn set_property(&self, path: &str, interface: &str, key: &str, value: OwnedValue) {
        let Ok(path) = OwnedObjectPath::try_from(path) else {
            return;
        };
        let mut state = self.state.lock().unwrap();
        if let Some(props) = state
            .objects
            .get_mut(&path)
            .and_then(|object| object.get_mut(interface))
        {
            props.insert(key.to_string(), value);
        }
    }

    /// Read one property from the mock snapshot.
    pub fn property(&self, path: &str, interface: &str, key: &str) -> Option<OwnedValue> {
        let path = OwnedObjectPath::try_from(path).ok()?;
        let state = self.state.lock().unwrap();
        state
            .objects
            .get(&path)
            .and_then(|object| object.get(interface))
            .and_then(|props| props.get(key))
            .cloned()
    }

    /// All method calls received so far, in order.
    pub fn calls(&self) -> Vec<CallRecord> {
        self.state.lock().unwrap().calls.clone()
    }

    /// Command options passed in the most recent `GattCharacteristic1.WriteValue`.
    pub fn last_write_type(&self) -> Option<String> {
        self.state.lock().unwrap().last_write_type.clone()
    }

    /// Filter map passed in the most recent `Adapter1.SetDiscoveryFilter`.
    pub fn last_discovery_filter(&self) -> Option<InterfaceMap> {
        self.state.lock().unwrap().last_discovery_filter.clone()
    }

    /// Make the next call to `member` fail with the given BlueZ/D-Bus error.
    pub fn fail_next(&self, member: &str, error_name: &str, detail: &str) {
        self.state
            .lock()
            .unwrap()
            .failures
            .entry(member.to_string())
            .or_default()
            .push_back((error_name.to_string(), detail.to_string()));
    }

    /// Emit `org.freedesktop.DBus.Properties.PropertiesChanged`.
    pub async fn emit_properties_changed(
        &self,
        path: &str,
        interface: &str,
        changed: InterfaceMap,
        invalidated: &[String],
    ) -> zbus::Result<()> {
        emit_properties_changed(&self.conn, path, interface, changed, invalidated).await
    }

    /// Emit `org.freedesktop.DBus.ObjectManager.InterfacesAdded`.
    pub async fn emit_interfaces_added(
        &self,
        path: &str,
        interfaces: HashMap<String, InterfaceMap>,
    ) -> zbus::Result<()> {
        let path = OwnedObjectPath::try_from(path)?;
        let msg = Message::signal(
            "/",
            "org.freedesktop.DBus.ObjectManager",
            "InterfacesAdded",
        )
        .build(&(path, interfaces))?;
        self.conn.send(&msg).await
    }

    /// Emit `org.freedesktop.DBus.ObjectManager.InterfacesRemoved`.
    pub async fn emit_interfaces_removed(
        &self,
        path: &str,
        interfaces: &[String],
    ) -> zbus::Result<()> {
        let path = OwnedObjectPath::try_from(path)?;
        let msg = Message::signal(
            "/",
            "org.freedesktop.DBus.ObjectManager",
            "InterfacesRemoved",
        )
        .build(&(path, interfaces.to_vec()))?;
        self.conn.send(&msg).await
    }
}

async fn emit_properties_changed(
    conn: &Connection,
    path: &str,
    interface: &str,
    changed: InterfaceMap,
    invalidated: &[String],
) -> zbus::Result<()> {
    let msg = Message::signal(
        path,
        "org.freedesktop.DBus.Properties",
        "PropertiesChanged",
    )
    .build(&(interface.to_string(), changed, invalidated.to_vec()))?;
    conn.send(&msg).await
}

fn one(key: &str, value: OwnedValue) -> InterfaceMap {
    HashMap::from([(key.to_string(), value)])
}

fn bytes_value(bytes: &[u8]) -> OwnedValue {
    OwnedValue::try_from(Value::from(bytes.to_vec())).expect("bytes are a valid variant")
}

fn get_bytes(props: &InterfaceMap, key: &str) -> Vec<u8> {
    props
        .get(key)
        .and_then(|v| Vec::<u8>::try_from(v.clone()).ok())
        .unwrap_or_default()
}

fn update_object_property(
    state: &mut MockState,
    path: &str,
    interface: &str,
    key: &str,
    value: OwnedValue,
) -> bool {
    let Ok(path) = OwnedObjectPath::try_from(path) else {
        return false;
    };
    let Some(props) = state
        .objects
        .get_mut(&path)
        .and_then(|object| object.get_mut(interface))
    else {
        return false;
    };
    props.insert(key.to_string(), value);
    true
}

fn take_failure(state: &mut MockState, member: &str) -> Option<(String, String)> {
    let queue = state.failures.get_mut(member)?;
    let failure = queue.pop_front();
    if queue.is_empty() {
        state.failures.remove(member);
    }
    failure
}

async fn reply_ok(server: &Connection, msg: &Message) {
    let _ = server.reply(&msg.header(), &()).await;
}

async fn reply_error(
    server: &Connection,
    msg: &Message,
    name: &str,
    detail: impl AsRef<str>,
) {
    let detail = detail.as_ref().to_string();
    let _ = server.reply_error(&msg.header(), name, &detail).await;
}

fn recorded_args(msg: &Message, interface: &str, member: &str) -> Vec<String> {
    match (interface, member) {
        ("org.bluez.AgentManager1", "RegisterAgent") => msg
            .body()
            .deserialize::<(OwnedObjectPath, String)>()
            .map(|(path, capability)| vec![path.to_string(), capability])
            .unwrap_or_default(),
        ("org.bluez.AgentManager1", "UnregisterAgent" | "RequestDefaultAgent") => msg
            .body()
            .deserialize::<(OwnedObjectPath,)>()
            .map(|(path,)| vec![path.to_string()])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

async fn handle_call(server: &Connection, shared: &Arc<Mutex<MockState>>, msg: &Message) {
    let header = msg.header();
    let path = header.path().map(|p| p.to_string()).unwrap_or_default();
    let interface = header.interface().map(|i| i.to_string()).unwrap_or_default();
    let member = header.member().map(|m| m.to_string()).unwrap_or_default();

    let failure = {
        let mut state = shared.lock().unwrap();
        state.calls.push(CallRecord {
            path: path.clone(),
            interface: interface.clone(),
            member: member.clone(),
            args: recorded_args(msg, &interface, &member),
        });
        take_failure(&mut state, &member)
    };
    if let Some((name, detail)) = failure {
        reply_error(server, msg, &name, &detail).await;
        return;
    }

    match (interface.as_str(), member.as_str()) {
        ("org.freedesktop.DBus.ObjectManager", "GetManagedObjects") => {
            let objects = shared.lock().unwrap().objects.clone();
            let _ = server.reply(&header, &objects).await;
        }
        ("org.freedesktop.DBus.Properties", "Set") => {
            let Ok((iface, prop, value)) =
                msg.body().deserialize::<(String, String, OwnedValue)>()
            else {
                reply_error(
                    server,
                    msg,
                    "org.freedesktop.DBus.Error.InvalidArgs",
                    "Expected (ssv)",
                )
                .await;
                return;
            };
            let error = {
                let state = shared.lock().unwrap();
                match state.object_props(&path, &iface) {
                    None => Some((
                        "org.freedesktop.DBus.Error.UnknownObject",
                        "Unknown object or interface",
                    )),
                    Some(props) if !props.contains_key(&prop) => {
                        Some(("org.freedesktop.DBus.Error.UnknownProperty", "Unknown property"))
                    }
                    Some(_) => None,
                }
            };
            if let Some((name, detail)) = error {
                reply_error(server, msg, name, detail).await;
                return;
            }
            let updated = update_object_property(
                &mut shared.lock().unwrap(),
                &path,
                &iface,
                &prop,
                value.clone(),
            );
            if updated {
                reply_ok(server, msg).await;
                let changed = one(&prop, value);
                let _ = emit_properties_changed(server, &path, &iface, changed, &[]).await;
            } else {
                reply_error(
                    server,
                    msg,
                    "org.freedesktop.DBus.Error.UnknownObject",
                    "Unknown object or interface",
                )
                .await;
            }
        }
        ("org.bluez.AgentManager1", "RegisterAgent") => {
            if msg
                .body()
                .deserialize::<(OwnedObjectPath, String)>()
                .is_ok()
            {
                reply_ok(server, msg).await;
            } else {
                reply_error(
                    server,
                    msg,
                    "org.freedesktop.DBus.Error.InvalidArgs",
                    "Expected (os)",
                )
                .await;
            }
        }
        ("org.bluez.AgentManager1", "UnregisterAgent" | "RequestDefaultAgent") => {
            if msg.body().deserialize::<(OwnedObjectPath,)>().is_ok() {
                reply_ok(server, msg).await;
            } else {
                reply_error(
                    server,
                    msg,
                    "org.freedesktop.DBus.Error.InvalidArgs",
                    "Expected (o)",
                )
                .await;
            }
        }
        ("org.bluez.Adapter1", "SetDiscoveryFilter") => {
            if let Ok((filter,)) = msg
                .body()
                .deserialize::<(HashMap<String, OwnedValue>,)>()
            {
                shared.lock().unwrap().last_discovery_filter = Some(filter);
                reply_ok(server, msg).await;
            } else {
                reply_error(
                    server,
                    msg,
                    "org.bluez.Error.InvalidArguments",
                    "Invalid discovery filter",
                )
                .await;
            }
        }
        ("org.bluez.Adapter1", "StartDiscovery") => {
            let outcome = {
                let mut state = shared.lock().unwrap();
                let powered = state
                    .property_str(&path, "org.bluez.Adapter1", "Powered")
                    .and_then(|v| bool::try_from(v).ok());
                let discovering = state
                    .property_str(&path, "org.bluez.Adapter1", "Discovering")
                    .and_then(|v| bool::try_from(v).ok())
                    .unwrap_or(false);
                if powered == Some(false) {
                    Err(("org.bluez.Error.NotReady", "Resource Not Ready"))
                } else if discovering {
                    Err((
                        "org.bluez.Error.InProgress",
                        "Already discovering",
                    ))
                } else if update_object_property(
                    &mut state,
                    &path,
                    "org.bluez.Adapter1",
                    "Discovering",
                    OwnedValue::from(true),
                ) {
                    Ok(())
                } else {
                    Err((
                        "org.bluez.Error.DoesNotExist",
                        "Adapter not found",
                    ))
                }
            };
            match outcome {
                Ok(()) => {
                    reply_ok(server, msg).await;
                    let changed = one("Discovering", OwnedValue::from(true));
                    let _ = emit_properties_changed(
                        server,
                        &path,
                        "org.bluez.Adapter1",
                        changed,
                        &[],
                    )
                    .await;
                }
                Err((name, detail)) => reply_error(server, msg, name, detail).await,
            }
        }
        ("org.bluez.Adapter1", "StopDiscovery") => {
            let outcome = {
                let mut state = shared.lock().unwrap();
                let was = state
                    .property_str(&path, "org.bluez.Adapter1", "Discovering")
                    .and_then(|v| bool::try_from(v).ok())
                    .unwrap_or(false);
                if !was {
                    Err((
                        "org.bluez.Error.Failed",
                        "No discovery started".to_string(),
                    ))
                } else {
                    update_object_property(
                        &mut state,
                        &path,
                        "org.bluez.Adapter1",
                        "Discovering",
                        OwnedValue::from(false),
                    );
                    Ok(())
                }
            };
            match outcome {
                Ok(()) => {
                    reply_ok(server, msg).await;
                    let changed = one("Discovering", OwnedValue::from(false));
                    let _ = emit_properties_changed(
                        server,
                        &path,
                        "org.bluez.Adapter1",
                        changed,
                        &[],
                    )
                    .await;
                }
                Err((name, detail)) => reply_error(server, msg, name, detail).await,
            }
        }
        ("org.bluez.Device1", "Connect") => {
            handle_device_bool(server, msg, shared, &path, "Connect").await
        }
        ("org.bluez.Device1", "Disconnect") => {
            handle_device_bool(server, msg, shared, &path, "Disconnect").await
        }
        ("org.bluez.Device1", "Pair") => {
            handle_device_bool(server, msg, shared, &path, "Pair").await
        }
        (
            "org.bluez.GattCharacteristic1" | "org.bluez.GattDescriptor1",
            "ReadValue",
        ) => {
            let result = {
                let state = shared.lock().unwrap();
                match state.object_props(&path, &interface) {
                    Some(props) => Ok(get_bytes(props, "Value")),
                    None => Err((
                        "org.freedesktop.DBus.Error.UnknownObject",
                        "Characteristic or descriptor not found",
                    )),
                }
            };
            match result {
                Ok(bytes) => {
                    let _ = server.reply(&header, &bytes).await;
                }
                Err((name, detail)) => reply_error(server, msg, name, detail).await,
            }
        }
        (
            "org.bluez.GattCharacteristic1" | "org.bluez.GattDescriptor1",
            "WriteValue",
        ) => {
            let Ok((bytes, options)) =
                msg.body().deserialize::<(Vec<u8>, HashMap<String, OwnedValue>)>()
            else {
                reply_error(
                    server,
                    msg,
                    "org.bluez.Error.InvalidArguments",
                    "Expected (aya{sv})",
                )
                .await;
                return;
            };
            if interface == "org.bluez.GattDescriptor1" && !options.is_empty() {
                reply_error(
                    server,
                    msg,
                    "org.bluez.Error.InvalidArguments",
                    "Unsupported descriptor write options",
                )
                .await;
                return;
            }
            let write_type = options
                .get("type")
                .and_then(|v| String::try_from(v.clone()).ok());
            let updated = {
                let mut state = shared.lock().unwrap();
                state.last_write_type = write_type;
                update_object_property(
                    &mut state,
                    &path,
                    &interface,
                    "Value",
                    bytes_value(&bytes),
                )
            };
            if updated {
                reply_ok(server, msg).await;
                let changed = one("Value", bytes_value(&bytes));
                let _ = emit_properties_changed(server, &path, &interface, changed, &[]).await;
            } else {
                reply_error(
                    server,
                    msg,
                    "org.freedesktop.DBus.Error.UnknownObject",
                    "Characteristic or descriptor not found",
                )
                .await;
            }
        }
        ("org.bluez.GattCharacteristic1", "StartNotify") => {
            let outcome = {
                let mut state = shared.lock().unwrap();
                let notifying = state
                    .property_str(&path, "org.bluez.GattCharacteristic1", "Notifying")
                    .and_then(|v| bool::try_from(v).ok())
                    .unwrap_or(false);
                if notifying {
                    Err((
                        "org.bluez.Error.InProgress",
                        "Already notifying".to_string(),
                    ))
                } else if update_object_property(
                    &mut state,
                    &path,
                    "org.bluez.GattCharacteristic1",
                    "Notifying",
                    OwnedValue::from(true),
                ) {
                    Ok(())
                } else {
                    Err((
                        "org.freedesktop.DBus.Error.UnknownObject",
                        "Characteristic not found".to_string(),
                    ))
                }
            };
            match outcome {
                Ok(()) => {
                    reply_ok(server, msg).await;
                    let changed = one("Notifying", OwnedValue::from(true));
                    let _ = emit_properties_changed(
                        server,
                        &path,
                        "org.bluez.GattCharacteristic1",
                        changed,
                        &[],
                    )
                    .await;
                }
                Err((name, detail)) => reply_error(server, msg, name, detail).await,
            }
        }
        ("org.bluez.GattCharacteristic1", "StopNotify") => {
            let outcome = {
                let mut state = shared.lock().unwrap();
                let notifying = state
                    .property_str(&path, "org.bluez.GattCharacteristic1", "Notifying")
                    .and_then(|v| bool::try_from(v).ok())
                    .unwrap_or(false);
                if !notifying {
                    Err((
                        "org.bluez.Error.Failed",
                        "Not notifying".to_string(),
                    ))
                } else {
                    update_object_property(
                        &mut state,
                        &path,
                        "org.bluez.GattCharacteristic1",
                        "Notifying",
                        OwnedValue::from(false),
                    );
                    Ok(())
                }
            };
            match outcome {
                Ok(()) => {
                    reply_ok(server, msg).await;
                    let changed = one("Notifying", OwnedValue::from(false));
                    let _ = emit_properties_changed(
                        server,
                        &path,
                        "org.bluez.GattCharacteristic1",
                        changed,
                        &[],
                    )
                    .await;
                }
                Err((name, detail)) => reply_error(server, msg, name, detail).await,
            }
        }
        _ => {
            reply_error(
                server,
                msg,
                "org.freedesktop.DBus.Error.UnknownMethod",
                &format!("Unsupported mock method {interface}.{member}"),
            )
            .await;
        }
    }
}

async fn handle_device_bool(
    server: &Connection,
    msg: &Message,
    shared: &Arc<Mutex<MockState>>,
    path: &str,
    member: &str,
) {
    let outcome = {
        let mut state = shared.lock().unwrap();
        let exists = state.object_props(path, "org.bluez.Device1").is_some();
        let connected = state
            .property_str(path, "org.bluez.Device1", "Connected")
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(false);
        let paired = state
            .property_str(path, "org.bluez.Device1", "Paired")
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(false);
        if !exists {
            Err((
                "org.bluez.Error.DoesNotExist",
                "Device not found".to_string(),
            ))
        } else {
            match member {
                "Connect" if connected => Err((
                    "org.bluez.Error.AlreadyConnected",
                    "Already connected".to_string(),
                )),
                "Connect" => {
                    update_object_property(
                        &mut state,
                        path,
                        "org.bluez.Device1",
                        "Connected",
                        OwnedValue::from(true),
                    );
                    Ok(vec![one("Connected", OwnedValue::from(true))])
                }
                "Disconnect" if !connected => Err((
                    "org.bluez.Error.NotConnected",
                    "Not connected".to_string(),
                )),
                "Disconnect" => {
                    update_object_property(
                        &mut state,
                        path,
                        "org.bluez.Device1",
                        "Connected",
                        OwnedValue::from(false),
                    );
                    Ok(vec![one("Connected", OwnedValue::from(false))])
                }
                "Pair" if paired => Err((
                    "org.bluez.Error.AlreadyExists",
                    "Already paired".to_string(),
                )),
                "Pair" => {
                    update_object_property(
                        &mut state,
                        path,
                        "org.bluez.Device1",
                        "Paired",
                        OwnedValue::from(true),
                    );
                    update_object_property(
                        &mut state,
                        path,
                        "org.bluez.Device1",
                        "Bonded",
                        OwnedValue::from(true),
                    );
                    Ok(vec![
                        one("Paired", OwnedValue::from(true)),
                        one("Bonded", OwnedValue::from(true)),
                    ])
                }
                _ => unreachable!("handle_device_bool called with {member}"),
            }
        }
    };
    match outcome {
        Ok(changed) => {
            reply_ok(server, msg).await;
            for changed in changed {
                let _ = emit_properties_changed(
                    server,
                    path,
                    "org.bluez.Device1",
                    changed,
                    &[],
                )
                .await;
            }
        }
        Err((name, detail)) => reply_error(server, msg, name, detail).await,
    }
}

impl MockState {
    fn object_props(&self, path: &str, interface: &str) -> Option<&InterfaceMap> {
        let path = OwnedObjectPath::try_from(path).ok()?;
        self.objects
            .get(&path)
            .and_then(|object| object.get(interface))
    }

    fn property_str(&self, path: &str, interface: &str, key: &str) -> Option<OwnedValue> {
        self.object_props(path, interface)
            .and_then(|props| props.get(key))
            .cloned()
    }
}
