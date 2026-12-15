//! Deterministic host-service boundary for the VBA interpreter.
//!
//! The interpreter never reads ambient time, randomness, locale, filesystem,
//! network, or UI. Host-dependent values flow through [`HostServices`]. The
//! default implementation returns "unavailable" for clock, messages, inputs,
//! and environment lookups so tests and embedders must opt in explicitly.
//!
//! Asynchronous capability/input requests are modeled by [`PendingRequest`]
//! and [`HostReply`]. In this slice requests return immediately; a `Pending`
//! reply is surfaced as a typed suspension error and the interpreter state
//! structures (program, module state, object heap, Err/RNG state, and frames)
//! are kept separate from host services so a later slice can checkpoint and
//! resume them without changing the evaluator's value model.

use std::collections::BTreeMap;

use crate::capability::{CapabilityRequest, CapabilityResult};

/// Message event emitted by `MsgBox`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaMessage {
    /// Prompt text.
    pub prompt: String,
    /// VBA `MsgBox` button constant value.
    pub buttons: u32,
    /// Optional title text.
    pub title: String,
    /// VBA `MsgBox` icon/type constant value.
    pub kind: u32,
}

/// Input request emitted by `InputBox`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaInputRequest {
    /// Prompt text.
    pub prompt: String,
    /// Optional title text.
    pub title: String,
    /// Default value text.
    pub default_value: String,
    /// Optional VBA input type (`vbTextCompare`-style constant value).
    pub kind: u32,
}

/// Kind of a pending host request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RequestKind {
    /// A prompt/input request.
    Input,
    /// A message response/acknowledgement request.
    Message,
    /// A host capability request (VFS, network, environment, ...).
    Capability,
}

/// Serializable description of work the interpreter is waiting for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRequest {
    /// Stable request id for correlating host responses.
    pub id: String,
    /// Request category.
    pub kind: RequestKind,
    /// Human-readable prompt/summary.
    pub prompt: String,
    /// Deterministic detail payload (for example capability name/arguments).
    pub details: String,
}

impl PendingRequest {
    /// Creates a pending request descriptor.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        kind: RequestKind,
        prompt: impl Into<String>,
        details: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            kind,
            prompt: prompt.into(),
            details: details.into(),
        }
    }
}

/// Synchronous host reply that may be ready, pending, or denied.
#[derive(Debug, Clone, PartialEq)]
pub enum HostReply<T> {
    /// Host resolved the request immediately.
    Ready(T),
    /// Host needs execution to suspend until the request is fulfilled.
    Pending(PendingRequest),
    /// Host denied the capability/request.
    Denied {
        /// Stable diagnostic code.
        code: String,
        /// Human-readable explanation.
        detail: String,
    },
}

/// Host-service trait injected into an interpreter.
///
/// All methods have deterministic defaults that deny or omit ambient access.
pub trait HostServices {
    /// Current wall clock as a VBA date serial, or `None` if unavailable.
    fn now_serial(&mut self) -> Option<f64> {
        None
    }

    /// Seconds since midnight for `Timer`, or `None` if unavailable.
    fn timer_seconds(&mut self) -> Option<f64> {
        None
    }

    /// Deterministic locale tag (for example `en-US`). Formatting and
    /// date/time names derive from the locale helper methods below and never
    /// read the host process locale.
    fn locale(&self) -> &str {
        "en-US"
    }

    /// Deterministic text code page used by `*B` byte-string functions and
    /// `StrConv` ANSI/Unicode conversions. Defaults to UTF-8 (`65001`);
    /// hosts may inject a legacy Windows code page such as `1252`.
    fn code_page(&self) -> u16 {
        65001
    }

    /// Localized month name (1..=12), full or abbreviated, derived from
    /// [`Self::locale`] unless overridden by the host.
    fn locale_month_name(&self, month: u32, abbreviate: bool) -> Option<String> {
        crate::datetime::month_name_for_locale(self.locale(), month, abbreviate)
    }

    /// Localized weekday name (Sunday=1..Saturday=7), full or abbreviated.
    fn locale_weekday_name(&self, weekday: u32, abbreviate: bool) -> Option<String> {
        crate::datetime::weekday_name_for_locale(self.locale(), weekday, abbreviate)
    }

    /// Deterministic date separator character.
    fn date_separator(&self) -> char {
        '/'
    }

    /// Deterministic time separator character.
    fn time_separator(&self) -> char {
        ':'
    }

    /// Deterministic decimal separator character.
    fn decimal_separator(&self) -> char {
        if self.locale().to_ascii_lowercase().starts_with("fr")
            || self.locale().to_ascii_lowercase().starts_with("de")
            || self.locale().to_ascii_lowercase().starts_with("es")
        {
            ','
        } else {
            '.'
        }
    }

    /// Deterministic thousands separator character.
    fn thousands_separator(&self) -> char {
        if self.decimal_separator() == ',' {
            '.'
        } else {
            ','
        }
    }

    /// Deterministic currency symbol for named/localized formats.
    fn currency_symbol(&self) -> &str {
        let lower = self.locale().to_ascii_lowercase();
        if lower.starts_with("fr") || lower.starts_with("de") || lower.starts_with("es") {
            "€"
        } else if lower.starts_with("ja") {
            "¥"
        } else if lower == "en-gb" {
            "£"
        } else {
            "$"
        }
    }

    /// Deterministic short-date pattern for the injected locale.
    fn locale_short_date_pattern(&self) -> String {
        let lower = self.locale().to_ascii_lowercase();
        if lower.starts_with("fr") || lower.starts_with("de") || lower.starts_with("es") {
            "dd/mm/yyyy".to_string()
        } else {
            "m/d/yyyy".to_string()
        }
    }

    /// Deterministic long-date pattern for the injected locale.
    fn locale_long_date_pattern(&self) -> String {
        let lower = self.locale().to_ascii_lowercase();
        if lower.starts_with("fr") || lower.starts_with("de") || lower.starts_with("es") {
            "dddd d mmmm yyyy".to_string()
        } else {
            "dddd, mmmm d, yyyy".to_string()
        }
    }

    /// Deterministic long-time pattern for the injected locale.
    fn locale_long_time_pattern(&self) -> String {
        let lower = self.locale().to_ascii_lowercase();
        if lower.starts_with("fr") || lower.starts_with("de") || lower.starts_with("es") {
            "hh:mm:ss".to_string()
        } else {
            "h:mm:ss AM/PM".to_string()
        }
    }

    /// Deterministic short-time pattern for the injected locale (24-hour).
    fn locale_short_time_pattern(&self) -> String {
        "hh:mm".to_string()
    }

    /// Seed used by `Randomize` without an argument.
    fn random_seed(&mut self) -> Option<u64> {
        Some(0x9E37_79B9_7F4A_7C15)
    }

    /// Emits a `MsgBox` message event. Return `true` when the host accepted
    /// the message (the call returns `vbOK` = 1); `false` yields a typed
    /// capability-unavailable diagnostic.
    fn emit_message(&mut self, message: &VbaMessage) -> bool {
        let _ = message;
        false
    }

    /// Requests an `InputBox` value from the host.
    fn request_input(&mut self, request: &VbaInputRequest) -> HostReply<String> {
        HostReply::Denied {
            code: "vba.capability.input_unavailable".to_string(),
            detail: format!("no host input provider for prompt '{}'", request.prompt),
        }
    }

    /// Reads an environment variable from a host-supplied bounded map.
    fn environ(&mut self, name: &str) -> Option<String> {
        let _ = name;
        None
    }

    /// Emits a `MsgBox` message and requests the chosen button response.
    ///
    /// The default implementation preserves compatibility with hosts that
    /// implement [`HostServices::emit_message`]: accepting the message yields
    /// `vbOK` (1). Hosts that suspend on message responses override this
    /// method and return [`HostReply::Pending`].
    fn respond_message(&mut self, message: &VbaMessage) -> HostReply<u32> {
        if self.emit_message(message) {
            HostReply::Ready(1)
        } else {
            HostReply::Denied {
                code: "vba.capability.message_unavailable".to_string(),
                detail: format!("no host message sink accepted prompt '{}'", message.prompt),
            }
        }
    }

    /// Resolves a typed capability request (VFS, HTTP(S), environment,
    /// clipboard, file picker, form, host object, external data).
    ///
    /// The default denies every capability; hosts opt in explicitly.
    fn resolve_capability(&mut self, request: &CapabilityRequest) -> HostReply<CapabilityResult> {
        if let crate::capability::CapabilityKind::EnvironmentLookup { name } = &request.kind {
            return match self.environ(name) {
                Some(value) => HostReply::Ready(CapabilityResult::Environment(Some(value))),
                None => HostReply::Denied {
                    code: "vba.capability.environment_unavailable".to_string(),
                    detail: format!("host environment map has no entry '{name}'"),
                },
            };
        }
        if let crate::capability::CapabilityKind::HostControl(operation) = &request.kind {
            return match operation {
                crate::capability::HostControlOperation::DoEvents => {
                    HostReply::Ready(CapabilityResult::HostControl)
                }
                other => HostReply::Denied {
                    code: "vba.capability.host_control_unavailable".to_string(),
                    detail: format!(
                        "host did not accept deterministic control '{}'",
                        other.name()
                    ),
                },
            };
        }
        HostReply::Denied {
            code: "vba.capability.unavailable".to_string(),
            detail: format!(
                "no host capability provider for {} request '{}'",
                request.kind_name(),
                request.id
            ),
        }
    }
}

/// Default deterministic host with no clock, no inputs, and no environment.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultHost;

impl HostServices for DefaultHost {}

/// Deterministic configurable host useful for tests and embedders.
#[derive(Debug, Clone, PartialEq)]
pub struct FixedHost {
    /// Fixed clock value as VBA date serial (`None` = unavailable).
    pub now_serial: Option<f64>,
    /// Fixed seconds-since-midnight (`None` = unavailable).
    pub timer_seconds: Option<f64>,
    /// Locale tag.
    pub locale: String,
    /// Deterministic text code page for `*B` byte functions (default UTF-8).
    pub code_page: u16,
    /// Seed returned for argument-less `Randomize`.
    pub rng_seed: u64,
    /// Recorded message events.
    pub messages: Vec<VbaMessage>,
    /// Whether messages are accepted (return `vbOK`) or rejected.
    pub accept_messages: bool,
    /// Queued synchronous responses to `InputBox`, consumed in order.
    pub inputs: Vec<String>,
    /// Host environment map for `Environ`.
    pub environment: BTreeMap<String, String>,
    /// Queued synchronous `MsgBox` button responses (`None` = defer when
    /// `defer_messages` is set, otherwise accept with `vbOK`).
    pub message_responses: Vec<u32>,
    /// When set, message responses suspend with `HostReply::Pending` unless a
    /// queued response exists.
    pub defer_messages: bool,
}

impl FixedHost {
    /// Creates a fixed host with a fixed clock serial and timer value.
    #[must_use]
    pub fn new(now_serial: f64, timer_seconds: f64) -> Self {
        Self {
            now_serial: Some(now_serial),
            timer_seconds: Some(timer_seconds),
            locale: "en-US".to_string(),
            code_page: 65001,
            rng_seed: 0x9E37_79B9_7F4A_7C15,
            messages: Vec::new(),
            accept_messages: false,
            inputs: Vec::new(),
            environment: BTreeMap::new(),
            message_responses: Vec::new(),
            defer_messages: false,
        }
    }

    /// Creates a host without clock capabilities (date/time calls report
    /// capability-unavailable diagnostics).
    #[must_use]
    pub fn without_clock() -> Self {
        Self {
            now_serial: None,
            timer_seconds: None,
            locale: "en-US".to_string(),
            code_page: 65001,
            rng_seed: 0x9E37_79B9_7F4A_7C15,
            messages: Vec::new(),
            accept_messages: false,
            inputs: Vec::new(),
            environment: BTreeMap::new(),
            message_responses: Vec::new(),
            defer_messages: false,
        }
    }

    /// Sets the deterministic RNG seed.
    #[must_use]
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.rng_seed = seed;
        self
    }

    /// Enables accepting messages (recording them in [`Self::messages`]).
    #[must_use]
    pub fn accepting_messages(mut self) -> Self {
        self.accept_messages = true;
        self
    }

    /// Queues an `InputBox` response.
    #[must_use]
    pub fn with_input(mut self, value: impl Into<String>) -> Self {
        self.inputs.push(value.into());
        self
    }

    /// Adds an environment variable entry.
    #[must_use]
    pub fn with_env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.environment.insert(name.into(), value.into());
        self
    }

    /// Queues a `MsgBox` button response value (for example `1` = OK, `6` = Yes).
    #[must_use]
    pub fn with_message_response(mut self, button: u32) -> Self {
        self.message_responses.push(button);
        self
    }

    /// Sets the deterministic locale tag.
    #[must_use]
    pub fn with_locale(mut self, locale: impl Into<String>) -> Self {
        self.locale = locale.into();
        self
    }

    /// Sets the deterministic byte-string code page.
    #[must_use]
    pub const fn with_code_page(mut self, code_page: u16) -> Self {
        self.code_page = code_page;
        self
    }

    /// Defers message responses (returns `HostReply::Pending`) until resumed.
    #[must_use]
    pub const fn deferring_messages(mut self) -> Self {
        self.defer_messages = true;
        self
    }
}

impl HostServices for FixedHost {
    fn now_serial(&mut self) -> Option<f64> {
        self.now_serial
    }

    fn timer_seconds(&mut self) -> Option<f64> {
        self.timer_seconds
    }

    fn locale(&self) -> &str {
        &self.locale
    }

    fn code_page(&self) -> u16 {
        self.code_page
    }

    fn random_seed(&mut self) -> Option<u64> {
        Some(self.rng_seed)
    }

    fn emit_message(&mut self, message: &VbaMessage) -> bool {
        self.messages.push(message.clone());
        self.accept_messages
    }

    fn request_input(&mut self, request: &VbaInputRequest) -> HostReply<String> {
        if self.inputs.is_empty() {
            return HostReply::Denied {
                code: "vba.capability.input_unavailable".to_string(),
                detail: format!("no queued input for prompt '{}'", request.prompt),
            };
        }
        HostReply::Ready(self.inputs.remove(0))
    }

    fn environ(&mut self, name: &str) -> Option<String> {
        self.environment.get(name).cloned()
    }

    fn respond_message(&mut self, message: &VbaMessage) -> HostReply<u32> {
        if !self.message_responses.is_empty() {
            self.messages.push(message.clone());
            return HostReply::Ready(self.message_responses.remove(0));
        }
        if self.defer_messages {
            self.messages.push(message.clone());
            return HostReply::Pending(PendingRequest::new(
                "host-message",
                RequestKind::Message,
                message.prompt.clone(),
                "msgbox",
            ));
        }
        if self.emit_message(message) {
            HostReply::Ready(1)
        } else {
            HostReply::Denied {
                code: "vba.capability.message_unavailable".to_string(),
                detail: format!("no host message sink accepted prompt '{}'", message.prompt),
            }
        }
    }

    fn resolve_capability(&mut self, request: &CapabilityRequest) -> HostReply<CapabilityResult> {
        if let crate::capability::CapabilityKind::HostControl(_) = &request.kind {
            return HostReply::Ready(CapabilityResult::HostControl);
        }
        if let crate::capability::CapabilityKind::EnvironmentLookup { name } = &request.kind {
            return match self.environ(name) {
                Some(value) => HostReply::Ready(CapabilityResult::Environment(Some(value))),
                None => HostReply::Denied {
                    code: "vba.capability.environment_unavailable".to_string(),
                    detail: format!("host environment map has no entry '{name}'"),
                },
            };
        }
        HostReply::Denied {
            code: "vba.capability.unavailable".to_string(),
            detail: format!(
                "no host capability provider for {} request '{}'",
                request.kind_name(),
                request.id
            ),
        }
    }
}

/// Deterministic SplitMix64-based pseudo-random generator for `Rnd`.
#[derive(Debug, Clone, PartialEq)]
pub struct VbaRng {
    state: u64,
    last: f32,
}

impl VbaRng {
    /// Creates an RNG seeded with `seed`.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed,
            last: 0.0,
        }
    }

    /// Reseeds the generator.
    pub fn reseed(&mut self, seed: u64) {
        self.state = seed;
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    /// Advances and returns the next `Single` value in `[0, 1)`.
    pub fn next_single(&mut self) -> f32 {
        let bits = (self.next_u64() >> 40) as u32;
        let value = (bits as f32) / 16_777_216.0;
        self.last = value;
        value
    }

    /// Returns the last generated value without advancing (`Rnd(0)`).
    #[must_use]
    pub fn last(&self) -> f32 {
        self.last
    }

    /// Reseeds from a negative argument and returns the next value.
    pub fn negative_seed(&mut self, value: f32) -> f32 {
        let seed = value.to_bits() as u64 ^ 0xA5A5_5A5A_5A5A_5A5A;
        self.reseed(seed);
        self.next_single()
    }
}

impl Default for VbaRng {
    fn default() -> Self {
        Self::new(0x9E37_79B9_7F4A_7C15)
    }
}
