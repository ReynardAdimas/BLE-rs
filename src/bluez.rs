//! BlueZ integration: a thin typed layer over the BlueZ D-Bus API.
//!
//! We talk to `org.bluez` on the system bus using zbus. Adapter and device
//! state is mirrored into an in-memory snapshot (kept up to date from
//! `PropertiesChanged` / `InterfacesAdded` / `InterfacesRemoved` signals) and
//! GATT services are read on demand from `org.freedesktop.DBus.ObjectManager`.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::time::timeout;
use zbus::proxy;
use zbus::{
    Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant as OwnedValue,
    Variant as Value,
};

use crate::error::{zbus_error, ApiError};
use crate::hexutil::to_hex;
use crate::state::{now_ms, AppState, ServerEvent, Store};
use crate::uuid_names;

pub type InterfaceMap = HashMap<String, OwnedValue>;
pub type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, InterfaceMap>>;

// ---------------------------------------------------------------------------
// D-Bus proxies
// ---------------------------------------------------------------------------

#[proxy(interface = "org.freedesktop.DBus.ObjectManager", default_service = "org.bluez")]
trait ObjectManager {
    fn get_managed_objects(&self) -> zbus::Result<ManagedObjects>;
}

#[proxy(interface = "org.bluez.Adapter1", default_service = "org.bluez")]
trait Adapter1 {
    fn start_discovery(&self) -> zbus::Result<()>;
    fn stop_discovery(&self) -> zbus::Result<()>;
    fn set_discovery_filter(&self, properties: HashMap<String, OwnedValue>) -> zbus::Result<()>;
}

#[proxy(interface = "org.bluez.Device1", default_service = "org.bluez")]
trait Device1 {
    fn connect(&self) -> zbus::Result<()>;
    fn disconnect(&self) -> zbus::Result<()>;
    fn pair(&self) -> zbus::Result<()>;
}

#[proxy(interface = "org.bluez.GattCharacteristic1", default_service = "org.bluez")]
trait GattCharacteristic1 {
    fn read_value(&self, options: HashMap<String, OwnedValue>) -> zbus::Result<Vec<u8>>;
    fn write_value(&self, value: Vec<u8>, options: HashMap<String, OwnedValue>) -> zbus::Result<()>;
    fn start_notify(&self) -> zbus::Result<()>;
    fn stop_notify(&self) -> zbus::Result<()>;
}

#[proxy(interface = "org.bluez.GattDescriptor1", default_service = "org.bluez")]
trait GattDescriptor1 {
    fn read_value(&self, options: HashMap<String, OwnedValue>) -> zbus::Result<Vec<u8>>;
    fn write_value(&self, value: Vec<u8>, options: HashMap<String, OwnedValue>) -> zbus::Result<()>;
}

async fn adapter_proxy<'a>(conn: &'a Connection, path: &str) -> zbus::Result<Adapter1Proxy<'a>> {
    Adapter1Proxy::builder(conn).path(path.to_string()).build().await
}

async fn device_proxy<'a>(conn: &'a Connection, path: &str) -> zbus::Result<Device1Proxy<'a>> {
    Device1Proxy::builder(conn).path(path.to_string()).build().await
}

async fn char_proxy<'a>(
    conn: &'a Connection,
    path: &str,
) -> zbus::Result<GattCharacteristic1Proxy<'a>> {
    GattCharacteristic1Proxy::builder(conn)
        .path(path.to_string())
        .build()
        .await
}

async fn desc_proxy<'a>(conn: &'a Connection, path: &str) -> zbus::Result<GattDescriptor1Proxy<'a>> {
    GattDescriptor1Proxy::builder(conn)
        .path(path.to_string())
        .build()
        .await
}

async fn get_managed_objects(conn: &Connection) -> zbus::Result<ManagedObjects> {
    let proxy = ObjectManagerProxy::builder(conn).path("/").build().await?;
    proxy.get_managed_objects().await
}

// ---------------------------------------------------------------------------
// Serialisable data model
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterInfo {
    pub id: String,
    pub path: String,
    pub address: String,
    pub address_type: String,
    pub name: Option<String>,
    pub alias: Option<String>,
    pub powered: bool,
    pub discovering: bool,
    pub discoverable: bool,
    pub pairable: bool,
}

impl AdapterInfo {
    pub fn from_props(path: &str, props: &InterfaceMap) -> Self {
        let id = path.rsplit('/').next().unwrap_or("hci0").to_string();
        let mut info = Self {
            id,
            path: path.to_string(),
            address: String::new(),
            address_type: "public".into(),
            name: None,
            alias: None,
            powered: false,
            discovering: false,
            discoverable: false,
            pairable: false,
        };
        info.apply_props(props, &[]);
        info
    }

    pub fn apply_props(&mut self, props: &InterfaceMap, invalidated: &[String]) {
        if let Some(v) = get::<String>(props, "Address") {
            self.address = v;
        }
        if let Some(v) = get::<String>(props, "AddressType") {
            self.address_type = v;
        }
        if props.contains_key("Name") {
            self.name = get::<String>(props, "Name");
        }
        if props.contains_key("Alias") {
            self.alias = get::<String>(props, "Alias");
        }
        if let Some(v) = get::<bool>(props, "Powered") {
            self.powered = v;
        }
        if let Some(v) = get::<bool>(props, "Discovering") {
            self.discovering = v;
        }
        if let Some(v) = get::<bool>(props, "Discoverable") {
            self.discoverable = v;
        }
        if let Some(v) = get::<bool>(props, "Pairable") {
            self.pairable = v;
        }
        for key in invalidated {
            match key.as_str() {
                "Name" => self.name = None,
                "Alias" => self.alias = None,
                "Powered" => self.powered = false,
                "Discovering" => self.discovering = false,
                "Discoverable" => self.discoverable = false,
                "Pairable" => self.pairable = false,
                _ => {}
            }
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManufacturerData {
    pub company_id: u16,
    /// Uppercase hex string, without separators.
    pub data: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceData {
    pub uuid: String,
    /// Uppercase hex string, without separators.
    pub data: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub id: String,
    pub path: String,
    pub adapter: String,
    pub address: String,
    pub address_type: String,
    pub name: Option<String>,
    pub alias: Option<String>,
    pub rssi: Option<i16>,
    pub tx_power: Option<i16>,
    pub connected: bool,
    pub paired: bool,
    pub bonded: bool,
    pub trusted: bool,
    pub blocked: bool,
    pub services_resolved: bool,
    pub legacy_pairing: bool,
    pub uuids: Vec<String>,
    pub uuid_names: HashMap<String, String>,
    pub manufacturer_data: Vec<ManufacturerData>,
    pub service_data: Vec<ServiceData>,
    pub class: Option<u32>,
    pub icon: Option<String>,
    pub modalias: Option<String>,
    /// Unix time in milliseconds when this device was last updated from an advertisement.
    pub last_seen: u64,
}

impl DeviceInfo {
    fn from_props(path: &str, props: &InterfaceMap, now: u64) -> Option<Self> {
        let (adapter, address) = parse_device_path(path)?;
        let mut info = Self {
            id: format!("{adapter}:{address}"),
            path: path.to_string(),
            adapter,
            address,
            address_type: "unknown".into(),
            name: None,
            alias: None,
            rssi: None,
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
            last_seen: now,
        };
        info.apply_props(props, &[], now);
        Some(info)
    }

    pub fn apply_props(&mut self, props: &InterfaceMap, invalidated: &[String], now: u64) {
        let mut saw_advertisement = false;

        if let Some(v) = get::<String>(props, "Address") {
            self.address = v;
        }
        if let Some(v) = get::<String>(props, "AddressType") {
            self.address_type = v;
        }
        if props.contains_key("Name") {
            self.name = get::<String>(props, "Name");
            saw_advertisement = true;
        }
        if let Some(v) = get::<String>(props, "Alias") {
            self.alias = Some(v);
            saw_advertisement = true;
        }
        if props.contains_key("RSSI") {
            self.rssi = get::<i16>(props, "RSSI");
            saw_advertisement = true;
        }
        if props.contains_key("TxPower") {
            self.tx_power = get::<i16>(props, "TxPower");
            saw_advertisement = true;
        }
        if let Some(v) = get::<bool>(props, "Connected") {
            self.connected = v;
        }
        if let Some(v) = get::<bool>(props, "Paired") {
            self.paired = v;
        }
        if let Some(v) = get::<bool>(props, "Bonded") {
            self.bonded = v;
        }
        if let Some(v) = get::<bool>(props, "Trusted") {
            self.trusted = v;
        }
        if let Some(v) = get::<bool>(props, "Blocked") {
            self.blocked = v;
        }
        if let Some(v) = get::<bool>(props, "ServicesResolved") {
            self.services_resolved = v;
        }
        if let Some(v) = get::<bool>(props, "LegacyPairing") {
            self.legacy_pairing = v;
        }
        if props.contains_key("UUIDs") {
            self.uuids = get::<Vec<String>>(props, "UUIDs").unwrap_or_default();
            self.uuid_names = self
                .uuids
                .iter()
                .filter_map(|uuid| {
                    uuid_names::name_for(uuid).map(|name| (uuid.clone(), name.to_string()))
                })
                .collect();
            saw_advertisement = true;
        }
        if props.contains_key("ManufacturerData") {
            let map: HashMap<u16, OwnedValue> = get(props, "ManufacturerData").unwrap_or_default();
            let mut list: Vec<ManufacturerData> = map
                .into_iter()
                .map(|(company_id, v)| ManufacturerData {
                    company_id,
                    data: to_hex(&Vec::<u8>::try_from(v).unwrap_or_default()),
                })
                .collect();
            list.sort_by_key(|m| m.company_id);
            self.manufacturer_data = list;
            saw_advertisement = true;
        }
        if props.contains_key("ServiceData") {
            let map: HashMap<String, OwnedValue> = get(props, "ServiceData").unwrap_or_default();
            let mut list: Vec<ServiceData> = map
                .into_iter()
                .map(|(uuid, v)| ServiceData {
                    uuid,
                    data: to_hex(&Vec::<u8>::try_from(v).unwrap_or_default()),
                })
                .collect();
            list.sort_by(|a, b| a.uuid.cmp(&b.uuid));
            self.service_data = list;
            saw_advertisement = true;
        }
        if let Some(v) = get::<u32>(props, "Class") {
            self.class = Some(v);
        }
        if props.contains_key("Icon") {
            self.icon = get::<String>(props, "Icon");
        }
        if props.contains_key("Modalias") {
            self.modalias = get::<String>(props, "Modalias");
        }

        for key in invalidated {
            match key.as_str() {
                "Name" => {
                    self.name = None;
                    saw_advertisement = true;
                }
                "Alias" => self.alias = None,
                "RSSI" => {
                    self.rssi = None;
                    saw_advertisement = true;
                }
                "TxPower" => {
                    self.tx_power = None;
                    saw_advertisement = true;
                }
                "UUIDs" => {
                    self.uuids.clear();
                    self.uuid_names.clear();
                    saw_advertisement = true;
                }
                "ManufacturerData" => {
                    self.manufacturer_data.clear();
                    saw_advertisement = true;
                }
                "ServiceData" => {
                    self.service_data.clear();
                    saw_advertisement = true;
                }
                "Class" => self.class = None,
                "Icon" => self.icon = None,
                "Modalias" => self.modalias = None,
                "Connected" => self.connected = false,
                "Paired" => self.paired = false,
                "Bonded" => self.bonded = false,
                "Trusted" => self.trusted = false,
                "Blocked" => self.blocked = false,
                "ServicesResolved" => self.services_resolved = false,
                "LegacyPairing" => self.legacy_pairing = false,
                _ => {}
            }
        }

        if saw_advertisement {
            self.last_seen = now;
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DescriptorInfo {
    pub path: String,
    pub uuid: String,
    pub name: Option<String>,
    pub flags: Vec<String>,
    pub handle: Option<u16>,
    pub value_hex: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacteristicInfo {
    pub path: String,
    pub uuid: String,
    pub name: Option<String>,
    pub flags: Vec<String>,
    pub handle: Option<u16>,
    pub value_hex: Option<String>,
    pub notifying: bool,
    pub write_type: Option<String>,
    pub descriptors: Vec<DescriptorInfo>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceInfo {
    pub path: String,
    pub uuid: String,
    pub name: Option<String>,
    pub primary: bool,
    pub handle: Option<u16>,
    pub characteristics: Vec<CharacteristicInfo>,
}

// ---------------------------------------------------------------------------
// Helpers: typed property access and path <-> id mapping
// ---------------------------------------------------------------------------

fn get<T: TryFrom<OwnedValue>>(props: &InterfaceMap, key: &str) -> Option<T> {
    props.get(key).and_then(|v| T::try_from(v.clone()).ok())
}

fn owned_str(value: &str) -> OwnedValue {
    OwnedValue::from(zbus::Str::from(value))
}

fn valid_address(address: &str) -> bool {
    let parts: Vec<&str> = address.split(':').collect();
    parts.len() == 6
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// `/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF` -> `("hci0", "AA:BB:CC:DD:EE:FF")`
pub fn parse_device_path(path: &str) -> Option<(String, String)> {
    let rest = path.strip_prefix("/org/bluez/")?;
    let (adapter, dev) = rest.split_once('/')?;
    if adapter.is_empty() {
        return None;
    }
    let addr = dev.strip_prefix("dev_")?;
    if addr.contains('/') {
        return None;
    }
    let address = addr.replace('_', ":");
    if !valid_address(&address) {
        return None;
    }
    Some((adapter.to_string(), address))
}

/// `hci0:AA:BB:CC:DD:EE:FF` -> `/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF`
pub fn device_object_path(id: &str) -> Option<String> {
    let (adapter, address) = id.split_once(':')?;
    if adapter.is_empty()
        || !adapter
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    if !valid_address(address) {
        return None;
    }
    Some(format!(
        "/org/bluez/{adapter}/dev_{}",
        address.to_ascii_uppercase().replace(':', "_")
    ))
}

/// Canonicalise a device id from a request (normalises address casing).
pub fn normalize_device_id(id: &str) -> Option<String> {
    let path = device_object_path(id)?;
    parse_device_path(&path).map(|(adapter, address)| format!("{adapter}:{address}"))
}

fn device_id_for_object_path(state: &Store, object_path: &str) -> Option<String> {
    {
        let snap = state.read_snapshot();
        if let Some(id) = snap
            .devices
            .values()
            .find(|d| object_path == d.path || object_path.starts_with(&format!("{}/", d.path)))
            .map(|d| d.id.clone())
        {
            return Some(id);
        }
    }
    // Fallback: derive from a GATT object path even if the device isn't in the snapshot.
    let current = state.adapter().map(|a| a.id);
    for marker in ["/service", "/char", "/desc"] {
        if let Some(idx) = object_path.find(marker) {
            return parse_device_path(&object_path[..idx])
                .filter(|(a, _)| current.as_deref() == Some(a.as_str()))
                .map(|(a, addr)| format!("{a}:{addr}"));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// GATT tree
// ---------------------------------------------------------------------------

fn object_order(handle: Option<u16>, path: &str, prefix: &str) -> (u16, u32, String) {
    let ordinal = path
        .rsplit('/')
        .next()
        .and_then(|seg| seg.strip_prefix(prefix))
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .unwrap_or(u32::MAX);
    (handle.unwrap_or(u16::MAX), ordinal, path.to_string())
}

fn non_empty(bytes: Vec<u8>) -> Option<String> {
    if bytes.is_empty() {
        None
    } else {
        Some(to_hex(&bytes))
    }
}

/// Build the service/characteristic/descriptor tree for one device from a BlueZ
/// `GetManagedObjects` snapshot.
pub fn build_gatt_tree(objects: &ManagedObjects, device_path: &str) -> Vec<ServiceInfo> {
    let mut services: HashMap<String, ServiceInfo> = HashMap::new();
    // (characteristic path, parent service path, info)
    let mut chars: Vec<(String, String, CharacteristicInfo)> = Vec::new();
    // (parent characteristic path, info)
    let mut descs: Vec<(String, DescriptorInfo)> = Vec::new();

    for (path, ifaces) in objects {
        let Some(p) = ifaces.get("org.bluez.GattService1") else {
            continue;
        };
        if get::<OwnedObjectPath>(p, "Device").map(|d| d.to_string()).as_deref()
            != Some(device_path)
        {
            continue;
        }
        let uuid = get::<String>(p, "UUID").unwrap_or_default();
        services.insert(
            path.to_string(),
            ServiceInfo {
                path: path.to_string(),
                name: uuid_names::name_for(&uuid).map(str::to_string),
                uuid,
                primary: get::<bool>(p, "Primary").unwrap_or(true),
                handle: get::<u16>(p, "Handle"),
                characteristics: Vec::new(),
            },
        );
    }

    for (path, ifaces) in objects {
        let Some(p) = ifaces.get("org.bluez.GattCharacteristic1") else {
            continue;
        };
        let Some(svc_path) = get::<OwnedObjectPath>(p, "Service").map(|s| s.to_string()) else {
            continue;
        };
        if !services.contains_key(&svc_path) {
            continue;
        }
        let uuid = get::<String>(p, "UUID").unwrap_or_default();
        chars.push((
            path.to_string(),
            svc_path,
            CharacteristicInfo {
                path: path.to_string(),
                name: uuid_names::name_for(&uuid).map(str::to_string),
                uuid,
                flags: get::<Vec<String>>(p, "Flags").unwrap_or_default(),
                handle: get::<u16>(p, "Handle"),
                value_hex: get::<Vec<u8>>(p, "Value").and_then(non_empty),
                notifying: get::<bool>(p, "Notifying").unwrap_or(false),
                write_type: get::<String>(p, "WriteType"),
                descriptors: Vec::new(),
            },
        ));
    }

    for (path, ifaces) in objects {
        let Some(p) = ifaces.get("org.bluez.GattDescriptor1") else {
            continue;
        };
        let Some(char_path) = get::<OwnedObjectPath>(p, "Characteristic").map(|c| c.to_string())
        else {
            continue;
        };
        if !chars.iter().any(|(cp, _, _)| *cp == char_path) {
            continue;
        }
        let uuid = get::<String>(p, "UUID").unwrap_or_default();
        descs.push((
            char_path,
            DescriptorInfo {
                path: path.to_string(),
                name: uuid_names::name_for(&uuid).map(str::to_string),
                uuid,
                flags: get::<Vec<String>>(p, "Flags").unwrap_or_default(),
                handle: get::<u16>(p, "Handle"),
                value_hex: get::<Vec<u8>>(p, "Value").and_then(non_empty),
            },
        ));
    }

    for (char_path, desc) in descs {
        if let Some((_, _, ch)) = chars.iter_mut().find(|(cp, _, _)| *cp == char_path) {
            ch.descriptors.push(desc);
        }
    }

    for (_, svc_path, ch) in chars {
        if let Some(svc) = services.get_mut(&svc_path) {
            svc.characteristics.push(ch);
        }
    }

    let mut list: Vec<ServiceInfo> = services.into_values().collect();
    list.sort_by(|a, b| {
        object_order(a.handle, &a.path, "service").cmp(&object_order(b.handle, &b.path, "service"))
    });
    for svc in &mut list {
        svc.characteristics.sort_by(|a, b| {
            object_order(a.handle, &a.path, "char").cmp(&object_order(b.handle, &b.path, "char"))
        });
        for ch in &mut svc.characteristics {
            ch.descriptors.sort_by(|a, b| {
                object_order(a.handle, &a.path, "desc").cmp(&object_order(b.handle, &b.path, "desc"))
            });
        }
    }
    list
}

pub async fn fetch_gatt_tree(
    conn: &Connection,
    device_path: &str,
) -> Result<Vec<ServiceInfo>, ApiError> {
    let objects = get_managed_objects(conn)
        .await
        .map_err(|e| zbus_error("Could not load GATT services", e))?;
    Ok(build_gatt_tree(&objects, device_path))
}

// ---------------------------------------------------------------------------
// Adapter / discovery / device operations
// ---------------------------------------------------------------------------

pub async fn set_power(state: &AppState, powered: bool) -> Result<(), ApiError> {
    let adapter = state
        .adapter()
        .ok_or_else(|| ApiError::not_found("No Bluetooth adapter found"))?;
    let value = OwnedValue::from(powered);
    state
        .conn
        .call_method(
            Some("org.bluez"),
            adapter.path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &("org.bluez.Adapter1", "Powered", value),
        )
        .await
        .map(|_| ())
        .map_err(|e| {
            zbus_error(
                if powered {
                    "Could not power on the adapter"
                } else {
                    "Could not power off the adapter"
                },
                e,
            )
        })
}

pub async fn start_scan(state: &AppState) -> Result<(), ApiError> {
    let adapter = state
        .adapter()
        .ok_or_else(|| ApiError::not_found("No Bluetooth adapter found"))?;
    let proxy = adapter_proxy(&state.conn, &adapter.path)
        .await
        .map_err(|e| zbus_error("Could not access the Bluetooth adapter", e))?;

    let mut filter: HashMap<String, OwnedValue> = HashMap::new();
    filter.insert("Transport".into(), owned_str("le"));
    filter.insert("DuplicateData".into(), OwnedValue::from(true));
    // Not being able to set the filter is not fatal: scanning may still work.
    if let Err(e) = proxy.set_discovery_filter(filter).await {
        tracing::warn!("SetDiscoveryFilter failed: {e}");
    }

    match proxy.start_discovery().await {
        Ok(()) => Ok(()),
        Err(e) if method_error_name(&e).as_deref() == Some("org.bluez.Error.InProgress") => Ok(()),
        Err(e) => Err(zbus_error("Could not start scanning", e)),
    }
}

pub async fn stop_scan(state: &AppState) -> Result<(), ApiError> {
    let Some(adapter) = state.adapter() else {
        return Err(ApiError::not_found("No Bluetooth adapter found"));
    };
    let proxy = adapter_proxy(&state.conn, &adapter.path)
        .await
        .map_err(|e| zbus_error("Could not access the Bluetooth adapter", e))?;
    match proxy.stop_discovery().await {
        Ok(()) => Ok(()),
        Err(e)
            if is_no_discovery_started(&e)
                || method_error_name(&e).as_deref() == Some("org.bluez.Error.NotReady") =>
        {
            Ok(())
        }
        Err(e) => Err(zbus_error("Could not stop scanning", e)),
    }
}

fn method_error_name(err: &zbus::Error) -> Option<String> {
    match err {
        zbus::Error::MethodError(name, _, _) => Some(name.to_string()),
        _ => None,
    }
}

fn method_error_detail(err: &zbus::Error) -> String {
    match err {
        zbus::Error::MethodError(_, detail, _) => detail.clone().unwrap_or_default(),
        _ => String::new(),
    }
}

fn is_no_discovery_started(err: &zbus::Error) -> bool {
    let name = method_error_name(err).unwrap_or_default();
    let detail = method_error_detail(err).to_ascii_lowercase();
    name == "org.bluez.Error.Failed"
        && (detail.contains("no discovery started") || detail.contains("not discovering"))
}

fn set_device_connected(state: &Store, device: &DeviceInfo, connected: bool) {
    let updated = {
        let mut snap = state.write_snapshot();
        match snap.devices.get_mut(&device.id) {
            Some(existing) => {
                existing.connected = connected;
                Some(existing.clone())
            }
            None => None,
        }
    };
    if let Some(device) = updated {
        state.publish(ServerEvent::Device { device });
    }
}

pub async fn connect_device(state: &AppState, id: &str) -> Result<(), ApiError> {
    let id = normalize_device_id(id).ok_or_else(|| ApiError::bad_request("Invalid device id"))?;
    let device = state
        .device(&id)
        .ok_or_else(|| ApiError::not_found(format!("Unknown device: {id}")))?;
    let proxy = device_proxy(&state.conn, &device.path)
        .await
        .map_err(|e| zbus_error("Could not access the device", e))?;
    match timeout(Duration::from_secs(45), proxy.connect()).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) if is_already_connected(&e) => {}
        Ok(Err(e)) => return Err(zbus_error("Connection failed", e)),
        Err(_) => {
            return Err(ApiError::gateway_timeout(
                "Connection timed out after 45 seconds. The device may be out of range or not advertising.",
            ))
        }
    }
    set_device_connected(state, &device, true);
    Ok(())
}

pub async fn disconnect_device(state: &AppState, id: &str) -> Result<(), ApiError> {
    let id = normalize_device_id(id).ok_or_else(|| ApiError::bad_request("Invalid device id"))?;
    let device = state
        .device(&id)
        .ok_or_else(|| ApiError::not_found(format!("Unknown device: {id}")))?;
    let proxy = device_proxy(&state.conn, &device.path)
        .await
        .map_err(|e| zbus_error("Could not access the device", e))?;
    match timeout(Duration::from_secs(20), proxy.disconnect()).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) if is_not_connected(&e) => {}
        Ok(Err(e)) => return Err(zbus_error("Disconnect failed", e)),
        Err(_) => return Err(ApiError::gateway_timeout("Disconnect timed out")),
    }
    set_device_connected(state, &device, false);
    Ok(())
}

pub async fn pair_device(state: &AppState, id: &str) -> Result<(), ApiError> {
    let id = normalize_device_id(id).ok_or_else(|| ApiError::bad_request("Invalid device id"))?;
    let device = state
        .device(&id)
        .ok_or_else(|| ApiError::not_found(format!("Unknown device: {id}")))?;
    if device.paired {
        return Ok(());
    }
    let _pairing = state
        .begin_pairing()
        .ok_or_else(|| ApiError::conflict("Pairing already in progress"))?;
    let proxy = device_proxy(&state.conn, &device.path)
        .await
        .map_err(|e| zbus_error("Could not access the device", e))?;
    match timeout(Duration::from_secs(60), proxy.pair()).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) if is_already_paired(&e) => Ok(()),
        Ok(Err(e)) => Err(zbus_error("Pairing failed", e)),
        Err(_) => Err(ApiError::gateway_timeout("Pairing timed out after 60 seconds")),
    }
}

fn is_already_connected(err: &zbus::Error) -> bool {
    matches!(
        method_error_name(err).as_deref(),
        Some("org.bluez.Error.AlreadyConnected")
    )
}

fn is_not_connected(err: &zbus::Error) -> bool {
    match method_error_name(err).as_deref() {
        Some("org.bluez.Error.NotConnected") => true,
        Some("org.bluez.Error.Failed") => method_error_detail(err)
            .to_ascii_lowercase()
            .contains("not connected"),
        _ => false,
    }
}

fn is_already_paired(err: &zbus::Error) -> bool {
    matches!(
        method_error_name(err).as_deref(),
        Some("org.bluez.Error.AlreadyExists") | Some("org.bluez.Error.AlreadyPaired")
    )
}

// ---------------------------------------------------------------------------
// GATT operations
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GattKind {
    Characteristic,
    Descriptor,
}

pub fn validate_gatt_path(path: &str, kind: GattKind) -> Result<(), ApiError> {
    let invalid = || ApiError::bad_request("Invalid GATT object path");
    let Some(rest) = path.strip_prefix("/org/bluez/") else {
        return Err(invalid());
    };
    let segments: Vec<&str> = rest.split('/').collect();
    if segments
        .iter()
        .any(|s| s.is_empty() || !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    {
        return Err(invalid());
    }
    let expected_len = match kind {
        GattKind::Characteristic => 4,
        GattKind::Descriptor => 5,
    };
    if segments.len() != expected_len
        || !segments[1].starts_with("dev_")
        || !segments[2].starts_with("service")
        || !segments[3].starts_with("char")
    {
        return Err(invalid());
    }
    if kind == GattKind::Descriptor && !segments[4].starts_with("desc") {
        return Err(invalid());
    }
    Ok(())
}

pub async fn read_gatt(
    state: &AppState,
    kind: GattKind,
    path: &str,
) -> Result<Vec<u8>, ApiError> {
    validate_gatt_path(path, kind)?;
    let timed_out = || ApiError::gateway_timeout("Read timed out after 15 seconds");
    match kind {
        GattKind::Characteristic => {
            let proxy = char_proxy(&state.conn, path)
                .await
                .map_err(|e| zbus_error("Read failed", e))?;
            match timeout(Duration::from_secs(15), proxy.read_value(HashMap::new())).await {
                Ok(Ok(bytes)) => Ok(bytes),
                Ok(Err(e)) => Err(zbus_error("Read failed", e)),
                Err(_) => Err(timed_out()),
            }
        }
        GattKind::Descriptor => {
            let proxy = desc_proxy(&state.conn, path)
                .await
                .map_err(|e| zbus_error("Read failed", e))?;
            match timeout(Duration::from_secs(15), proxy.read_value(HashMap::new())).await {
                Ok(Ok(bytes)) => Ok(bytes),
                Ok(Err(e)) => Err(zbus_error("Read failed", e)),
                Err(_) => Err(timed_out()),
            }
        }
    }
}

pub async fn write_gatt(
    state: &AppState,
    kind: GattKind,
    path: &str,
    value: Vec<u8>,
    write_type: Option<&str>,
) -> Result<(), ApiError> {
    validate_gatt_path(path, kind)?;
    let write_type = write_type.unwrap_or("request");
    if write_type != "request" && write_type != "command" {
        return Err(ApiError::bad_request(
            "writeType must be \"request\" or \"command\"",
        ));
    }

    let timed_out = || ApiError::gateway_timeout("Write timed out after 15 seconds");
    match kind {
        GattKind::Characteristic => {
            let mut options: HashMap<String, OwnedValue> = HashMap::new();
            options.insert("type".into(), owned_str(write_type));
            let proxy = char_proxy(&state.conn, path)
                .await
                .map_err(|e| zbus_error("Write failed", e))?;
            match timeout(Duration::from_secs(15), proxy.write_value(value, options)).await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(e)) => Err(zbus_error("Write failed", e)),
                Err(_) => Err(timed_out()),
            }
        }
        GattKind::Descriptor => {
            let proxy = desc_proxy(&state.conn, path)
                .await
                .map_err(|e| zbus_error("Write failed", e))?;
            match timeout(
                Duration::from_secs(15),
                proxy.write_value(value, HashMap::new()),
            )
            .await
            {
                Ok(Ok(())) => Ok(()),
                Ok(Err(e)) => Err(zbus_error("Write failed", e)),
                Err(_) => Err(timed_out()),
            }
        }
    }
}

pub async fn set_notify(state: &AppState, path: &str, enable: bool) -> Result<(), ApiError> {
    validate_gatt_path(path, GattKind::Characteristic)?;
    let proxy = char_proxy(&state.conn, path)
        .await
        .map_err(|e| zbus_error("Could not access the characteristic", e))?;
    let future = async {
        if enable {
            proxy.start_notify().await
        } else {
            proxy.stop_notify().await
        }
    };
    match timeout(Duration::from_secs(15), future).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) if enable && method_error_name(&e).as_deref() == Some("org.bluez.Error.InProgress") => Ok(()),
        Ok(Err(e)) if !enable && is_not_notifying(&e) => Ok(()),
        Ok(Err(e)) => Err(zbus_error(
            if enable {
                "Could not enable notifications"
            } else {
                "Could not disable notifications"
            },
            e,
        )),
        Err(_) => Err(ApiError::gateway_timeout(
            "Notification request timed out after 15 seconds",
        )),
    }
}

fn is_not_notifying(err: &zbus::Error) -> bool {
    let detail = method_error_detail(err).to_ascii_lowercase();
    detail.contains("not notifying") || detail.contains("not enabled")
}

// ---------------------------------------------------------------------------
// Event loop: mirror BlueZ state into the snapshot and fan out SSE events
// ---------------------------------------------------------------------------

pub async fn start_event_loop(state: &AppState) -> zbus::Result<()> {
    // Subscribe to signals *before* reading the initial snapshot so no change can slip through.
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.bluez")
        .path_namespace("/org/bluez")
        .build()?;
    let mut stream = MessageStream::for_match_rule(
        rule,
        &state.conn,
        NonZeroUsize::new(2048),
    )
    .await?;

    match load_initial(&state.conn, state).await {
        Ok(count) => tracing::info!("Loaded BlueZ state ({count} device(s))"),
        Err(e) => tracing::warn!("Could not load initial BlueZ state: {e}"),
    }

    let loop_state = state.clone();
    tokio::spawn(async move {
        while let Some(item) = stream.next().await {
            match item {
                Ok(msg) => handle_signal(&loop_state, &msg),
                Err(e) => tracing::warn!("D-Bus signal stream error: {e}"),
            }
        }
        tracing::warn!("BlueZ signal stream ended");
    });
    Ok(())
}

fn adapter_sort_key(adapter: &AdapterInfo) -> (u8, u32, &str) {
    match adapter
        .id
        .strip_prefix("hci")
        .and_then(|number| number.parse::<u32>().ok())
    {
        Some(number) => (0, number, adapter.path.as_str()),
        None => (1, 0, adapter.path.as_str()),
    }
}

fn sort_adapters(adapters: &mut [AdapterInfo]) {
    adapters.sort_by(|a, b| adapter_sort_key(a).cmp(&adapter_sort_key(b)));
}

/// Keeps the current adapter while it is still known, otherwise picks the
/// preferred candidate: lowest numeric `hciN`, then other adapters by path.
fn select_adapter(adapters: &[AdapterInfo], current: Option<&AdapterInfo>) -> Option<AdapterInfo> {
    current
        .and_then(|cur| adapters.iter().find(|a| a.path == cur.path))
        .or_else(|| adapters.iter().min_by(|a, b| adapter_sort_key(a).cmp(&adapter_sort_key(b))))
        .cloned()
}

async fn load_initial(conn: &Connection, state: &AppState) -> zbus::Result<usize> {
    let objects = get_managed_objects(conn).await?;
    let now = now_ms();
    let mut adapters: Vec<AdapterInfo> = Vec::new();
    let mut devices: Vec<DeviceInfo> = Vec::new();

    for (path, ifaces) in &objects {
        let path = path.as_str();
        if let Some(props) = ifaces.get("org.bluez.Adapter1") {
            adapters.push(AdapterInfo::from_props(path, props));
        }
        if let Some(props) = ifaces.get("org.bluez.Device1") {
            if let Some(device) = DeviceInfo::from_props(path, props, now) {
                devices.push(device);
            }
        }
    }

    sort_adapters(&mut adapters);
    let count = devices.len();

    let mut snap = state.write_snapshot();
    let adapter = select_adapter(&adapters, snap.adapter.as_ref());
    snap.devices = devices
        .into_iter()
        .filter(|d| adapter.as_ref().map(|a| a.id == d.adapter).unwrap_or(false))
        .map(|d| (d.id.clone(), d))
        .collect();
    snap.adapters = adapters;
    snap.adapter = adapter;
    Ok(count)
}

fn handle_signal(state: &Store, msg: &zbus::Message) {
    let header = msg.header();
    let Some(member) = header.member().map(|m| m.to_string()) else {
        return;
    };
    let Some(path) = header.path().map(|p| p.to_string()) else {
        return;
    };

    match member.as_str() {
        "PropertiesChanged" => {
            let Ok((interface, changed, invalidated)) =
                msg.body()
                    .deserialize::<(String, InterfaceMap, Vec<String>)>()
            else {
                return;
            };
            handle_properties_changed(state, &interface, &path, &changed, &invalidated);
        }
        "InterfacesAdded" => {
            let Ok((object_path, interfaces)) =
                msg.body()
                    .deserialize::<(OwnedObjectPath, HashMap<String, InterfaceMap>)>()
            else {
                return;
            };
            handle_interfaces_added(state, object_path.as_str(), &interfaces);
        }
        "InterfacesRemoved" => {
            let Ok((object_path, interfaces)) =
                msg.body()
                    .deserialize::<(OwnedObjectPath, Vec<String>)>()
            else {
                return;
            };
            handle_interfaces_removed(state, object_path.as_str(), &interfaces);
        }
        _ => {}
    }
}

fn handle_properties_changed(
    state: &Store,
    interface: &str,
    path: &str,
    changed: &InterfaceMap,
    invalidated: &[String],
) {
    match interface {
        "org.bluez.Adapter1" => update_adapter(state, path, changed, invalidated),
        "org.bluez.Device1" => update_device(state, path, changed, invalidated),
        "org.bluez.GattCharacteristic1" | "org.bluez.GattDescriptor1" => {
            handle_gatt_props(state, interface, path, changed)
        }
        _ => {}
    }
}

fn update_adapter(state: &Store, path: &str, changed: &InterfaceMap, invalidated: &[String]) {
    let (is_active, adapter) = {
        let mut snap = state.write_snapshot();
        let Some(known) = snap.adapters.iter_mut().find(|a| a.path == path) else {
            return;
        };
        known.apply_props(changed, invalidated);
        let adapter = known.clone();
        let is_active = snap.adapter.as_ref().is_some_and(|a| a.path == path);
        if is_active {
            snap.adapter = Some(adapter.clone());
        }
        (is_active, adapter)
    };
    if is_active {
        state.publish(ServerEvent::Adapter {
            adapter: Some(adapter),
        });
    }
}

fn update_device(state: &Store, path: &str, changed: &InterfaceMap, invalidated: &[String]) {
    let now = now_ms();
    let mut snap = state.write_snapshot();
    let device = if let Some(existing) = snap.devices.values().find(|d| d.path == path).cloned() {
        let mut d = existing;
        d.apply_props(changed, invalidated, now);
        d
    } else {
        match DeviceInfo::from_props(path, &InterfaceMap::new(), now) {
            Some(mut d) => {
                d.apply_props(changed, invalidated, now);
                d
            }
            None => return,
        }
    };
    if snap.adapter.as_ref().map(|a| a.id != device.adapter).unwrap_or(true) {
        return;
    }
    snap.devices.insert(device.id.clone(), device.clone());
    drop(snap);
    state.publish(ServerEvent::Device { device });
}

fn handle_gatt_props(state: &Store, interface: &str, path: &str, changed: &InterfaceMap) {
    let Some(device_id) = device_id_for_object_path(state, path) else {
        return;
    };

    if let Some(value) = changed.get("Value") {
        if let Ok(bytes) = Vec::<u8>::try_from(value.clone()) {
            state.publish(ServerEvent::GattValue {
                device_id: device_id.clone(),
                path: path.to_string(),
                value: to_hex(&bytes),
                timestamp: now_ms(),
            });
        }
    }

    if interface == "org.bluez.GattCharacteristic1" {
        if let Some(value) = changed.get("Notifying") {
            if let Ok(notifying) = bool::try_from(value.clone()) {
                state.publish(ServerEvent::GattProps {
                    device_id,
                    path: path.to_string(),
                    notifying,
                });
            }
        }
    }
}

fn handle_interfaces_added(
    state: &Store,
    path: &str,
    interfaces: &HashMap<String, InterfaceMap>,
) {
    let now = now_ms();

    if let Some(props) = interfaces.get("org.bluez.Adapter1") {
        let adapter = AdapterInfo::from_props(path, props);
        let (selected, publish) = {
            let mut snap = state.write_snapshot();
            if let Some(known) = snap.adapters.iter_mut().find(|a| a.path == path) {
                *known = adapter;
            } else {
                snap.adapters.push(adapter);
            }
            sort_adapters(&mut snap.adapters);
            let previous = snap.adapter.clone();
            let selected = select_adapter(&snap.adapters, previous.as_ref());
            let publish = selected.as_ref().is_some_and(|s| {
                s.path == path || previous.as_ref().is_some_and(|p| p.path != s.path)
            });
            snap.adapter = selected.clone();
            (selected, publish)
        };
        if publish {
            state.publish(ServerEvent::Adapter { adapter: selected });
        }
        return;
    }

    if let Some(props) = interfaces.get("org.bluez.Device1") {
        let mut snap = state.write_snapshot();
        let existing = snap.devices.values().find(|d| d.path == path).cloned();
        let device = match existing {
            Some(mut d) => {
                d.apply_props(props, &[], now);
                d
            }
            None => match DeviceInfo::from_props(path, props, now) {
                Some(d) => d,
                None => return,
            },
        };
        if snap.adapter.as_ref().map(|a| a.id != device.adapter).unwrap_or(true) {
            return;
        }
        snap.devices.insert(device.id.clone(), device.clone());
        drop(snap);
        state.publish(ServerEvent::Device { device });
        return;
    }

    if interfaces.keys().any(|k| k.starts_with("org.bluez.Gatt")) {
        if let Some(device_id) = device_id_for_object_path(state, path) {
            state.publish(ServerEvent::GattChanged { device_id });
        }
    }
}

fn handle_interfaces_removed(state: &Store, path: &str, interfaces: &[String]) {
    if interfaces.iter().any(|i| i == "org.bluez.Device1") {
        let removed = {
            let mut snap = state.write_snapshot();
            let id = snap
                .devices
                .values()
                .find(|d| d.path == path)
                .map(|d| d.id.clone());
            id.and_then(|id| snap.devices.remove(&id).map(|d| d.id))
        };
        if let Some(id) = removed {
            state.publish(ServerEvent::DeviceRemoved { id });
        }
        return;
    }

    if interfaces.iter().any(|i| i == "org.bluez.Adapter1") {
        let outcome = {
            let mut snap = state.write_snapshot();
            let previous = snap.adapter.clone();
            snap.adapters.retain(|a| a.path != path);
            match previous.filter(|a| a.path == path) {
                Some(removed_adapter) => {
                    let next = select_adapter(&snap.adapters, None);
                    snap.adapter = next.clone();
                    let mut ids: Vec<String> = snap
                        .devices
                        .values()
                        .filter(|d| d.adapter == removed_adapter.id)
                        .map(|d| d.id.clone())
                        .collect();
                    ids.sort();
                    for id in &ids {
                        snap.devices.remove(id);
                    }
                    Some((next, ids))
                }
                None => None,
            }
        };
        if let Some((adapter, removed)) = outcome {
            state.publish(ServerEvent::Adapter { adapter });
            for id in removed {
                state.publish(ServerEvent::DeviceRemoved { id });
            }
        }
        return;
    }

    if interfaces.iter().any(|k| k.starts_with("org.bluez.Gatt")) {
        if let Some(device_id) = device_id_for_object_path(state, path) {
            state.publish(ServerEvent::GattChanged { device_id });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_device_paths_and_ids() {
        let path = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF";
        assert_eq!(
            parse_device_path(path),
            Some(("hci0".to_string(), "AA:BB:CC:DD:EE:FF".to_string()))
        );
        assert_eq!(
            device_object_path("hci0:AA:BB:CC:DD:EE:FF").as_deref(),
            Some(path)
        );
        assert_eq!(
            normalize_device_id("hci0:aa:bb:cc:dd:ee:ff").as_deref(),
            Some("hci0:AA:BB:CC:DD:EE:FF")
        );
        assert_eq!(parse_device_path("/org/bluez/hci0/dev_ZZ"), None);
        assert_eq!(device_object_path("hci0:../../etc"), None);
        assert_eq!(device_object_path("hci0;rm:AA:BB:CC:DD:EE:FF"), None);
    }

    #[test]
    fn only_treats_not_connected_failures_as_disconnected() {
        let err = |name: &str, detail: &str| {
            zbus::Error::MethodError(
                name.try_into().unwrap(),
                Some(detail.to_string()),
                zbus::Message::method_call("/", "Disconnect")
                    .build(&())
                    .unwrap(),
            )
        };
        assert!(is_not_connected(&err("org.bluez.Error.NotConnected", "")));
        assert!(is_not_connected(&err(
            "org.bluez.Error.Failed",
            "Not connected"
        )));
        assert!(!is_not_connected(&err(
            "org.bluez.Error.Failed",
            "Operation already in progress"
        )));
        assert!(!is_not_connected(&err("org.bluez.Error.Busy", "")));
    }

    #[test]
    fn validates_gatt_paths() {
        let ch = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/service0010/char0011";
        let desc = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/service0010/char0011/desc0012";
        assert!(validate_gatt_path(ch, GattKind::Characteristic).is_ok());
        assert!(validate_gatt_path(desc, GattKind::Descriptor).is_ok());
        assert!(validate_gatt_path(desc, GattKind::Characteristic).is_err());
        assert!(validate_gatt_path(ch, GattKind::Descriptor).is_err());
        assert!(validate_gatt_path("/org/bluez/hci0/../../evil", GattKind::Characteristic).is_err());
        assert!(validate_gatt_path("", GattKind::Characteristic).is_err());
        assert!(validate_gatt_path("/org/bluezX/hci0/char0001", GattKind::Characteristic).is_err());
        assert!(validate_gatt_path("/org/bluez/hci0/char0001/", GattKind::Characteristic).is_err());
        assert!(validate_gatt_path(
            "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/service0010/char0011/desc0012",
            GattKind::Characteristic
        )
        .is_err());
        assert!(validate_gatt_path(
            "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/service0010/char0011/char0012",
            GattKind::Descriptor
        )
        .is_err());
        assert!(validate_gatt_path(
            "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/service0010/char0011/char0012",
            GattKind::Characteristic
        )
        .is_err());
        assert!(validate_gatt_path("/org/bluez/hci0/desc1", GattKind::Descriptor).is_err());
    }

    // -----------------------------------------------------------------------
    // Shared test fixtures
    // -----------------------------------------------------------------------

    const ADAPTER_PATH: &str = "/org/bluez/hci0";
    const DEVICE_PATH: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF";
    const DEVICE_ID: &str = "hci0:AA:BB:CC:DD:EE:FF";
    const OTHER_DEVICE_PATH: &str = "/org/bluez/hci0/dev_11_22_33_44_55_66";
    const OTHER_DEVICE_ID: &str = "hci0:11:22:33:44:55:66";
    const BATTERY_SERVICE: &str = "0000180f-0000-1000-8000-00805f9b34fb";
    const DEVICE_INFO_SERVICE: &str = "0000180a-0000-1000-8000-00805f9b34fb";
    const BATTERY_LEVEL_CHAR: &str = "00002a19-0000-1000-8000-00805f9b34fb";
    const MANUFACTURER_CHAR: &str = "00002a29-0000-1000-8000-00805f9b34fb";
    const CCC_DESC: &str = "00002902-0000-1000-8000-00805f9b34fb";

    fn props<const N: usize>(entries: [(&str, OwnedValue); N]) -> InterfaceMap {
        entries
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect()
    }

    fn v_u8s(bytes: &[u8]) -> OwnedValue {
        OwnedValue::try_from(Value::from(bytes.to_vec())).unwrap()
    }

    fn v_strings(items: &[&str]) -> OwnedValue {
        OwnedValue::try_from(Value::from(
            items.iter().map(|s| s.to_string()).collect::<Vec<String>>(),
        ))
        .unwrap()
    }

    fn v_path(path: &str) -> OwnedValue {
        OwnedValue::try_from(Value::from(
            zbus::ObjectPath::try_from(path).unwrap(),
        ))
        .unwrap()
    }

    fn obj_path(path: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(path).unwrap()
    }

    fn merr(name: &str, detail: &str) -> zbus::Error {
        zbus::Error::MethodError(
            name.try_into().unwrap(),
            if detail.is_empty() {
                None
            } else {
                Some(detail.to_string())
            },
            zbus::Message::method_call("/", "Op").build(&()).unwrap(),
        )
    }

    fn adapter_props() -> InterfaceMap {
        props([
            ("Address", owned_str("00:11:22:33:44:55")),
            ("AddressType", owned_str("public")),
            ("Name", owned_str("host")),
            ("Alias", owned_str("My Host")),
            ("Powered", OwnedValue::from(true)),
            ("Discovering", OwnedValue::from(false)),
            ("Discoverable", OwnedValue::from(false)),
            ("Pairable", OwnedValue::from(true)),
        ])
    }

    fn seeded_store() -> Store {
        let store = Store::new();
        {
            let mut snap = store.write_snapshot();
            let adapter = AdapterInfo::from_props(ADAPTER_PATH, &adapter_props());
            snap.adapters = vec![adapter.clone()];
            snap.adapter = Some(adapter);
            snap.devices.insert(
                DEVICE_ID.to_string(),
                DeviceInfo::from_props(DEVICE_PATH, &InterfaceMap::new(), 100).unwrap(),
            );
        }
        store
    }

    fn drain(rx: &mut tokio::sync::broadcast::Receiver<ServerEvent>) -> Vec<ServerEvent> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    fn properties_changed(
        path: &str,
        interface: &str,
        changed: InterfaceMap,
        invalidated: &[&str],
    ) -> zbus::Message {
        zbus::Message::signal(
            path,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
        )
        .build(&(
            interface.to_string(),
            changed,
            invalidated
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<String>>(),
        ))
        .unwrap()
    }

    fn interfaces_added(path: &str, interfaces: HashMap<String, InterfaceMap>) -> zbus::Message {
        zbus::Message::signal(
            "/",
            "org.freedesktop.DBus.ObjectManager",
            "InterfacesAdded",
        )
        .build(&(obj_path(path), interfaces))
        .unwrap()
    }

    fn interfaces_removed(path: &str, interfaces: &[&str]) -> zbus::Message {
        zbus::Message::signal(
            "/",
            "org.freedesktop.DBus.ObjectManager",
            "InterfacesRemoved",
        )
        .build(&(
            obj_path(path),
            interfaces
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<String>>(),
        ))
        .unwrap()
    }

    // -----------------------------------------------------------------------
    // Path, id and GATT path helpers
    // -----------------------------------------------------------------------

    #[test]
    fn parses_only_well_formed_device_paths() {
        assert_eq!(parse_device_path(DEVICE_PATH), Some(("hci0".into(), "AA:BB:CC:DD:EE:FF".into())));
        assert_eq!(parse_device_path("/org/bluez/hci1/dev_00_11_22_33_44_55"), Some(("hci1".into(), "00:11:22:33:44:55".into())));
        for bad in [
            "",
            "/org/bluez/",
            "/org/bluez/hci0",
            "/org/bluez/hci0/dev_AA_BB_CC_DD_EE",
            "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF_00",
            "/org/bluez/hci0/dev_GG_BB_CC_DD_EE_FF",
            "/org/bluez/hci0/foo_AA_BB_CC_DD_EE_FF",
            "/org/bluez//dev_AA_BB_CC_DD_EE_FF",
            "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/extra",
            "/other/bluez/hci0/dev_AA_BB_CC_DD_EE_FF",
        ] {
            assert_eq!(parse_device_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn builds_device_paths_from_ids() {
        assert_eq!(device_object_path("hci0:aa:bb:cc:dd:ee:ff").as_deref(), Some(DEVICE_PATH));
        assert_eq!(device_object_path("hci1:00:11:22:33:44:55").as_deref(), Some("/org/bluez/hci1/dev_00_11_22_33_44_55"));
        assert_eq!(normalize_device_id("hci0:aa:bb:cc:dd:ee:ff").as_deref(), Some(DEVICE_ID));
        assert_eq!(normalize_device_id("hci0:AA:BB:CC:DD:EE:FF").as_deref(), Some(DEVICE_ID));
        for bad in [
            "",
            "hci0",
            ":AA:BB:CC:DD:EE:FF",
            "hci0:",
            "hci-0:AA:BB:CC:DD:EE:FF",
            "hci0:AA:BB:CC:DD:EE:FF:00",
            "hci0:AA:BB:CC:DD:EE:GG",
            "hci0:AA_BB_CC_DD_EE_FF",
            "hci0:aa:bb:cc:dd:ee:ff/../../etc",
            "hci0:AA:BB:CC:DD:EE:FF\n",
        ] {
            assert_eq!(device_object_path(bad), None, "{bad:?}");
            assert_eq!(normalize_device_id(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn gatt_kind_is_deserialised_from_lowercase_names() {
        assert_eq!(serde_json::from_str::<GattKind>("\"characteristic\"").unwrap(), GattKind::Characteristic);
        assert_eq!(serde_json::from_str::<GattKind>("\"descriptor\"").unwrap(), GattKind::Descriptor);
        assert!(serde_json::from_str::<GattKind>("\"Characteristic\"").is_err());
        assert!(serde_json::from_str::<GattKind>("\"service\"").is_err());
    }

    #[test]
    fn validates_addresses_and_typed_property_lookups() {
        assert!(valid_address("AA:BB:CC:DD:EE:FF"));
        assert!(valid_address("00:00:00:00:00:00"));
        assert!(!valid_address("AA:BB:CC:DD:EE"));
        assert!(!valid_address("AA:BB:CC:DD:EE:FF:00"));
        assert!(!valid_address("AA:BB:CC:DD:EE:GG"));
        assert!(!valid_address("AA-BB-CC-DD-EE-FF"));
        assert!(!valid_address(" AA:BB:CC:DD:EE:FF"));

        let map = props([
            ("Name", owned_str("Sensor")),
            ("RSSI", OwnedValue::from(-60i16)),
            ("Powered", OwnedValue::from(true)),
        ]);
        assert_eq!(get::<String>(&map, "Name").as_deref(), Some("Sensor"));
        assert_eq!(get::<i16>(&map, "RSSI"), Some(-60));
        assert_eq!(get::<bool>(&map, "Powered"), Some(true));
        assert_eq!(get::<String>(&map, "RSSI"), None, "wrong type must be ignored");
        assert_eq!(get::<u16>(&map, "Missing"), None);
        assert_eq!(owned_str("abc"), owned_str("abc"));
    }

    #[test]
    fn orders_objects_by_handle_then_path_ordinal() {
        assert_eq!(
            object_order(Some(0x0010), "/x/service0099", "service"),
            (0x0010, 0x99, "/x/service0099".to_string())
        );
        assert_eq!(
            object_order(None, "/x/service0010", "service"),
            (u16::MAX, 0x10, "/x/service0010".to_string())
        );
        assert_eq!(
            object_order(None, "/x/serviceZZZZ", "service"),
            (u16::MAX, u32::MAX, "/x/serviceZZZZ".to_string())
        );
        assert!(object_order(Some(1), "/x/service0010", "service") < object_order(None, "/x/service0001", "service"));
        assert!(object_order(None, "/x/service0002", "service") < object_order(None, "/x/service0010", "service"));
    }

    #[test]
    fn non_empty_formats_only_non_empty_values() {
        assert_eq!(non_empty(Vec::new()), None);
        assert_eq!(non_empty(vec![0x0a, 0xff]), Some("0AFF".to_string()));
    }

    #[test]
    fn maps_object_paths_to_device_ids() {
        let store = seeded_store();
        assert_eq!(device_id_for_object_path(&store, DEVICE_PATH).as_deref(), Some(DEVICE_ID));
        assert_eq!(
            device_id_for_object_path(&store, &format!("{DEVICE_PATH}/service0010")).as_deref(),
            Some(DEVICE_ID)
        );
        assert_eq!(
            device_id_for_object_path(&store, &format!("{DEVICE_PATH}/service0010/char0011/desc0012")).as_deref(),
            Some(DEVICE_ID)
        );
        // Fallback derives the id from the GATT path even when the device is not in the snapshot.
        assert_eq!(
            device_id_for_object_path(&store, &format!("{OTHER_DEVICE_PATH}/service0001/char0002")).as_deref(),
            Some(OTHER_DEVICE_ID)
        );
        assert_eq!(device_id_for_object_path(&store, ADAPTER_PATH), None);
        assert_eq!(device_id_for_object_path(&store, "/org/bluez/hci0/garbage"), None);
    }

    // -----------------------------------------------------------------------
    // AdapterInfo / DeviceInfo property mirroring
    // -----------------------------------------------------------------------

    #[test]
    fn adapter_info_from_props_populates_every_field() {
        let info = AdapterInfo::from_props(ADAPTER_PATH, &adapter_props());
        assert_eq!(info.id, "hci0");
        assert_eq!(info.path, ADAPTER_PATH);
        assert_eq!(info.address, "00:11:22:33:44:55");
        assert_eq!(info.address_type, "public");
        assert_eq!(info.name.as_deref(), Some("host"));
        assert_eq!(info.alias.as_deref(), Some("My Host"));
        assert!(info.powered);
        assert!(!info.discovering);
        assert!(!info.discoverable);
        assert!(info.pairable);
    }

    #[test]
    fn adapter_info_defaults_when_properties_are_missing() {
        let info = AdapterInfo::from_props("/org/bluez/hci1", &InterfaceMap::new());
        assert_eq!(info.id, "hci1");
        assert_eq!(info.address, "");
        assert_eq!(info.address_type, "public");
        assert_eq!(info.name, None);
        assert_eq!(info.alias, None);
        assert!(!info.powered);
        assert!(!info.discovering);
        assert!(!info.discoverable);
        assert!(!info.pairable);
    }

    #[test]
    fn adapter_info_apply_props_updates_and_clears_fields() {
        let mut info = AdapterInfo::from_props(ADAPTER_PATH, &adapter_props());
        info.apply_props(
            &props([
                ("Powered", OwnedValue::from(false)),
                ("Discovering", OwnedValue::from(true)),
                ("Discoverable", OwnedValue::from(true)),
                ("Address", owned_str("11:22:33:44:55:66")),
            ]),
            &[
                "Name".to_string(),
                "Alias".to_string(),
                "Pairable".to_string(),
                "Unknown".to_string(),
            ],
        );
        assert!(!info.powered);
        assert!(info.discovering);
        assert!(info.discoverable);
        assert!(!info.pairable);
        assert_eq!(info.name, None);
        assert_eq!(info.alias, None);
        assert_eq!(info.address, "11:22:33:44:55:66");
        assert_eq!(info.alias, None);
        // A missing boolean property must not reset the current value on its own.
        assert!(!info.discovering == false);
        info.apply_props(
            &props([("Name", owned_str("Renamed")), ("Alias", owned_str("Alias"))]),
            &[],
        );
        assert_eq!(info.name.as_deref(), Some("Renamed"));
        assert_eq!(info.alias.as_deref(), Some("Alias"));
    }

    #[test]
    fn device_info_from_props_reads_identity_from_the_path() {
        assert!(DeviceInfo::from_props("/org/bluez/hci0/not_a_device", &InterfaceMap::new(), 0).is_none());

        let info = DeviceInfo::from_props(DEVICE_PATH, &InterfaceMap::new(), 100).unwrap();
        assert_eq!(info.id, DEVICE_ID);
        assert_eq!(info.path, DEVICE_PATH);
        assert_eq!(info.adapter, "hci0");
        assert_eq!(info.address, "AA:BB:CC:DD:EE:FF");
        assert_eq!(info.address_type, "unknown");
        assert_eq!(info.name, None);
        assert_eq!(info.alias, None);
        assert_eq!(info.rssi, None);
        assert_eq!(info.tx_power, None);
        assert!(!info.connected);
        assert!(!info.paired);
        assert!(!info.bonded);
        assert!(!info.trusted);
        assert!(!info.blocked);
        assert!(!info.services_resolved);
        assert!(!info.legacy_pairing);
        assert!(info.uuids.is_empty());
        assert!(info.manufacturer_data.is_empty());
        assert!(info.service_data.is_empty());
        assert_eq!(info.class, None);
        assert_eq!(info.icon, None);
        assert_eq!(info.modalias, None);
        assert_eq!(info.last_seen, 100);
    }

    fn full_device_props() -> InterfaceMap {
        props([
            ("Address", owned_str("AA:BB:CC:DD:EE:FF")),
            ("AddressType", owned_str("random")),
            ("Name", owned_str("Thermometer")),
            ("Alias", owned_str("Thermo")),
            ("RSSI", OwnedValue::from(-42i16)),
            ("TxPower", OwnedValue::from(4i16)),
            ("Connected", OwnedValue::from(true)),
            ("Paired", OwnedValue::from(true)),
            ("Bonded", OwnedValue::from(true)),
            ("Trusted", OwnedValue::from(true)),
            ("Blocked", OwnedValue::from(true)),
            ("ServicesResolved", OwnedValue::from(true)),
            ("LegacyPairing", OwnedValue::from(true)),
            ("UUIDs", v_strings(&[BATTERY_SERVICE, DEVICE_INFO_SERVICE])),
            (
                "ManufacturerData",
                OwnedValue::from(HashMap::from([
                    (0x004cu16, v_u8s(&[1, 2, 3])),
                    (0x0006u16, v_u8s(&[9])),
                ])),
            ),
            (
                "ServiceData",
                OwnedValue::from(HashMap::from([
                    (BATTERY_SERVICE.to_string(), v_u8s(&[0x64])),
                    (DEVICE_INFO_SERVICE.to_string(), v_u8s(&[0x01, 0x02])),
                ])),
            ),
            ("Class", OwnedValue::from(0x0005u32)),
            ("Icon", owned_str("input-mouse")),
            ("Modalias", owned_str("usb:v1D6Bp0246d0532")),
        ])
    }

    #[test]
    fn device_info_apply_props_populates_every_field() {
        let mut info = DeviceInfo::from_props(DEVICE_PATH, &InterfaceMap::new(), 100).unwrap();
        info.apply_props(&full_device_props(), &[], 500);

        assert_eq!(info.address, "AA:BB:CC:DD:EE:FF");
        assert_eq!(info.address_type, "random");
        assert_eq!(info.name.as_deref(), Some("Thermometer"));
        assert_eq!(info.alias.as_deref(), Some("Thermo"));
        assert_eq!(info.rssi, Some(-42));
        assert_eq!(info.tx_power, Some(4));
        assert!(info.connected);
        assert!(info.paired);
        assert!(info.bonded);
        assert!(info.trusted);
        assert!(info.blocked);
        assert!(info.services_resolved);
        assert!(info.legacy_pairing);
        assert_eq!(info.uuids, vec![BATTERY_SERVICE, DEVICE_INFO_SERVICE]);
        assert_eq!(info.class, Some(0x0005));
        assert_eq!(info.icon.as_deref(), Some("input-mouse"));
        assert_eq!(info.modalias.as_deref(), Some("usb:v1D6Bp0246d0532"));
        assert_eq!(info.last_seen, 500);

        // D-Bus maps are unordered; the types sort them for a stable UI order.
        assert_eq!(info.manufacturer_data.len(), 2);
        assert_eq!(info.manufacturer_data[0].company_id, 0x0006);
        assert_eq!(info.manufacturer_data[0].data, "09");
        assert_eq!(info.manufacturer_data[1].company_id, 0x004c);
        assert_eq!(info.manufacturer_data[1].data, "010203");

        assert_eq!(info.service_data.len(), 2);
        assert_eq!(info.service_data[0].uuid, DEVICE_INFO_SERVICE);
        assert_eq!(info.service_data[0].data, "0102");
        assert_eq!(info.service_data[1].uuid, BATTERY_SERVICE);
        assert_eq!(info.service_data[1].data, "64");
    }

    #[test]
    fn device_info_only_refreshes_last_seen_for_advertisement_properties() {
        let mut info = DeviceInfo::from_props(DEVICE_PATH, &InterfaceMap::new(), 100).unwrap();
        info.apply_props(&props([("Connected", OwnedValue::from(true))]), &[], 200);
        assert!(info.connected);
        assert_eq!(info.last_seen, 100, "connection changes are not advertisements");

        info.apply_props(&props([("RSSI", OwnedValue::from(-70i16))]), &[], 300);
        assert_eq!(info.rssi, Some(-70));
        assert_eq!(info.last_seen, 300);

        info.apply_props(&props([("TxPower", OwnedValue::from(8i16))]), &[], 350);
        assert_eq!(info.tx_power, Some(8));
        assert_eq!(info.last_seen, 350);

        info.apply_props(&props([("Alias", owned_str("Thermo"))]), &[], 360);
        assert_eq!(info.last_seen, 360);

        info.apply_props(
            &props([("UUIDs", v_strings(&[BATTERY_SERVICE]))]),
            &[],
            370,
        );
        assert_eq!(info.last_seen, 370);

        // Name present but not a string clears it yet still counts as an advertisement.
        info.apply_props(&props([("Name", OwnedValue::from(1u16))]), &[], 400);
        assert_eq!(info.name, None);
        assert_eq!(info.last_seen, 400);
    }

    #[test]
    fn device_info_invalidation_resets_advertised_and_state_fields() {
        let mut info = DeviceInfo::from_props(DEVICE_PATH, &full_device_props(), 100).unwrap();
        assert_eq!(info.last_seen, 100);

        info.apply_props(
            &InterfaceMap::new(),
            &[
                "Name",
                "RSSI",
                "TxPower",
                "UUIDs",
                "ManufacturerData",
                "ServiceData",
                "Class",
                "Icon",
                "Modalias",
            ]
            .map(String::from),
            200,
        );
        assert_eq!(info.name, None);
        assert_eq!(info.rssi, None);
        assert_eq!(info.tx_power, None);
        assert!(info.uuids.is_empty());
        assert!(info.manufacturer_data.is_empty());
        assert!(info.service_data.is_empty());
        assert_eq!(info.class, None);
        assert_eq!(info.icon, None);
        assert_eq!(info.modalias, None);
        assert_eq!(info.last_seen, 200, "invalidated advertisement fields count as an update");
        assert_eq!(info.alias.as_deref(), Some("Thermo"), "alias is untouched");

        info.apply_props(
            &InterfaceMap::new(),
            &[
                "Connected",
                "Paired",
                "Bonded",
                "Trusted",
                "Blocked",
                "ServicesResolved",
                "LegacyPairing",
            ]
            .map(String::from),
            300,
        );
        assert!(!info.connected);
        assert!(!info.paired);
        assert!(!info.bonded);
        assert!(!info.trusted);
        assert!(!info.blocked);
        assert!(!info.services_resolved);
        assert_eq!(info.last_seen, 200, "state invalidation is not an advertisement");
        assert!(!info.legacy_pairing);
    }

    #[test]
    fn device_info_name_and_alias_invalidation_are_handled() {
        let mut info = DeviceInfo::from_props(DEVICE_PATH, &full_device_props(), 100).unwrap();

        info.apply_props(&InterfaceMap::new(), &["Name".to_string()], 200);
        assert_eq!(info.name, None);
        assert_eq!(info.last_seen, 200, "name invalidation is an advertisement update");

        info.apply_props(&InterfaceMap::new(), &["Alias".to_string()], 300);
        assert_eq!(info.alias, None);
        assert_eq!(info.last_seen, 200, "alias invalidation is not an advertisement");
    }

    // -----------------------------------------------------------------------
    // GATT tree builder
    // -----------------------------------------------------------------------

    fn gatt_service(uuid: &str, device: &str, primary: Option<bool>, handle: Option<u16>) -> InterfaceMap {
        let mut p = props([
            ("UUID", owned_str(uuid)),
            ("Device", v_path(device)),
        ]);
        if let Some(primary) = primary {
            p.insert("Primary".into(), OwnedValue::from(primary));
        }
        if let Some(handle) = handle {
            p.insert("Handle".into(), OwnedValue::from(handle));
        }
        p
    }

    #[allow(clippy::too_many_arguments)]
    fn gatt_char(
        uuid: &str,
        service: &str,
        flags: &[&str],
        handle: Option<u16>,
        value: Option<&[u8]>,
        notifying: Option<bool>,
        write_type: Option<&str>,
    ) -> InterfaceMap {
        let mut p = props([
            ("UUID", owned_str(uuid)),
            ("Service", v_path(service)),
            ("Flags", v_strings(flags)),
        ]);
        if let Some(handle) = handle {
            p.insert("Handle".into(), OwnedValue::from(handle));
        }
        if let Some(value) = value {
            p.insert("Value".into(), v_u8s(value));
        }
        if let Some(notifying) = notifying {
            p.insert("Notifying".into(), OwnedValue::from(notifying));
        }
        if let Some(write_type) = write_type {
            p.insert("WriteType".into(), owned_str(write_type));
        }
        p
    }

    fn gatt_desc(uuid: &str, characteristic: &str, flags: &[&str], handle: Option<u16>, value: Option<&[u8]>) -> InterfaceMap {
        let mut p = props([
            ("UUID", owned_str(uuid)),
            ("Characteristic", v_path(characteristic)),
            ("Flags", v_strings(flags)),
        ]);
        if let Some(handle) = handle {
            p.insert("Handle".into(), OwnedValue::from(handle));
        }
        if let Some(value) = value {
            p.insert("Value".into(), v_u8s(value));
        }
        p
    }

    fn gatt_fixture() -> ManagedObjects {
        let mut objects = ManagedObjects::new();
        let battery_service = format!("{DEVICE_PATH}/service0010");
        let battery_char = format!("{DEVICE_PATH}/service0010/char0011");
        let device_info_service = format!("{DEVICE_PATH}/service0020");
        let manufacturer_char = format!("{DEVICE_PATH}/service0020/char0021");

        // Inserted out of handle order on purpose.
        objects.insert(
            obj_path(&device_info_service),
            HashMap::from([(
                "org.bluez.GattService1".to_string(),
                // No Primary property: must default to primary.
                gatt_service(DEVICE_INFO_SERVICE, DEVICE_PATH, None, Some(0x0020)),
            )]),
        );
        objects.insert(
            obj_path(&battery_service),
            HashMap::from([(
                "org.bluez.GattService1".to_string(),
                gatt_service(BATTERY_SERVICE, DEVICE_PATH, Some(true), Some(0x0010)),
            )]),
        );
        objects.insert(
            obj_path(&manufacturer_char),
            HashMap::from([(
                "org.bluez.GattCharacteristic1".to_string(),
                gatt_char(
                    MANUFACTURER_CHAR,
                    &device_info_service,
                    &["read"],
                    Some(0x0021),
                    Some(b"Acme"),
                    None,
                    None,
                ),
            )]),
        );
        objects.insert(
            obj_path(&battery_char),
            HashMap::from([(
                "org.bluez.GattCharacteristic1".to_string(),
                gatt_char(
                    BATTERY_LEVEL_CHAR,
                    &battery_service,
                    &["read", "notify"],
                    Some(0x0011),
                    Some(&[0x64]),
                    Some(true),
                    Some("request"),
                ),
            )]),
        );
        objects.insert(
            obj_path(&format!("{battery_char}/desc0012")),
            HashMap::from([(
                "org.bluez.GattDescriptor1".to_string(),
                gatt_desc(CCC_DESC, &battery_char, &["read", "write"], Some(0x0012), Some(&[0x01, 0x00])),
            )]),
        );

        // Another device's service must not leak into this device's tree.
        objects.insert(
            obj_path(&format!("{OTHER_DEVICE_PATH}/service0001")),
            HashMap::from([(
                "org.bluez.GattService1".to_string(),
                gatt_service(BATTERY_SERVICE, OTHER_DEVICE_PATH, Some(true), Some(0x0001)),
            )]),
        );
        // Orphan characteristic (unknown service), orphan descriptor (unknown char) and
        // a characteristic from another device are all dropped.
        objects.insert(
            obj_path(&format!("{DEVICE_PATH}/service0099/char0098")),
            HashMap::from([(
                "org.bluez.GattCharacteristic1".to_string(),
                gatt_char(BATTERY_LEVEL_CHAR, &format!("{DEVICE_PATH}/service0099"), &["read"], None, None, None, None),
            )]),
        );
        objects.insert(
            obj_path(&format!("{DEVICE_PATH}/service0010/char0097/desc0096")),
            HashMap::from([(
                "org.bluez.GattDescriptor1".to_string(),
                gatt_desc(CCC_DESC, &format!("{DEVICE_PATH}/service0010/char0097"), &["read"], None, None),
            )]),
        );
        objects.insert(
            obj_path(&format!("{OTHER_DEVICE_PATH}/service0001/char0002")),
            HashMap::from([(
                "org.bluez.GattCharacteristic1".to_string(),
                gatt_char(MANUFACTURER_CHAR, &format!("{OTHER_DEVICE_PATH}/service0001"), &["read"], None, None, None, None),
            )]),
        );
        // Non-GATT interfaces in the same object map are ignored.
        objects.insert(
            obj_path(DEVICE_PATH),
            HashMap::from([("org.bluez.Device1".to_string(), InterfaceMap::new())]),
        );

        objects
    }

    #[test]
    fn builds_the_full_gatt_tree_for_one_device() {
        let services = build_gatt_tree(&gatt_fixture(), DEVICE_PATH);

        assert_eq!(services.len(), 2, "only this device's services");

        let battery = &services[0];
        assert_eq!(battery.path, format!("{DEVICE_PATH}/service0010"));
        assert_eq!(battery.uuid, BATTERY_SERVICE);
        assert_eq!(battery.name.as_deref(), Some("Battery Service"));
        assert!(battery.primary);
        assert_eq!(battery.handle, Some(0x0010));
        assert_eq!(battery.characteristics.len(), 1);

        let level = &battery.characteristics[0];
        assert_eq!(level.path, format!("{DEVICE_PATH}/service0010/char0011"));
        assert_eq!(level.uuid, BATTERY_LEVEL_CHAR);
        assert_eq!(level.name.as_deref(), Some("Battery Level"));
        assert_eq!(level.flags, vec!["read", "notify"]);
        assert_eq!(level.handle, Some(0x0011));
        assert_eq!(level.value_hex.as_deref(), Some("64"));
        assert!(level.notifying);
        assert_eq!(level.write_type.as_deref(), Some("request"));
        assert_eq!(level.descriptors.len(), 1);

        let ccc = &level.descriptors[0];
        assert_eq!(ccc.path, format!("{DEVICE_PATH}/service0010/char0011/desc0012"));
        assert_eq!(ccc.uuid, CCC_DESC);
        assert_eq!(ccc.name.as_deref(), Some("Client Characteristic Configuration"));
        assert_eq!(ccc.flags, vec!["read", "write"]);
        assert_eq!(ccc.handle, Some(0x0012));
        assert_eq!(ccc.value_hex.as_deref(), Some("0100"));

        let info = &services[1];
        assert_eq!(info.path, format!("{DEVICE_PATH}/service0020"));
        assert_eq!(info.name.as_deref(), Some("Device Information"));
        assert!(info.primary, "Primary defaults to true");
        assert_eq!(info.handle, Some(0x0020));
        assert_eq!(info.characteristics.len(), 1);

        let manufacturer = &info.characteristics[0];
        assert_eq!(manufacturer.uuid, MANUFACTURER_CHAR);
        assert_eq!(manufacturer.name.as_deref(), Some("Manufacturer Name String"));
        assert_eq!(manufacturer.flags, vec!["read"]);
        assert_eq!(manufacturer.handle, Some(0x0021));
        assert_eq!(manufacturer.value_hex.as_deref(), Some("41636D65"));
        assert!(!manufacturer.notifying);
        assert_eq!(manufacturer.write_type, None);
        assert!(manufacturer.descriptors.is_empty());
    }

    #[test]
    fn gatt_tree_returns_nothing_for_unknown_or_empty_objects() {
        assert!(build_gatt_tree(&ManagedObjects::new(), DEVICE_PATH).is_empty());
        assert!(build_gatt_tree(&gatt_fixture(), "/org/bluez/hci0/dev_00_00_00_00_00_00").is_empty());
    }

    #[test]
    fn gatt_tree_orders_by_handle_then_path_ordinal() {
        let mut objects = ManagedObjects::new();
        // service0001 has a higher handle than service0099: handle must win.
        for (name, handle) in [("service0001", Some(0x0030u16)), ("service0099", Some(0x0020u16))] {
            objects.insert(
                obj_path(&format!("{DEVICE_PATH}/{name}")),
                HashMap::from([(
                    "org.bluez.GattService1".to_string(),
                    gatt_service(BATTERY_SERVICE, DEVICE_PATH, Some(true), handle),
                )]),
            );
        }
        // Without handles the numeric path ordinal decides, and unparseable ones go last.
        for name in ["service0010", "service0005", "serviceZZZZ", "service0002"] {
            objects.insert(
                obj_path(&format!("{DEVICE_PATH}/{name}")),
                HashMap::from([(
                    "org.bluez.GattService1".to_string(),
                    gatt_service(DEVICE_SERVICE_UUID, DEVICE_PATH, Some(true), None),
                )]),
            );
        }
        let service = format!("{DEVICE_PATH}/service0002");
        for name in ["char000B", "char000A", "charZZZZ"] {
            objects.insert(
                obj_path(&format!("{service}/{name}")),
                HashMap::from([(
                    "org.bluez.GattCharacteristic1".to_string(),
                    gatt_char(BATTERY_LEVEL_CHAR, &service, &["read"], None, None, None, None),
                )]),
            );
        }

        let services = build_gatt_tree(&objects, DEVICE_PATH);
        let order: Vec<&str> = services
            .iter()
            .map(|s| s.path.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(
            order,
            [
                "service0099",
                "service0001",
                "service0002",
                "service0005",
                "service0010",
                "serviceZZZZ"
            ]
        );
        let chars: Vec<&str> = services[2]
            .characteristics
            .iter()
            .map(|c| c.path.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(chars, ["char000A", "char000B", "charZZZZ"]);
    }

    #[test]
    fn gatt_tree_omits_empty_values_and_unknown_uuids() {
        let service = format!("{DEVICE_PATH}/service0001");
        let mut objects = ManagedObjects::new();
        objects.insert(
            obj_path(&service),
            HashMap::from([(
                "org.bluez.GattService1".to_string(),
                gatt_service("6e400001-b5a3-f393-e0a9-e50e24dcca9e", DEVICE_PATH, Some(false), None),
            )]),
        );
        objects.insert(
            obj_path(&format!("{service}/char0002")),
            HashMap::from([(
                "org.bluez.GattCharacteristic1".to_string(),
                gatt_char("6e400002-b5a3-f393-e0a9-e50e24dcca9e", &service, &[], None, Some(&[]), None, None),
            )]),
        );

        let services = build_gatt_tree(&objects, DEVICE_PATH);
        assert_eq!(services.len(), 1);
        assert!(!services[0].primary);
        assert_eq!(services[0].name, None);
        assert_eq!(services[0].characteristics[0].name, None);
        assert_eq!(services[0].characteristics[0].value_hex, None);
        assert!(services[0].characteristics[0].flags.is_empty());
        assert!(!services[0].characteristics[0].notifying);
    }

    // -----------------------------------------------------------------------
    // Error classification helpers
    // -----------------------------------------------------------------------

    #[test]
    fn extracts_error_names_and_details_from_method_errors() {
        let err = merr("org.bluez.Error.Failed", "no discovery started");
        assert_eq!(method_error_name(&err).as_deref(), Some("org.bluez.Error.Failed"));
        assert_eq!(method_error_detail(&err), "no discovery started");
        assert_eq!(method_error_name(&merr("org.bluez.Error.Failed", "")), Some("org.bluez.Error.Failed".into()));
        assert_eq!(method_error_detail(&merr("org.bluez.Error.Failed", "")), "");

        let err = zbus::Error::Failure("plain".into());
        assert_eq!(method_error_name(&err), None);
        assert_eq!(method_error_detail(&err), "");
    }

    #[test]
    fn recognises_no_discovery_failures() {
        assert!(is_no_discovery_started(&merr(
            "org.bluez.Error.Failed",
            "No discovery started"
        )));
        assert!(is_no_discovery_started(&merr(
            "org.bluez.Error.Failed",
            "org.bluez is NOT DISCOVERING"
        )));
        assert!(!is_no_discovery_started(&merr("org.bluez.Error.Failed", "something else")));
        assert!(!is_no_discovery_started(&merr("org.bluez.Error.InProgress", "No discovery started")));
        assert!(!is_no_discovery_started(&zbus::Error::Failure("No discovery started".into())));
    }

    #[test]
    fn recognises_connection_and_pairing_error_names() {
        assert!(is_already_connected(&merr("org.bluez.Error.AlreadyConnected", "")));
        assert!(!is_already_connected(&merr("org.bluez.Error.Failed", "")));
        assert!(!is_already_connected(&zbus::Error::Failure("x".into())));

        assert!(is_already_paired(&merr("org.bluez.Error.AlreadyExists", "")));
        assert!(is_already_paired(&merr("org.bluez.Error.AlreadyPaired", "")));
        assert!(!is_already_paired(&merr("org.bluez.Error.Failed", "")));
    }

    #[tokio::test]
    async fn pairing_uses_single_window_and_releases_it_on_failure() {
        let (mock, conn) = crate::mock_bluez::MockBluez::start().await;
        mock.insert_object(
            DEVICE_PATH,
            "org.bluez.Device1",
            props([("Paired", OwnedValue::from(false))]),
        );
        let state = AppState::new(conn);
        {
            let mut snap = state.write_snapshot();
            snap.devices.insert(
                DEVICE_ID.to_string(),
                DeviceInfo::from_props(DEVICE_PATH, &InterfaceMap::new(), 100).unwrap(),
            );
        }

        let guard = state.begin_pairing().unwrap();
        let err = pair_device(&state, DEVICE_ID).await.unwrap_err();
        assert_eq!(err.status, axum::http::StatusCode::CONFLICT);
        assert!(!mock.calls().iter().any(|c| c.member == "Pair"));
        drop(guard);

        mock.fail_next("Pair", "org.bluez.Error.NotPermitted", "denied");
        let err = pair_device(&state, DEVICE_ID).await.unwrap_err();
        assert_eq!(err.status, axum::http::StatusCode::FORBIDDEN);
        let next_guard = state
            .begin_pairing()
            .expect("pairing window must be released after failure");
        drop(next_guard);
    }

    #[test]
    fn recognises_not_notifying_failures_by_detail() {
        assert!(is_not_notifying(&merr("org.bluez.Error.Failed", "Not notifying")));
        assert!(is_not_notifying(&merr("org.bluez.Error.Failed", "Notifications NOT ENABLED")));
        assert!(!is_not_notifying(&merr("org.bluez.Error.Failed", "something else")));
        assert!(!is_not_notifying(&merr("org.bluez.Failed", "")));
        assert!(!is_not_notifying(&zbus::Error::Failure("Not notifying".into())));
    }

    // -----------------------------------------------------------------------
    // Signal handlers (state mirror + SSE fan-out)
    // -----------------------------------------------------------------------

    #[test]
    fn device_properties_changed_updates_the_snapshot_and_publishes() {
        let store = seeded_store();
        let mut rx = store.subscribe();

        let msg = properties_changed(
            DEVICE_PATH,
            "org.bluez.Device1",
            props([
                ("Connected", OwnedValue::from(true)),
                ("RSSI", OwnedValue::from(-40i16)),
                ("Name", owned_str("Thermo")),
            ]),
            &[],
        );
        handle_signal(&store, &msg);

        let events = drain(&mut rx);
        assert_eq!(events.len(), 1);
        let ServerEvent::Device { device } = &events[0] else {
            panic!("expected a Device event, got {:?}", events[0]);
        };
        assert_eq!(device.id, DEVICE_ID);
        assert!(device.connected);
        assert_eq!(device.rssi, Some(-40));
        assert_eq!(device.name.as_deref(), Some("Thermo"));
        assert!(device.last_seen > 100, "advertisement fields should bump last_seen");

        assert!(store.device(DEVICE_ID).unwrap().connected);
    }

    #[test]
    fn device_properties_changed_adds_a_new_device() {
        let store = seeded_store();
        let mut rx = store.subscribe();

        let msg = properties_changed(
            OTHER_DEVICE_PATH,
            "org.bluez.Device1",
            props([
                ("Address", owned_str("11:22:33:44:55:66")),
                ("Name", owned_str("Fresh")),
                ("RSSI", OwnedValue::from(-80i16)),
            ]),
            &[],
        );
        handle_signal(&store, &msg);

        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::Device { device }]
                if device.id == OTHER_DEVICE_ID && device.name.as_deref() == Some("Fresh")
        ));
        let stored = store.device(OTHER_DEVICE_ID).unwrap();
        assert_eq!(stored.name.as_deref(), Some("Fresh"));
        assert_eq!(stored.rssi, Some(-80));
    }

    #[test]
    fn device_properties_changed_ignores_non_device_paths() {
        let store = seeded_store();
        let mut rx = store.subscribe();

        handle_signal(
            &store,
            &properties_changed("/org/bluez/hci0/not_a_device", "org.bluez.Device1", props([("Connected", OwnedValue::from(true))]), &[]),
        );

        assert!(drain(&mut rx).is_empty());
        assert_eq!(store.read_snapshot().devices.len(), 1);
        assert!(!store.device(DEVICE_ID).unwrap().connected);
    }

    #[test]
    fn set_device_connected_updates_snapshot_and_publishes() {
        let store = seeded_store();
        let mut rx = store.subscribe();
        let device = store.device(DEVICE_ID).unwrap();

        set_device_connected(&store, &device, true);
        assert!(store.device(DEVICE_ID).unwrap().connected);
        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::Device { device }] if device.id == DEVICE_ID && device.connected
        ));

        set_device_connected(&store, &device, false);
        assert!(!store.device(DEVICE_ID).unwrap().connected);
        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::Device { device }] if device.id == DEVICE_ID && !device.connected
        ));
    }

    #[test]
    fn device_signals_from_other_adapters_are_ignored() {
        let store = seeded_store();
        let mut rx = store.subscribe();
        let other_adapter_path = "/org/bluez/hci1/dev_11_22_33_44_55_66";
        let other_adapter_id = "hci1:11:22:33:44:55:66";

        handle_signal(
            &store,
            &properties_changed(
                other_adapter_path,
                "org.bluez.Device1",
                props([("Connected", OwnedValue::from(true))]),
                &[],
            ),
        );
        handle_signal(
            &store,
            &interfaces_added(
                other_adapter_path,
                HashMap::from([(
                    "org.bluez.Device1".to_string(),
                    props([("Name", owned_str("Other"))]),
                )]),
            ),
        );

        assert!(drain(&mut rx).is_empty());
        assert!(store.device(other_adapter_id).is_none());
        assert_eq!(store.read_snapshot().devices.len(), 1);
    }

    #[test]
    fn adapter_properties_changed_updates_and_publishes() {
        let store = seeded_store();
        let mut rx = store.subscribe();

        handle_signal(
            &store,
            &properties_changed(
                ADAPTER_PATH,
                "org.bluez.Adapter1",
                props([
                    ("Discovering", OwnedValue::from(true)),
                    ("Powered", OwnedValue::from(false)),
                ]),
                &["Alias", "Discoverable"],
            ),
        );

        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::Adapter { adapter: Some(adapter) }]
                if adapter.id == "hci0" && adapter.discovering && !adapter.powered
                    && adapter.alias.is_none() && !adapter.discoverable
        ));
        let stored = store.adapter().unwrap();
        assert!(stored.discovering);
        assert!(!stored.powered);
        assert!(stored.alias.is_none());
    }

    #[test]
    fn adapter_properties_changed_ignores_other_adapters() {
        let store = seeded_store();
        let mut rx = store.subscribe();

        handle_signal(
            &store,
            &properties_changed("/org/bluez/hci9", "org.bluez.Adapter1", props([("Powered", OwnedValue::from(false))]), &[]),
        );

        assert!(drain(&mut rx).is_empty());
        assert!(store.adapter().unwrap().powered);
    }

    #[test]
    fn gatt_characteristic_changes_publish_value_and_notifying_events() {
        let store = seeded_store();
        let mut rx = store.subscribe();
        let char_path = format!("{DEVICE_PATH}/service0010/char0011");

        handle_signal(
            &store,
            &properties_changed(
                &char_path,
                "org.bluez.GattCharacteristic1",
                props([
                    ("Value", v_u8s(&[0x01, 0x02, 0xff])),
                    ("Notifying", OwnedValue::from(true)),
                ]),
                &[],
            ),
        );

        let events = drain(&mut rx);
        assert_eq!(events.len(), 2);
        match &events[0] {
            ServerEvent::GattValue { device_id, path, value, timestamp } => {
                assert_eq!(device_id, DEVICE_ID);
                assert_eq!(path, &char_path);
                assert_eq!(value, "0102FF");
                assert!(*timestamp > 0);
            }
            other => panic!("expected GattValue, got {other:?}"),
        }
        assert!(matches!(
            &events[1],
            ServerEvent::GattProps { device_id, path, notifying: true }
                if device_id == DEVICE_ID && path == &char_path
        ));

        // Descriptors publish values but never notifying state.
        let desc_path = format!("{char_path}/desc0012");
        handle_signal(
            &store,
            &properties_changed(
                &desc_path,
                "org.bluez.GattDescriptor1",
                props([("Value", v_u8s(&[0x01, 0x00])), ("Notifying", OwnedValue::from(true))]),
                &[],
            ),
        );
        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::GattValue { device_id, path, value, .. }]
                if device_id == DEVICE_ID && path == &desc_path && value == "0100"
        ));

        // Turning notifications off only emits GattProps.
        handle_signal(
            &store,
            &properties_changed(
                &char_path,
                "org.bluez.GattCharacteristic1",
                props([("Notifying", OwnedValue::from(false))]),
                &[],
            ),
        );
        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::GattProps { notifying: false, .. }]
        ));
    }

    #[test]
    fn gatt_changes_fall_back_to_the_path_when_the_device_is_unknown() {
        let store = seeded_store();
        let mut rx = store.subscribe();
        let char_path = format!("{OTHER_DEVICE_PATH}/service0001/char0002");

        handle_signal(
            &store,
            &properties_changed(
                &char_path,
                "org.bluez.GattCharacteristic1",
                props([("Value", v_u8s(&[0xaa]))]),
                &[],
            ),
        );

        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::GattValue { device_id, .. }] if device_id == OTHER_DEVICE_ID
        ));
    }

    #[test]
    fn gatt_changes_from_other_adapters_are_ignored() {
        let store = seeded_store();
        let mut rx = store.subscribe();
        let device_path = "/org/bluez/hci1/dev_11_22_33_44_55_66";

        handle_signal(
            &store,
            &properties_changed(
                &format!("{device_path}/service0001/char0002"),
                "org.bluez.GattCharacteristic1",
                props([("Value", v_u8s(&[0xaa]))]),
                &[],
            ),
        );
        handle_signal(
            &store,
            &interfaces_added(
                &format!("{device_path}/service0001"),
                HashMap::from([("org.bluez.GattService1".to_string(), props([]))]),
            ),
        );

        assert!(drain(&mut rx).is_empty());
    }

    #[test]
    fn gatt_changes_for_unrelated_paths_are_ignored() {
        let store = seeded_store();
        let mut rx = store.subscribe();

        handle_signal(
            &store,
            &properties_changed(
                "/org/bluez/hci0/unrelated/char0001",
                "org.bluez.GattCharacteristic1",
                props([("Value", v_u8s(&[0xaa]))]),
                &[],
            ),
        );
        handle_signal(
            &store,
            &properties_changed(
                "/org/bluez/hci0/not_a_device/service0010/char0011",
                "org.bluez.GattCharacteristic1",
                props([("Value", v_u8s(&[0xaa]))]),
                &[],
            ),
        );

        assert!(drain(&mut rx).is_empty());
    }

    #[test]
    fn interfaces_added_populates_adapter_and_devices() {
        let store = Store::new();
        let mut rx = store.subscribe();

        handle_signal(
            &store,
            &interfaces_added(
                ADAPTER_PATH,
                HashMap::from([("org.bluez.Adapter1".to_string(), adapter_props())]),
            ),
        );
        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::Adapter { adapter: Some(a) }] if a.id == "hci0" && a.powered
        ));
        assert!(store.adapter().is_some());

        handle_signal(
            &store,
            &interfaces_added(
                DEVICE_PATH,
                HashMap::from([(
                    "org.bluez.Device1".to_string(),
                    props([
                        ("Address", owned_str("AA:BB:CC:DD:EE:FF")),
                        ("Name", owned_str("Sensor")),
                        ("Paired", OwnedValue::from(true)),
                    ]),
                )]),
            ),
        );
        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::Device { device }]
                if device.id == DEVICE_ID && device.name.as_deref() == Some("Sensor") && device.paired
        ));
        assert!(store.device(DEVICE_ID).is_some());

        // A second InterfacesAdded for the same path merges into the existing device.
        handle_signal(
            &store,
            &interfaces_added(
                DEVICE_PATH,
                HashMap::from([(
                    "org.bluez.Device1".to_string(),
                    props([("Connected", OwnedValue::from(true))]),
                )]),
            ),
        );
        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::Device { device }]
                if device.connected && device.paired && device.name.as_deref() == Some("Sensor")
        ));

        // Invalid device path is dropped.
        handle_signal(
            &store,
            &interfaces_added(
                "/org/bluez/hci0/garbage",
                HashMap::from([("org.bluez.Device1".to_string(), props([("Address", owned_str("AA:BB:CC:DD:EE:FF"))]))]),
            ),
        );
        assert!(drain(&mut rx).is_empty());
    }

    #[test]
    fn interfaces_added_keeps_the_first_adapter() {
        let store = seeded_store();
        let mut rx = store.subscribe();

        handle_signal(
            &store,
            &interfaces_added(
                "/org/bluez/hci9",
                HashMap::from([("org.bluez.Adapter1".to_string(), adapter_props())]),
            ),
        );
        assert!(drain(&mut rx).is_empty());
        assert_eq!(store.adapter().unwrap().id, "hci0");

        // Devices and GATT objects on the same signal are not added when an adapter was.
        handle_signal(
            &store,
            &interfaces_added(
                "/org/bluez/hci0",
                HashMap::from([("org.bluez.Device1".to_string(), props([("Address", owned_str("11:22:33:44:55:66"))]))]),
            ),
        );
        assert!(drain(&mut rx).is_empty());
    }

    fn mock_adapter_props(powered: bool) -> InterfaceMap {
        let mut map = adapter_props();
        map.insert("Powered".to_string(), OwnedValue::from(powered));
        map
    }

    fn adapter_at(path: &str) -> AdapterInfo {
        AdapterInfo::from_props(path, &adapter_props())
    }

    #[test]
    fn select_adapter_prefers_lowest_numeric_hci_and_other_adapters_last() {
        let mut adapters = vec![
            adapter_at("/org/bluez/usb0"),
            adapter_at("/org/bluez/hci10"),
            adapter_at("/org/bluez/hci2"),
            adapter_at("/org/bluez/hci0"),
        ];
        sort_adapters(&mut adapters);
        let ids: Vec<&str> = adapters.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["hci0", "hci2", "hci10", "usb0"]);

        assert_eq!(select_adapter(&adapters, None).unwrap().id, "hci0");

        let current = adapter_at("/org/bluez/hci2");
        assert_eq!(
            select_adapter(&adapters, Some(&current)).unwrap().id,
            "hci2"
        );

        let gone = adapter_at("/org/bluez/hci7");
        assert_eq!(select_adapter(&adapters, Some(&gone)).unwrap().id, "hci0");
    }

    #[test]
    fn select_adapter_orders_non_hci_adapters_by_path() {
        let adapters = vec![adapter_at("/org/bluez/usb10"), adapter_at("/org/bluez/usb2")];
        assert_eq!(select_adapter(&adapters, None).unwrap().id, "usb10");
    }

    #[tokio::test]
    async fn load_initial_picks_lowest_numeric_hci_adapter() {
        let (mock, conn) = crate::mock_bluez::MockBluez::start().await;
        for path in ["/org/bluez/hci10", "/org/bluez/hci2", "/org/bluez/hci0"] {
            mock.insert_object(path, "org.bluez.Adapter1", mock_adapter_props(true));
        }
        let state = AppState::new(conn);

        load_initial(&state.conn, &state).await.unwrap();

        assert_eq!(state.adapter().unwrap().id, "hci0");
        let snap = state.read_snapshot();
        let ids: Vec<&str> = snap.adapters.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["hci0", "hci2", "hci10"]);
    }

    #[tokio::test]
    async fn load_initial_without_adapter_leaves_adapter_none() {
        let (_mock, conn) = crate::mock_bluez::MockBluez::start().await;
        let state = AppState::new(conn);

        load_initial(&state.conn, &state).await.unwrap();

        let snap = state.read_snapshot();
        assert!(snap.adapter.is_none());
        assert!(snap.adapters.is_empty());
        assert!(snap.devices.is_empty());
    }

    #[tokio::test]
    async fn load_initial_keeps_powered_off_adapter_active() {
        let (mock, conn) = crate::mock_bluez::MockBluez::start().await;
        mock.insert_object(
            "/org/bluez/hci0",
            "org.bluez.Adapter1",
            mock_adapter_props(false),
        );
        mock.insert_object(
            "/org/bluez/hci1",
            "org.bluez.Adapter1",
            mock_adapter_props(true),
        );
        let state = AppState::new(conn);

        load_initial(&state.conn, &state).await.unwrap();

        let adapter = state.adapter().unwrap();
        assert_eq!(adapter.id, "hci0");
        assert!(!adapter.powered);
    }

    #[tokio::test]
    async fn load_initial_keeps_current_adapter_when_still_present() {
        let (mock, conn) = crate::mock_bluez::MockBluez::start().await;
        mock.insert_object(
            "/org/bluez/hci0",
            "org.bluez.Adapter1",
            mock_adapter_props(true),
        );
        mock.insert_object(
            "/org/bluez/hci2",
            "org.bluez.Adapter1",
            mock_adapter_props(true),
        );
        let state = AppState::new(conn);
        state.write_snapshot().adapter = Some(adapter_at("/org/bluez/hci2"));

        load_initial(&state.conn, &state).await.unwrap();

        assert_eq!(state.adapter().unwrap().id, "hci2");
    }

    #[test]
    fn interfaces_added_lower_adapter_does_not_replace_active_adapter() {
        let store = Store::new();
        {
            let mut snap = store.write_snapshot();
            let active = adapter_at("/org/bluez/hci2");
            snap.adapters = vec![active.clone()];
            snap.adapter = Some(active);
        }
        let mut rx = store.subscribe();

        handle_signal(
            &store,
            &interfaces_added(
                "/org/bluez/hci0",
                HashMap::from([("org.bluez.Adapter1".to_string(), adapter_props())]),
            ),
        );

        assert!(drain(&mut rx).is_empty());
        assert_eq!(store.adapter().unwrap().id, "hci2");
        let ids: Vec<String> = store
            .read_snapshot()
            .adapters
            .iter()
            .map(|a| a.id.clone())
            .collect();
        assert_eq!(ids, ["hci0", "hci2"]);
    }

    fn seeded_multi_adapter_store() -> Store {
        let store = Store::new();
        {
            let mut snap = store.write_snapshot();
            let mut adapters = vec![
                adapter_at("/org/bluez/hci10"),
                adapter_at("/org/bluez/hci0"),
                adapter_at("/org/bluez/hci2"),
            ];
            sort_adapters(&mut adapters);
            snap.adapters = adapters;
            snap.adapter = Some(adapter_at("/org/bluez/hci0"));
            snap.devices.insert(
                DEVICE_ID.to_string(),
                DeviceInfo::from_props(DEVICE_PATH, &InterfaceMap::new(), 100).unwrap(),
            );
            snap.devices.insert(
                OTHER_DEVICE_ID.to_string(),
                DeviceInfo::from_props(OTHER_DEVICE_PATH, &InterfaceMap::new(), 100).unwrap(),
            );
        }
        store
    }

    #[test]
    fn interfaces_removed_active_adapter_fails_over_to_lowest_remaining() {
        let store = seeded_multi_adapter_store();
        let mut rx = store.subscribe();

        handle_signal(
            &store,
            &interfaces_removed(ADAPTER_PATH, &["org.bluez.Adapter1"]),
        );

        let events = drain(&mut rx);
        assert!(matches!(
            &events[0],
            ServerEvent::Adapter { adapter: Some(a) } if a.id == "hci2"
        ));
        let removed: Vec<&str> = events[1..]
            .iter()
            .map(|event| match event {
                ServerEvent::DeviceRemoved { id } => id.as_str(),
                other => panic!("expected DeviceRemoved, got {other:?}"),
            })
            .collect();
        assert_eq!(removed, [OTHER_DEVICE_ID, DEVICE_ID]);

        let snap = store.read_snapshot();
        assert_eq!(snap.adapter.as_ref().unwrap().id, "hci2");
        let ids: Vec<&str> = snap.adapters.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["hci2", "hci10"]);
        assert!(snap.devices.is_empty());
    }

    #[test]
    fn interfaces_removed_last_active_adapter_sets_adapter_none() {
        let store = seeded_store();
        let mut rx = store.subscribe();

        handle_signal(
            &store,
            &interfaces_removed(ADAPTER_PATH, &["org.bluez.Adapter1"]),
        );

        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::Adapter { adapter: None }, ServerEvent::DeviceRemoved { id }]
                if id == DEVICE_ID
        ));
        {
            let snap = store.read_snapshot();
            assert!(snap.adapter.is_none());
            assert!(snap.adapters.is_empty());
            assert!(snap.devices.is_empty());
        }

        // Other adapters can still come and go without an active one.
        handle_signal(
            &store,
            &interfaces_removed("/org/bluez/hci9", &["org.bluez.Adapter1"]),
        );
        assert!(drain(&mut rx).is_empty());
    }

    #[test]
    fn interfaces_removed_non_active_adapter_keeps_active_snapshot() {
        let store = seeded_multi_adapter_store();
        let mut rx = store.subscribe();

        handle_signal(
            &store,
            &interfaces_removed("/org/bluez/hci2", &["org.bluez.Adapter1"]),
        );

        assert!(drain(&mut rx).is_empty());
        let snap = store.read_snapshot();
        assert_eq!(snap.adapter.as_ref().unwrap().id, "hci0");
        let ids: Vec<&str> = snap.adapters.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["hci0", "hci10"]);
        assert_eq!(snap.devices.len(), 2);
    }

    #[test]
    fn adapter_properties_changed_updates_inactive_adapter_registry_without_publishing() {
        let store = seeded_multi_adapter_store();
        let mut rx = store.subscribe();

        handle_signal(
            &store,
            &properties_changed(
                "/org/bluez/hci2",
                "org.bluez.Adapter1",
                props([("Powered", OwnedValue::from(false))]),
                &[],
            ),
        );

        assert!(drain(&mut rx).is_empty());
        let snap = store.read_snapshot();
        assert_eq!(snap.adapter.as_ref().unwrap().id, "hci0");
        assert!(snap.adapter.as_ref().unwrap().powered);
        let hci2 = snap.adapters.iter().find(|a| a.id == "hci2").unwrap();
        assert!(!hci2.powered);
    }

    #[tokio::test]
    async fn adapter_operations_use_new_adapter_after_failover() {
        let (mock, conn) = crate::mock_bluez::MockBluez::start().await;
        mock.insert_object(
            "/org/bluez/hci0",
            "org.bluez.Adapter1",
            mock_adapter_props(true),
        );
        mock.insert_object(
            "/org/bluez/hci1",
            "org.bluez.Adapter1",
            mock_adapter_props(true),
        );
        let state = AppState::new(conn);
        {
            let mut snap = state.write_snapshot();
            let mut adapters = vec![
                adapter_at("/org/bluez/hci0"),
                adapter_at("/org/bluez/hci1"),
            ];
            sort_adapters(&mut adapters);
            snap.adapters = adapters;
            snap.adapter = Some(adapter_at("/org/bluez/hci0"));
            snap.devices.insert(
                DEVICE_ID.to_string(),
                DeviceInfo::from_props(DEVICE_PATH, &InterfaceMap::new(), 100).unwrap(),
            );
        }

        handle_signal(
            &state,
            &interfaces_removed("/org/bluez/hci0", &["org.bluez.Adapter1"]),
        );
        assert_eq!(state.adapter().unwrap().id, "hci1");
        assert!(state.device(DEVICE_ID).is_none());
        assert!(
            mock.calls().is_empty(),
            "failover must not start scanning or touch the old adapter"
        );

        start_scan(&state).await.unwrap();
        stop_scan(&state).await.unwrap();
        set_power(&state, false).await.unwrap();

        let calls = mock.calls();
        assert!(calls.iter().any(|c| c.member == "StartDiscovery"));
        assert!(calls.iter().any(|c| c.member == "StopDiscovery"));
        assert!(calls.iter().any(|c| c.member == "Set"));
        assert!(calls.iter().all(|c| c.path == "/org/bluez/hci1"));
    }

    #[test]
    fn interfaces_added_gatt_objects_emit_gatt_changed() {
        let store = seeded_store();
        let mut rx = store.subscribe();

        let service_path = format!("{DEVICE_PATH}/service0010");
        handle_signal(
            &store,
            &interfaces_added(
                &service_path,
                HashMap::from([("org.bluez.GattService1".to_string(), props([]))]),
            ),
        );
        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::GattChanged { device_id }] if device_id == DEVICE_ID
        ));

        // Unknown device: no event.
        handle_signal(
            &store,
            &interfaces_added(
                "/org/bluez/hci0/unrelated/service0001",
                HashMap::from([("org.bluez.GattService1".to_string(), props([]))]),
            ),
        );
        assert!(drain(&mut rx).is_empty());

        // Unrelated interfaces are ignored entirely.
        handle_signal(
            &store,
            &interfaces_added(
                "/org/bluez/hci0/whatever",
                HashMap::from([("org.example.Other1".to_string(), props([]))]),
            ),
        );
        assert!(drain(&mut rx).is_empty());

        // A snapshot clone shares state with the store (sanity check for AppState deref).
        store.write_snapshot().adapter = None;
        assert!(store.adapter().is_none());
    }

    #[test]
    fn interfaces_removed_deletes_devices_and_adapter() {
        let store = seeded_store();
        store.write_snapshot().devices.insert(
            OTHER_DEVICE_ID.to_string(),
            DeviceInfo::from_props(OTHER_DEVICE_PATH, &InterfaceMap::new(), 100).unwrap(),
        );
        let mut rx = store.subscribe();

        // Removing other interfaces keeps the device.
        handle_signal(
            &store,
            &interfaces_removed(DEVICE_PATH, &["org.bluez.Device1", "org.bluez.GattService1"]),
        );
        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::DeviceRemoved { id }] if id == DEVICE_ID
        ));
        assert!(store.device(DEVICE_ID).is_none());
        assert!(store.device(OTHER_DEVICE_ID).is_some());

        // Removing it again is a no-op.
        handle_signal(&store, &interfaces_removed(DEVICE_PATH, &["org.bluez.Device1"]));
        assert!(drain(&mut rx).is_empty());

        // Removing GATT objects emits GattChanged and leaves the device alone.
        handle_signal(
            &store,
            &interfaces_removed(&format!("{OTHER_DEVICE_PATH}/service0001"), &["org.bluez.GattService1"]),
        );
        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::GattChanged { device_id }] if device_id == OTHER_DEVICE_ID
        ));
        assert!(store.device(OTHER_DEVICE_ID).is_some());

        // Unrelated interfaces and objects are ignored.
        handle_signal(&store, &interfaces_removed(DEVICE_PATH, &["org.example.Other1"]));
        handle_signal(&store, &interfaces_removed("/org/bluez/hci0/whatever", &["org.bluez.GattService1"]));
        assert!(drain(&mut rx).is_empty());

        // Removing a non-current adapter does nothing.
        handle_signal(&store, &interfaces_removed("/org/bluez/hci9", &["org.bluez.Adapter1"]));
        assert!(drain(&mut rx).is_empty());
        assert!(store.adapter().is_some());

        // Removing the current adapter clears it and all of its devices.
        handle_signal(&store, &interfaces_removed(ADAPTER_PATH, &["org.bluez.Adapter1"]));
        let events = drain(&mut rx);
        assert!(matches!(
            &events[..],
            [ServerEvent::Adapter { adapter: None }, ServerEvent::DeviceRemoved { id }]
                if id == OTHER_DEVICE_ID
        ));
        assert!(store.adapter().is_none());
        assert!(store.read_snapshot().devices.is_empty());

        // Removing another adapter while none is tracked emits nothing.
        handle_signal(&store, &interfaces_removed("/org/bluez/hci9", &["org.bluez.Adapter1"]));
        assert!(drain(&mut rx).is_empty());
    }

    #[test]
    fn handle_signal_ignores_unknown_members_and_malformed_bodies() {
        let store = seeded_store();
        let mut rx = store.subscribe();

        let unknown = zbus::Message::signal(DEVICE_PATH, "org.bluez.Device1", "SomeOtherSignal")
            .build(&())
            .unwrap();
        handle_signal(&store, &unknown);

        let malformed = zbus::Message::signal(
            DEVICE_PATH,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
        )
        .build(&(42u32,))
        .unwrap();
        handle_signal(&store, &malformed);

        assert!(drain(&mut rx).is_empty());
        assert_eq!(store.read_snapshot().devices.len(), 1);
        assert!(!store.device(DEVICE_ID).unwrap().connected);
    }

    // -----------------------------------------------------------------------
    // Serialisation contract used by the frontend
    // -----------------------------------------------------------------------

    #[test]
    fn adapter_and_device_json_use_camel_case() {
        let adapter_json = serde_json::to_value(AdapterInfo::from_props(ADAPTER_PATH, &adapter_props())).unwrap();
        assert_eq!(
            adapter_json,
            serde_json::json!({
                "id": "hci0",
                "path": ADAPTER_PATH,
                "address": "00:11:22:33:44:55",
                "addressType": "public",
                "name": "host",
                "alias": "My Host",
                "powered": true,
                "discovering": false,
                "discoverable": false,
                "pairable": true
            })
        );

        let device_json = serde_json::to_value(DeviceInfo::from_props(DEVICE_PATH, &full_device_props(), 500).unwrap()).unwrap();
        let obj = device_json.as_object().unwrap();
        for key in [
            "id",
            "path",
            "adapter",
            "address",
            "addressType",
            "name",
            "alias",
            "rssi",
            "txPower",
            "connected",
            "paired",
            "bonded",
            "trusted",
            "blocked",
            "servicesResolved",
            "legacyPairing",
            "uuids",
            "uuidNames",
            "manufacturerData",
            "serviceData",
            "class",
            "icon",
            "modalias",
            "lastSeen",
        ] {
            assert!(obj.contains_key(key), "missing key {key}");
        }
        assert_eq!(obj.len(), 24, "no extra or snake_case keys");
        assert_eq!(device_json["uuidNames"][BATTERY_SERVICE], "Battery Service");
        assert_eq!(device_json["uuidNames"][DEVICE_INFO_SERVICE], "Device Information");
        assert_eq!(
            device_json["manufacturerData"],
            serde_json::json!([
                { "companyId": 6, "data": "09" },
                { "companyId": 76, "data": "010203" }
            ])
        );
        assert_eq!(
            device_json["serviceData"][0],
            serde_json::json!({ "uuid": DEVICE_INFO_SERVICE, "data": "0102" })
        );
    }

    #[test]
    fn gatt_tree_json_uses_camel_case() {
        let services = build_gatt_tree(&gatt_fixture(), DEVICE_PATH);
        let json = serde_json::to_value(&services).unwrap();
        let battery = &json[0];
        assert_eq!(battery["path"], format!("{DEVICE_PATH}/service0010"));
        assert_eq!(battery["uuid"], BATTERY_SERVICE);
        assert_eq!(battery["name"], "Battery Service");
        assert_eq!(battery["primary"], true);
        assert_eq!(battery["handle"], 0x0010);

        let ch = &battery["characteristics"][0];
        assert_eq!(ch["valueHex"], "64");
        assert_eq!(ch["writeType"], "request");
        assert_eq!(ch["notifying"], true);
        assert_eq!(ch["flags"], serde_json::json!(["read", "notify"]));

        let desc = &ch["descriptors"][0];
        assert_eq!(desc["valueHex"], "0100");
        assert_eq!(desc["flags"], serde_json::json!(["read", "write"]));
        assert_eq!(desc["name"], "Client Characteristic Configuration");
        for key in ["path", "uuid", "name", "flags", "handle", "valueHex"] {
            assert!(desc.get(key).is_some(), "missing descriptor key {key}");
        }
        assert_eq!(desc.as_object().unwrap().len(), 6);
    }
}

/// UUID of a generic service used only to exercise ordering in the GATT tree tests.
#[cfg(test)]
const DEVICE_SERVICE_UUID: &str = "00001800-0000-1000-8000-00805f9b34fb";
