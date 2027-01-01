use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

/// An error that can be returned from an API handler. Always serialised as
/// `{ "error": "<message>" }` so the frontend can surface it directly.
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, message)
    }

    pub fn bad_gateway(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, message)
    }

    pub fn service_unavailable(message: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, message)
    }

    pub fn gateway_timeout(message: impl Into<String>) -> Self {
        Self::new(StatusCode::GATEWAY_TIMEOUT, message)
    }

    pub fn _internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.status)
    }
}

impl std::error::Error for ApiError {}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

/// Translate a zbus / BlueZ error into a friendly [`ApiError`].
///
/// `action` describes what was being attempted, e.g. "Connection failed".
pub fn zbus_error(action: &str, err: zbus::Error) -> ApiError {
    // zbus reports error replies with well-known `org.freedesktop.DBus.Error.*`
    // names (ServiceUnknown, UnknownObject, AccessDenied, ...) as `Error::FDO`,
    // not `Error::MethodError`, so normalise both to name + detail first.
    let (name, detail) = match &err {
        zbus::Error::MethodError(name, detail, _) => (
            name.to_string(),
            detail.as_deref().unwrap_or_default().trim().to_string(),
        ),
        zbus::Error::FDO(fdo) => {
            use zbus::DBusError;
            (
                fdo.name().to_string(),
                fdo.description().unwrap_or_default().trim().to_string(),
            )
        }
        other => return ApiError::bad_gateway(format!("{action}: {other}")),
    };
    let with_detail = |base: &str| {
        if detail.is_empty() {
            base.to_string()
        } else {
            format!("{base} ({detail})")
        }
    };
    match name.as_str() {
        "org.bluez.Error.NotReady" => ApiError::conflict(format!(
            "Bluetooth adapter is not ready{}",
            if detail.is_empty() {
                ". Is the adapter powered on?".to_string()
            } else {
                format!(" ({detail})")
            }
        )),
        "org.bluez.Error.InProgress" => {
            ApiError::conflict(with_detail("Operation already in progress"))
        }
        "org.bluez.Error.AlreadyExists" => ApiError::conflict(with_detail("Already exists")),
        "org.bluez.Error.DoesNotExist" => ApiError::not_found(with_detail("Not found")),
        "org.bluez.Error.NotConnected" => {
            ApiError::conflict(with_detail("Device is not connected"))
        }
        "org.bluez.Error.NotAvailable" => ApiError::conflict(with_detail("Not available")),
        "org.bluez.Error.NotPermitted" | "org.bluez.Error.NotAllowed" => {
            ApiError::forbidden(with_detail("Operation not permitted"))
        }
        "org.bluez.Error.NotAuthorized" => ApiError::forbidden(with_detail(
            "Not authorized. The device may need to be paired or trusted first",
        )),
        "org.bluez.Error.NotSupported" => {
            ApiError::bad_request(with_detail("Operation not supported"))
        }
        "org.bluez.Error.InvalidArguments" | "org.bluez.Error.InvalidValueLength" => {
            ApiError::bad_request(with_detail("Invalid arguments"))
        }
        "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner" => {
            ApiError::service_unavailable("BlueZ is not available. Is bluetoothd running?")
        }
        "org.freedesktop.DBus.Error.UnknownObject" => ApiError::not_found(
            "The Bluetooth object no longer exists. Reconnect the device and try again.",
        ),
        "org.freedesktop.DBus.Error.AccessDenied" => {
            ApiError::forbidden("D-Bus access denied. Check the BlueZ D-Bus policy.")
        }
        _ => {
            let base = if detail.is_empty() {
                format!("{action} ({name})")
            } else {
                format!("{action}: {detail}")
            };
            ApiError::bad_gateway(base)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    /// Build an error reply the way zbus receives it from a real D-Bus call and
    /// convert it to `zbus::Error`, so the tests exercise the same variants the
    /// server sees in production (including `Error::FDO`).
    fn reply_error(name: &str, detail: &str) -> zbus::Error {
        let call = zbus::Message::method_call("/org/bluez/hci0", "StartDiscovery")
            .build(&())
            .unwrap();
        zbus::Message::error(&call.header(), name)
            .build(&detail)
            .unwrap()
            .into()
    }

    #[test]
    fn constructors_set_the_expected_status() {
        assert_eq!(ApiError::bad_request("x").status, StatusCode::BAD_REQUEST);
        assert_eq!(ApiError::not_found("x").status, StatusCode::NOT_FOUND);
        assert_eq!(ApiError::conflict("x").status, StatusCode::CONFLICT);
        assert_eq!(ApiError::forbidden("x").status, StatusCode::FORBIDDEN);
        assert_eq!(ApiError::bad_gateway("x").status, StatusCode::BAD_GATEWAY);
        assert_eq!(
            ApiError::service_unavailable("x").status,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            ApiError::gateway_timeout("x").status,
            StatusCode::GATEWAY_TIMEOUT
        );
        assert_eq!(ApiError::_internal("x").status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            ApiError::new(StatusCode::IM_A_TEAPOT, "short and stout").status,
            StatusCode::IM_A_TEAPOT
        );
    }

    #[test]
    fn display_includes_message_and_status() {
        assert_eq!(
            ApiError::conflict("Device is busy").to_string(),
            "Device is busy (409 Conflict)"
        );
    }

    #[tokio::test]
    async fn into_response_serialises_the_error_json() {
        let response = ApiError::not_found("Unknown device: hci0:AA").into_response();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json"
        );
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            json!({ "error": "Unknown device: hci0:AA" })
        );
    }

    #[test]
    fn maps_known_bluez_errors() {
        let cases: &[(&str, &str, StatusCode, &str)] = &[
            (
                "org.bluez.Error.NotReady",
                "",
                StatusCode::CONFLICT,
                "Bluetooth adapter is not ready. Is the adapter powered on?",
            ),
            (
                "org.bluez.Error.NotReady",
                "adapter is off",
                StatusCode::CONFLICT,
                "Bluetooth adapter is not ready (adapter is off)",
            ),
            (
                "org.bluez.Error.InProgress",
                "pairing underway",
                StatusCode::CONFLICT,
                "Operation already in progress (pairing underway)",
            ),
            (
                "org.bluez.Error.AlreadyExists",
                "",
                StatusCode::CONFLICT,
                "Already exists",
            ),
            (
                "org.bluez.Error.DoesNotExist",
                "no such device",
                StatusCode::NOT_FOUND,
                "Not found (no such device)",
            ),
            (
                "org.bluez.Error.NotConnected",
                "",
                StatusCode::CONFLICT,
                "Device is not connected",
            ),
            (
                "org.bluez.Error.NotAvailable",
                "",
                StatusCode::CONFLICT,
                "Not available",
            ),
            (
                "org.bluez.Error.NotPermitted",
                "",
                StatusCode::FORBIDDEN,
                "Operation not permitted",
            ),
            (
                "org.bluez.Error.NotAllowed",
                "",
                StatusCode::FORBIDDEN,
                "Operation not permitted",
            ),
            (
                "org.bluez.Error.NotAuthorized",
                "",
                StatusCode::FORBIDDEN,
                "Not authorized. The device may need to be paired or trusted first",
            ),
            (
                "org.bluez.Error.NotSupported",
                "",
                StatusCode::BAD_REQUEST,
                "Operation not supported",
            ),
            (
                "org.bluez.Error.InvalidArguments",
                "bad options",
                StatusCode::BAD_REQUEST,
                "Invalid arguments (bad options)",
            ),
            (
                "org.bluez.Error.InvalidValueLength",
                "",
                StatusCode::BAD_REQUEST,
                "Invalid arguments",
            ),
        ];

        for &(name, detail, status, message) in cases {
            let err = zbus_error("Operation failed", reply_error(name, detail));
            assert_eq!(err.status, status, "{name} ({detail})");
            assert_eq!(err.message, message, "{name} ({detail})");
        }
    }

    #[test]
    fn maps_dbus_errors_that_zbus_wraps_as_fdo() {
        let cases: &[(&str, &str, StatusCode, &str)] = &[
            (
                "org.freedesktop.DBus.Error.ServiceUnknown",
                "org.bluez was not provided by any .service files",
                StatusCode::SERVICE_UNAVAILABLE,
                "BlueZ is not available. Is bluetoothd running?",
            ),
            (
                "org.freedesktop.DBus.Error.NameHasNoOwner",
                "",
                StatusCode::SERVICE_UNAVAILABLE,
                "BlueZ is not available. Is bluetoothd running?",
            ),
            (
                "org.freedesktop.DBus.Error.UnknownObject",
                "",
                StatusCode::NOT_FOUND,
                "The Bluetooth object no longer exists. Reconnect the device and try again.",
            ),
            (
                "org.freedesktop.DBus.Error.AccessDenied",
                "",
                StatusCode::FORBIDDEN,
                "D-Bus access denied. Check the BlueZ D-Bus policy.",
            ),
        ];

        for &(name, detail, status, message) in cases {
            let raw = reply_error(name, detail);
            assert!(
                matches!(raw, zbus::Error::FDO(_)),
                "{name} should arrive as Error::FDO, got {raw:?}"
            );
            let err = zbus_error("Operation failed", raw);
            assert_eq!(err.status, status, "{name}");
            assert_eq!(err.message, message, "{name}");
        }
    }

    #[test]
    fn falls_back_to_bad_gateway_for_unknown_method_errors() {
        let err = zbus_error("Connection failed", reply_error("org.bluez.Error.Failed", "boom"));
        assert_eq!(err.status, StatusCode::BAD_GATEWAY);
        assert_eq!(err.message, "Connection failed: boom");

        let err = zbus_error(
            "Connection failed",
            reply_error("org.bluez.Error.Failed", "  spaced out  "),
        );
        assert_eq!(err.message, "Connection failed: spaced out");

        let err = zbus_error("Connection failed", reply_error("org.bluez.Error.Failed", ""));
        assert_eq!(err.status, StatusCode::BAD_GATEWAY);
        assert_eq!(err.message, "Connection failed (org.bluez.Error.Failed)");

        let err = zbus_error("Pairing failed", reply_error("org.example.Error.Oops", "oops"));
        assert_eq!(err.status, StatusCode::BAD_GATEWAY);
        assert_eq!(err.message, "Pairing failed: oops");
    }

    #[test]
    fn other_fdo_errors_and_plain_zbus_errors_become_bad_gateway() {
        let err = zbus_error(
            "Connection failed",
            zbus::Error::FDO(Box::new(zbus::fdo::Error::Failed("boom".into()))),
        );
        assert_eq!(err.status, StatusCode::BAD_GATEWAY);
        assert_eq!(err.message, "Connection failed: boom");

        let err = zbus_error("Read failed", zbus::Error::Failure("oops".into()));
        assert_eq!(err.status, StatusCode::BAD_GATEWAY);
        assert_eq!(err.message, "Read failed: oops");
    }
}
