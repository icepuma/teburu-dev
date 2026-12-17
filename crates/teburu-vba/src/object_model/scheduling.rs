//! Explicit host time and interruption events. No wall clock, background
//! execution, keyboard access or native application state.
use super::{
    CallArg, ObjectError, ObjectModelState, Value, bind_args, value_to_f64, value_to_string,
    value_truthy, vba_error,
};

const MAX_TIMERS: usize = 1024;
const DAY: i64 = 86400;

#[derive(Clone, Debug)]
struct Timer {
    at: i64,
    deadline: Option<i64>,
    name: String,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Services {
    now: Option<i64>,
    pending: Vec<Timer>,
    pub(super) checksum: Option<i32>,
    pub(super) cancel_mode: Option<i32>,
    interrupt_after: Option<u64>,
}

fn seconds(serial: f64) -> Result<i64, ObjectError> {
    if !(0.0..2958466.0).contains(&serial) {
        return Err(vba_error(5, "Invalid scheduler time"));
    }
    Ok((serial * DAY as f64).round() as i64)
}

fn timestamp(value: &Value, now: i64) -> Result<i64, ObjectError> {
    let serial = match value {
        Value::String(s) => {
            crate::datetime::parse_date_text(s).ok_or_else(|| vba_error(13, "Expected a time"))?
        }
        _ => value_to_f64(value)?,
    };
    let t = seconds(serial)?;
    Ok(if serial < 1.0 { now / DAY * DAY + t } else { t })
}

impl ObjectModelState {
    /// Enable OnTime and advance the virtual clock to an absolute VBA date.
    /// Use the same time origin as the injected Now service.
    ///
    /// # Errors
    /// Rejects invalid serials and backwards clock changes.
    pub fn advance_scheduler(&mut self, serial: f64) -> Result<(), ObjectError> {
        let now = seconds(serial)?;
        if self.services.now.is_some_and(|last| last > now) {
            return Err(vba_error(5, "Scheduler cannot move backwards"));
        }
        self.services.now = Some(now);
        self.services
            .pending
            .retain(|t| t.deadline.is_none_or(|d| now <= d));
        Ok(())
    }

    /// Inspect the next ready procedure without running it.
    #[must_use]
    pub fn ready_procedure(&self) -> Option<&str> {
        let now = self.services.now?;
        let first = self.services.pending.first()?;
        (first.at <= now).then_some(first.name.as_str())
    }

    /// Remove one ready procedure. The host must authorize each invocation
    /// separately. Use this method also to discard an unwanted timer.
    pub fn take_ready_procedure(&mut self) -> Option<String> {
        self.ready_procedure()?;
        Some(self.services.pending.remove(0).name)
    }

    /// Supply a host-specific signed checksum. None disables the extension.
    pub fn set_application_checksum(&mut self, value: Option<i32>) {
        self.services.checksum = value;
    }

    /// Enable the cancel-key property. Optionally inject one user
    /// interruption after this many statement operations across all frames.
    /// Resource limits and host session cancellation remain unconditional.
    pub fn configure_cancel_key(&mut self, after: Option<u64>) {
        self.services.cancel_mode = Some(1);
        self.services.interrupt_after = after;
    }

    pub(crate) fn poll_cancel_key(&mut self) -> Option<i32> {
        let left = self.services.interrupt_after.as_mut()?;
        if *left > 0 {
            *left -= 1;
            return None;
        }
        self.services.interrupt_after = None;
        self.services.cancel_mode
    }
    pub(crate) fn reset_cancel_key(&mut self) {
        self.services.interrupt_after = None;
        if self.services.cancel_mode.is_some() {
            self.services.cancel_mode = Some(1);
        }
    }
}

pub(super) fn schedule(
    state: &mut ObjectModelState,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let now = state.services.now.ok_or_else(|| {
        ObjectError::unsupported("Application.OnTime", "Enable the virtual scheduler first")
    })?;
    let fields = bind_args(
        "OnTime",
        &["EarliestTime", "Procedure", "LatestTime", "Schedule"],
        2,
        args,
    )?;
    let required = |i: usize| {
        fields[i]
            .as_ref()
            .ok_or_else(|| vba_error(449, "Missing OnTime argument"))
    };
    let at = timestamp(required(0)?, now)?;
    let name = value_to_string(required(1)?)?;
    if name.len() > 512
        || name.split('.').count() > 2
        || name.split('.').any(|s| {
            !s.starts_with(char::is_alphabetic)
                || !s.chars().all(|c| c.is_alphanumeric() || c == '_')
        })
    {
        return Err(vba_error(5, "Expected a local procedure name"));
    }
    let deadline = fields[2].as_ref().map(|v| timestamp(v, now)).transpose()?;
    if deadline.is_some_and(|d| d < at) {
        return Err(vba_error(5, "LatestTime precedes EarliestTime"));
    }
    let add = fields[3]
        .as_ref()
        .map(value_truthy)
        .transpose()?
        .unwrap_or(true);
    let queue = &mut state.services.pending;
    let existing = queue
        .iter()
        .position(|t| t.at == at && t.name.eq_ignore_ascii_case(&name));
    if !add {
        queue.remove(existing.ok_or_else(|| vba_error(1004, "No matching OnTime request"))?);
    } else if let Some(i) = existing {
        queue[i].deadline = deadline;
    } else {
        if queue.len() >= MAX_TIMERS {
            return Err(vba_error(7, "Too many OnTime requests"));
        }
        let i = queue.partition_point(|t| t.at <= at);
        queue.insert(i, Timer { at, deadline, name });
    }
    Ok(Value::Empty)
}
