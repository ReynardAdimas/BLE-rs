//! Names for well-known Bluetooth SIG GATT UUIDs.
//!
//! BlueZ reports UUIDs in their full 128-bit form, e.g.
//! `0000180f-0000-1000-8000-00805f9b34fb`. The table below is keyed by the
//! 16-bit alias (the first four hex digits) for UUIDs on the Bluetooth Base
//! UUID. Unknown and vendor UUIDs simply get no name.

/// (16-bit alias, human readable name)
const NAMES: &[(&str, &str)] = &[
    // Services
    ("1800", "Generic Access"),
    ("1801", "Generic Attribute"),
    ("1802", "Immediate Alert"),
    ("1803", "Link Loss"),
    ("1804", "Tx Power"),
    ("1805", "Current Time"),
    ("1806", "Reference Time Update"),
    ("1807", "Next DST Change"),
    ("1808", "Glucose"),
    ("1809", "Health Thermometer"),
    ("180a", "Device Information"),
    ("180d", "Heart Rate"),
    ("180e", "Phone Alert Status"),
    ("180f", "Battery Service"),
    ("1810", "Blood Pressure"),
    ("1811", "Alert Notification"),
    ("1812", "Human Interface Device"),
    ("1813", "Scan Parameters"),
    ("1814", "Running Speed and Cadence"),
    ("1815", "Automation IO"),
    ("1816", "Cycling Speed and Cadence"),
    ("1818", "Cycling Power"),
    ("1819", "Location and Navigation"),
    ("181a", "Environmental Sensing"),
    ("181b", "Body Composition"),
    ("181c", "User Data"),
    ("181d", "Weight Scale"),
    ("181e", "Bond Management"),
    ("181f", "Continuous Glucose Monitoring"),
    ("1820", "Internet Protocol Support"),
    ("1821", "Indoor Positioning"),
    ("1822", "Pulse Oximeter"),
    ("1823", "HTTP Proxy"),
    ("1824", "Transport Discovery"),
    ("1825", "Object Transfer"),
    ("1826", "Fitness Machine"),
    ("1827", "Mesh Proxy"),
    ("1828", "Mesh Provisioning"),
    ("183a", "Insulin Delivery"),
    ("183b", "Binary Sensor"),
    ("183c", "Emergency Configuration"),
    ("183e", "Physical Activity Monitor"),
    ("1843", "Audio Input Control"),
    ("1844", "Volume Control"),
    ("1846", "Volume Offset Control"),
    ("1847", "Coordinated Set Identification"),
    ("1848", "Device Time"),
    ("1849", "Media Control"),
    ("184a", "Generic Media Control"),
    ("184b", "Constant Tone Extension"),
    ("184c", "Telephone Bearer"),
    ("184d", "Generic Telephone Bearer"),
    ("184e", "Microphone Control"),
    ("fe59", "Nordic Secure DFU"),
    // Characteristics
    ("2a00", "Device Name"),
    ("2a01", "Appearance"),
    ("2a02", "Peripheral Privacy Flag"),
    ("2a03", "Reconnection Address"),
    ("2a04", "Peripheral Preferred Connection Parameters"),
    ("2a05", "Service Changed"),
    ("2a06", "Alert Level"),
    ("2a07", "Tx Power Level"),
    ("2a08", "Date Time"),
    ("2a19", "Battery Level"),
    ("2a1c", "Temperature Measurement"),
    ("2a1e", "Intermediate Temperature"),
    ("2a21", "Measurement Interval"),
    ("2a23", "System ID"),
    ("2a24", "Model Number String"),
    ("2a25", "Serial Number String"),
    ("2a26", "Firmware Revision String"),
    ("2a27", "Hardware Revision String"),
    ("2a28", "Software Revision String"),
    ("2a29", "Manufacturer Name String"),
    ("2a2a", "IEEE 11073-20601 Regulatory Certification Data List"),
    ("2a2b", "Current Time"),
    ("2a31", "Scan Refresh"),
    ("2a35", "Blood Pressure Measurement"),
    ("2a36", "Intermediate Cuff Pressure"),
    ("2a37", "Heart Rate Measurement"),
    ("2a38", "Body Sensor Location"),
    ("2a39", "Heart Rate Control Point"),
    ("2a3f", "Alert Status"),
    ("2a46", "New Alert"),
    ("2a47", "Supported New Alert Category"),
    ("2a48", "Supported Unread Alert Category"),
    ("2a49", "Unread Alert Status"),
    ("2a4a", "Feature"),
    ("2a4b", "Notification Status"),
    ("2a4c", "Ringer Control Point"),
    ("2a4d", "Ringer Setting"),
    ("2a4e", "Alert Category ID Bit Mask"),
    ("2a4f", "Alert Category ID"),
    ("2a50", "Alert Notification Control Point"),
    ("2a51", "Unread Alert Status Bit Mask"),
    ("2a52", "Alert Level"),
    ("2a53", "RSC Measurement"),
    ("2a54", "RSC Feature"),
    ("2a55", "SC Control Point"),
    ("2a5b", "CSC Measurement"),
    ("2a5c", "CSC Feature"),
    ("2a5d", "Sensor Location"),
    ("2a63", "Cycling Power Measurement"),
    ("2a64", "Cycling Power Vector"),
    ("2a65", "Cycling Power Feature"),
    ("2a66", "Cycling Power Control Point"),
    ("2a67", "Location and Speed"),
    ("2a68", "Navigation"),
    ("2a69", "Position Quality"),
    ("2a6a", "LN Feature"),
    ("2a6b", "LN Control Point"),
    ("2a6d", "Pressure"),
    ("2a6e", "Temperature"),
    ("2a6f", "Humidity"),
    ("2a70", "True Wind Speed"),
    ("2a71", "True Wind Direction"),
    ("2a72", "Apparent Wind Speed"),
    ("2a73", "Apparent Wind Direction"),
    ("2a74", "Gust Factor"),
    ("2a75", "Pollen Concentration"),
    ("2a76", "UV Index"),
    ("2a77", "Irradiance"),
    ("2a78", "Rainfall"),
    ("2a79", "Wind Chill"),
    ("2a7a", "Heat Index"),
    ("2a7b", "Dew Point"),
    ("2a80", "Age"),
    ("2a81", "Date of Birth"),
    ("2a82", "Gender"),
    ("2a83", "Resting Heart Rate"),
    ("2a84", "Maximum Heart Rate"),
    ("2a85", "Height"),
    ("2a86", "Weight"),
    ("2a87", "Body Mass Index"),
    ("2a98", "Weight Measurement"),
    ("2a9f", "Weight Scale Feature"),
    ("2b29", "Server Supported Features"),
    // Descriptors
    ("2900", "Characteristic Extended Properties"),
    ("2901", "Characteristic User Description"),
    ("2902", "Client Characteristic Configuration"),
    ("2903", "Server Characteristic Configuration"),
    ("2904", "Characteristic Presentation Format"),
    ("2905", "Characteristic Aggregate Format"),
    ("2906", "Valid Range"),
    ("2907", "External Report Reference"),
    ("2908", "Report Reference"),
    ("2909", "Number of Digitals"),
    ("290a", "Value Trigger Setting"),
    ("290b", "Environmental Sensing Configuration"),
    ("290c", "Environmental Sensing Measurement"),
    ("290d", "Environmental Sensing Trigger Setting"),
    ("290e", "Time Trigger Setting"),
];

/// Return the Bluetooth Base UUID alias for a full 128-bit UUID, if it has one.
pub fn base_uuid_short(uuid: &str) -> Option<String> {
    let lower = uuid.trim().to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('-').collect();
    if parts.len() != 5 {
        return None;
    }
    let base_tail = parts[1] == "0000"
        && parts[2] == "1000"
        && parts[3] == "8000"
        && parts[4] == "00805f9b34fb";
    if !base_tail || parts[0].len() != 8 || !parts[0].starts_with("0000") {
        return None;
    }
    let low = &parts[0][4..8];
    if low.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(low.to_string())
    } else {
        None
    }
}

/// Look up a human readable name for a GATT UUID (service, characteristic or descriptor).
pub fn name_for(uuid: &str) -> Option<&'static str> {
    let short = base_uuid_short(uuid)?;
    NAMES
        .iter()
        .find(|(alias, _)| *alias == short)
        .map(|(_, name)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_known_uuids() {
        assert_eq!(name_for("0000180f-0000-1000-8000-00805f9b34fb"), Some("Battery Service"));
        assert_eq!(name_for("00002A19-0000-1000-8000-00805F9B34FB"), Some("Battery Level"));
        assert_eq!(
            name_for("00002902-0000-1000-8000-00805f9b34fb"),
            Some("Client Characteristic Configuration")
        );
    }

    #[test]
    fn ignores_unknown_and_vendor_uuids() {
        assert_eq!(name_for("0000ffff-0000-1000-8000-00805f9b34fb"), None);
        assert_eq!(name_for("6e400001-b5a3-f393-e0a9-e50e24dcca9e"), None);
        assert_eq!(base_uuid_short("12345678-0000-1000-8000-00805f9b34fb"), None);
    }

    #[test]
    fn resolves_services_characteristics_and_descriptors() {
        assert_eq!(name_for(&base_uuid("180f")), Some("Battery Service"));
        assert_eq!(name_for(&base_uuid("180a")), Some("Device Information"));
        assert_eq!(name_for(&base_uuid("2a00")), Some("Device Name"));
        assert_eq!(name_for(&base_uuid("2a19")), Some("Battery Level"));
        assert_eq!(name_for(&base_uuid("2a29")), Some("Manufacturer Name String"));
        assert_eq!(name_for(&base_uuid("2a37")), Some("Heart Rate Measurement"));
        assert_eq!(
            name_for(&base_uuid("2902")),
            Some("Client Characteristic Configuration")
        );
        assert_eq!(name_for(&base_uuid("2901")), Some("Characteristic User Description"));
    }

    #[test]
    fn base_uuid_short_accepts_case_and_whitespace() {
        assert_eq!(
            base_uuid_short("  0000180F-0000-1000-8000-00805F9B34FB  ").as_deref(),
            Some("180f")
        );
        assert_eq!(base_uuid_short(&base_uuid("2a19")).as_deref(), Some("2a19"));
    }

    #[test]
    fn base_uuid_short_rejects_non_base_uuids() {
        let bad = [
            "",
            "180f",
            "0000180f-0000-1000-8000",
            "0000180f-0000-1000-8000-00805f9b34fb-00",
            "0000180f-1111-1000-8000-00805f9b34fb",
            "0000180f-0000-2222-8000-00805f9b34fb",
            "0000180f-0000-1000-3333-00805f9b34fb",
            "0000180f-0000-1000-8000-444444444444",
            "0000zzzz-0000-1000-8000-00805f9b34fb",
            "0000180f0-0000-1000-8000-00805f9b34fb",
            "1234180f-0000-1000-8000-00805f9b34fb",
        ];
        for uuid in bad {
            assert_eq!(base_uuid_short(uuid), None, "{uuid}");
        }
    }

    #[test]
    fn name_for_handles_malformed_and_unknown_input() {
        assert_eq!(name_for(""), None);
        assert_eq!(name_for("180f"), None);
        assert_eq!(name_for("0000180f-0000-1000-8000-00805f9b34fb-extra"), None);
    }

    #[test]
    fn table_aliases_are_unique_lowercase_hex_and_named() {
        let mut seen = std::collections::HashSet::new();
        for &(alias, name) in NAMES {
            assert_eq!(alias.len(), 4, "{alias}");
            assert!(
                alias.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
                "{alias} is not lowercase hex"
            );
            assert!(!name.trim().is_empty(), "{alias} has no name");
            assert!(seen.insert(alias), "duplicate alias {alias}");
        }
    }

    #[test]
    fn every_table_entry_resolves_through_name_for() {
        for &(alias, name) in NAMES {
            assert_eq!(name_for(&base_uuid(alias)), Some(name), "{alias}");
        }
    }

    fn base_uuid(short: &str) -> String {
        format!("0000{short}-0000-1000-8000-00805f9b34fb")
    }
}
