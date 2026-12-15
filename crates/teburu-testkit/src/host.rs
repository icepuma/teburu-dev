//! Deterministic runtime host/input-provider helpers built on
//! `teburu-runtime`'s `MockHost`.
//!
//! The helpers never perform ambient I/O; capabilities and inputs are answered
//! from explicit in-memory fixtures only.

pub use teburu_calc::MockEnvironment as EnvironmentFixture;
pub use teburu_runtime::host::{HostProvider, HostProviderDescriptor, MockHost, MockHttpOutcome};
pub use teburu_runtime::request::{
    CapabilityKind, CapabilityRequest, CapabilityResult, ClipboardOperation, HttpMethod,
    HttpRequestSpec, HttpResponse, InputRequest, InputResponse, VfsOperation, VfsResult,
};
pub use teburu_runtime::value::InputValue;

/// Creates an empty deterministic mock host with secure defaults (request
/// allowlists enforced, no ambient filesystem/network/environment access).
#[must_use]
pub fn fake_host() -> MockHost {
    MockHost::new()
}

/// Creates a mock host with one scripted input response keyed by request id or
/// spec name.
#[must_use]
pub fn host_with_input(key: impl Into<String>, value: InputValue) -> MockHost {
    MockHost::new().with_input_response(key, value)
}

/// Creates a mock host preloaded with an environment map entry and a VFS file.
#[must_use]
pub fn host_with_environment_and_vfs(
    environment_name: impl Into<String>,
    environment_value: impl Into<String>,
    vfs_path: &str,
    vfs_bytes: impl Into<Vec<u8>>,
) -> MockHost {
    MockHost::new()
        .with_environment(environment_name, environment_value)
        .with_vfs_file(vfs_path, vfs_bytes)
}
