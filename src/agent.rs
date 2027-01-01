//! BlueZ pairing agent: registers one `org.bluez.Agent1` object for all
//! adapters and releases it on shutdown.

use zbus::proxy;
use zbus::{Connection, OwnedObjectPath};

use crate::state::{AgentStatus, AppState, PairingWindow};

pub const AGENT_PATH: &str = "/org/webble/agent";
pub const AGENT_CAPABILITY: &str = "NoInputNoOutput";

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
pub enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
}

fn rejected() -> AgentError {
    AgentError::Rejected("No active pairing request".into())
}

pub struct Agent {
    pairing: PairingWindow,
}

impl Agent {
    fn new(pairing: PairingWindow) -> Self {
        Self { pairing }
    }

    fn ensure_pairing_active(&self) -> Result<(), AgentError> {
        if self.pairing.is_active() {
            Ok(())
        } else {
            Err(rejected())
        }
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    async fn release(&self) -> Result<(), AgentError> {
        Ok(())
    }

    async fn request_pin_code(&self, _device: OwnedObjectPath) -> Result<String, AgentError> {
        Err(rejected())
    }

    async fn display_pin_code(
        &self,
        _device: OwnedObjectPath,
        _pincode: String,
    ) -> Result<(), AgentError> {
        self.ensure_pairing_active()
    }

    async fn request_passkey(&self, _device: OwnedObjectPath) -> Result<u32, AgentError> {
        Err(rejected())
    }

    async fn display_passkey(
        &self,
        _device: OwnedObjectPath,
        _passkey: u32,
        _entered: u16,
    ) -> Result<(), AgentError> {
        self.ensure_pairing_active()
    }

    async fn request_confirmation(
        &self,
        _device: OwnedObjectPath,
        _passkey: u32,
    ) -> Result<(), AgentError> {
        self.ensure_pairing_active()
    }

    async fn request_authorization(&self, _device: OwnedObjectPath) -> Result<(), AgentError> {
        self.ensure_pairing_active()
    }

    async fn authorize_service(
        &self,
        _device: OwnedObjectPath,
        _uuid: String,
    ) -> Result<(), AgentError> {
        self.ensure_pairing_active()
    }

    async fn cancel(&self) -> Result<(), AgentError> {
        self.ensure_pairing_active()
    }
}

#[proxy(
    interface = "org.bluez.AgentManager1",
    default_service = "org.bluez",
    default_path = "/org/bluez"
)]
trait AgentManager1 {
    fn register_agent(&self, agent: OwnedObjectPath, capability: &str) -> zbus::Result<()>;
    fn unregister_agent(&self, agent: OwnedObjectPath) -> zbus::Result<()>;
    fn request_default_agent(&self, agent: OwnedObjectPath) -> zbus::Result<()>;
}

async fn manager_proxy(conn: &Connection) -> zbus::Result<AgentManager1Proxy<'_>> {
    AgentManager1Proxy::builder(conn).build().await
}

fn agent_path() -> zbus::Result<OwnedObjectPath> {
    OwnedObjectPath::try_from(AGENT_PATH).map_err(|_| zbus::Error::InvalidObjectPath)
}

/// Expose the agent object and register it once with BlueZ. The returned error
/// is also stored in the state so pairing can report it later.
pub async fn register(state: &AppState) -> Result<(), zbus::Error> {
    let path = agent_path()?;
    let registered = async {
        if state
            .conn
            .object_server()
            .at(AGENT_PATH, Agent::new(state.pairing_window()))
            .await?
            .is_some()
        {
            return Err(zbus::Error::Failure(format!(
                "Agent object already exists at {AGENT_PATH}"
            )));
        }
        let manager = manager_proxy(&state.conn).await?;
        manager
            .register_agent(path.clone(), AGENT_CAPABILITY)
            .await?;
        Ok::<(), zbus::Error>(())
    }
    .await;

    if let Err(err) = registered {
        state.set_agent_status(AgentStatus::Failed(err.to_string()));
        return Err(err);
    }

    state.set_agent_status(AgentStatus::Registered);
    let manager = manager_proxy(&state.conn).await;
    let default_result = match manager {
        Ok(manager) => manager.request_default_agent(path).await,
        Err(err) => Err(err),
    };
    if let Err(err) = default_result {
        tracing::warn!("agent: could not request the BlueZ default pairing agent: {err}");
    }
    Ok(())
}

/// Unregister the agent from BlueZ. Skips the call when registration failed.
pub async fn unregister(state: &AppState) -> Result<(), zbus::Error> {
    if state.agent_status() != AgentStatus::Registered {
        return Ok(());
    }
    let result = async {
        let path = agent_path()?;
        let manager = manager_proxy(&state.conn).await?;
        manager.unregister_agent(path).await
    }
    .await;
    state.set_agent_status(AgentStatus::Unregistered);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock_bluez::MockBluez;

    async fn test_state() -> (AppState, MockBluez) {
        let (mock, conn) = MockBluez::start().await;
        (AppState::new(conn), mock)
    }

    #[tokio::test]
    async fn register_uses_fixed_path_and_capability_then_requests_default_agent() {
        let (state, mock) = test_state().await;
        register(&state).await.unwrap();
        assert_eq!(state.agent_status(), AgentStatus::Registered);

        let calls = mock.calls();
        let agent_calls: Vec<_> = calls
            .iter()
            .filter(|c| c.interface == "org.bluez.AgentManager1")
            .collect();
        assert_eq!(agent_calls.len(), 2);
        assert_eq!(agent_calls[0].member, "RegisterAgent");
        assert_eq!(
            agent_calls[0].args,
            ["/org/webble/agent", "NoInputNoOutput"]
        );
        assert_eq!(agent_calls[1].member, "RequestDefaultAgent");
        assert_eq!(agent_calls[1].args, ["/org/webble/agent"]);
    }

    #[tokio::test]
    async fn register_failure_records_failed_status_and_keeps_app_usable() {
        let (state, mock) = test_state().await;
        mock.fail_next(
            "RegisterAgent",
            "org.bluez.Error.AlreadyExists",
            "agent already registered",
        );
        let err = register(&state).await.unwrap_err();
        assert!(
            err.to_string()
                .to_lowercase()
                .contains("agent already registered"),
            "{err}"
        );
        assert!(matches!(state.agent_status(), AgentStatus::Failed(_)));
        assert!(!mock
            .calls()
            .iter()
            .any(|c| c.member == "RequestDefaultAgent"));
        let _router: axum::Router = crate::api::router().with_state(state);
    }

    #[tokio::test]
    async fn request_default_agent_failure_keeps_agent_registered() {
        let (state, mock) = test_state().await;
        mock.fail_next(
            "RequestDefaultAgent",
            "org.bluez.Error.AlreadyExists",
            "another default agent",
        );
        register(&state).await.unwrap();
        assert_eq!(state.agent_status(), AgentStatus::Registered);
        assert!(mock
            .calls()
            .iter()
            .any(|c| c.member == "RequestDefaultAgent"));
    }

    #[tokio::test]
    async fn unregister_calls_agent_manager_once_and_clears_status() {
        let (state, mock) = test_state().await;
        register(&state).await.unwrap();
        unregister(&state).await.unwrap();
        assert_eq!(state.agent_status(), AgentStatus::Unregistered);

        let calls = mock.calls();
        let unregisters: Vec<_> = calls
            .iter()
            .filter(|c| c.member == "UnregisterAgent")
            .collect();
        assert_eq!(unregisters.len(), 1);
        assert_eq!(unregisters[0].args, ["/org/webble/agent"]);
    }

    #[tokio::test]
    async fn unregister_failure_returns_error_and_still_clears_status() {
        let (state, mock) = test_state().await;
        register(&state).await.unwrap();
        mock.fail_next(
            "UnregisterAgent",
            "org.bluez.Error.DoesNotExist",
            "not registered",
        );
        assert!(unregister(&state).await.is_err());
        assert_eq!(state.agent_status(), AgentStatus::Unregistered);
    }

    #[tokio::test]
    async fn unregister_skips_call_when_registration_failed() {
        let (state, mock) = test_state().await;
        mock.fail_next(
            "RegisterAgent",
            "org.bluez.Error.AlreadyExists",
            "agent already registered",
        );
        register(&state).await.unwrap_err();
        unregister(&state).await.unwrap();
        assert!(!mock.calls().iter().any(|c| c.member == "UnregisterAgent"));
    }

    #[tokio::test]
    async fn agent_requests_reject_outside_pairing_window_with_bluez_error_name() {
        use zbus::DBusError;

        let (state, _mock) = test_state().await;
        let agent = Agent::new(state.pairing_window());
        let path = OwnedObjectPath::try_from("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF").unwrap();
        let errors = [
            agent
                .request_confirmation(path.clone(), 123456)
                .await
                .unwrap_err(),
            agent.request_authorization(path.clone()).await.unwrap_err(),
            agent
                .authorize_service(path.clone(), "0000180f-0000-1000-8000-00805f9b34fb".into())
                .await
                .unwrap_err(),
        ];
        for err in errors {
            assert!(matches!(err, AgentError::Rejected(_)));
            assert_eq!(err.name().to_string(), "org.bluez.Error.Rejected");
        }
    }

    #[tokio::test]
    async fn agent_requests_are_accepted_during_pairing_window() {
        let (state, _mock) = test_state().await;
        let agent = Agent::new(state.pairing_window());
        let path = OwnedObjectPath::try_from("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF").unwrap();
        let guard = state.begin_pairing().unwrap();

        assert!(agent
            .request_confirmation(path.clone(), 123456)
            .await
            .is_ok());
        assert!(agent.request_authorization(path.clone()).await.is_ok());
        assert!(agent
            .authorize_service(path.clone(), "0000180f-0000-1000-8000-00805f9b34fb".into())
            .await
            .is_ok());

        drop(guard);
        assert!(agent
            .request_confirmation(path.clone(), 123456)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn adapter_changes_do_not_register_the_agent_again() {
        let (state, mock) = test_state().await;
        register(&state).await.unwrap();
        crate::bluez::start_event_loop(&state).await.unwrap();

        mock.emit_interfaces_added(
            "/org/bluez/hci0",
            std::collections::HashMap::from([(
                "org.bluez.Adapter1".to_string(),
                std::collections::HashMap::from([(
                    "Powered".to_string(),
                    zbus::OwnedVariant::from(true),
                )]),
            )]),
        )
        .await
        .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        mock.emit_interfaces_removed("/org/bluez/hci0", &["org.bluez.Adapter1".to_string()])
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        let registrations = mock
            .calls()
            .iter()
            .filter(|c| c.member == "RegisterAgent")
            .count();
        assert_eq!(registrations, 1);
    }
}
