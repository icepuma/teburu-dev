//! Bounded streaming ZIP entry readers enforcing per-entry and cumulative
//! uncompressed byte budgets.

use std::io::{self, BufReader, Cursor, Read};

use serde::de::DeserializeOwned;
use zip::ZipArchive;

use super::super::super::BundleLimits;
use super::super::super::error::BundleError;
use super::super::decode_ndjson_records_limited;

pub(super) struct ZipReadBudget {
    total_read: u64,
    max_total: u64,
}

impl ZipReadBudget {
    pub(super) const fn new(max_total: u64) -> Self {
        Self {
            total_read: 0,
            max_total,
        }
    }

    const fn entry_cap(&self, max_read: u64, limit_name: &'static str) -> (u64, &'static str, u64) {
        let remaining = self.max_total.saturating_sub(self.total_read);
        if remaining < max_read {
            (remaining, "max_zip_uncompressed_bytes", self.max_total)
        } else {
            (max_read, limit_name, max_read)
        }
    }

    const fn record(&mut self, bytes: u64) {
        self.total_read = self.total_read.saturating_add(bytes);
    }
}

struct BoundedCountingReader<R> {
    inner: R,
    read: u64,
    max_bytes: u64,
    overflowed: bool,
    io_error: Option<String>,
}

impl<R: Read> Read for BoundedCountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.max_bytes.saturating_sub(self.read);
        let cap = usize::try_from(remaining.saturating_add(1))
            .unwrap_or(usize::MAX)
            .min(buf.len());
        match self.inner.read(&mut buf[..cap]) {
            Ok(0) => Ok(0),
            Ok(n) => {
                self.read = self.read.saturating_add(n as u64);
                if self.read > self.max_bytes {
                    self.overflowed = true;
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "zip entry exceeds limit",
                    ));
                }
                Ok(n)
            }
            Err(error) => {
                self.io_error = Some(error.to_string());
                Err(error)
            }
        }
    }
}

pub(super) fn read_zip_entry_exact(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    index: usize,
    declared: u64,
    max_read: u64,
    limit_name: &'static str,
    entry_name: &str,
    budget: &mut ZipReadBudget,
) -> Result<Vec<u8>, BundleError> {
    let (cap, cap_limit, cap_max) = budget.entry_cap(max_read, limit_name);
    let mut file = archive.by_index(index).map_err(|error| BundleError::Zip {
        context: "read bundle zip entry",
        reason: error.to_string(),
    })?;
    let mut bytes = Vec::with_capacity(usize::try_from(declared.min(cap)).unwrap_or(0));
    file.by_ref()
        .take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| BundleError::Zip {
            context: "read bundle zip entry",
            reason: source.to_string(),
        })?;
    if bytes.len() as u64 > cap {
        return Err(BundleError::LimitExceeded {
            limit: cap_limit,
            actual: cap_max.saturating_add(1),
            maximum: cap_max,
        });
    }
    budget.record(bytes.len() as u64);
    if bytes.len() as u64 != declared {
        return Err(BundleError::CorruptContainer {
            reason: format!(
                "entry {entry_name:?} size mismatch: declared {declared}, read {}",
                bytes.len()
            ),
        });
    }
    Ok(bytes)
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper threads zip archive, entry metadata, limits, and uncompressed budget"
)]
pub(super) fn decode_zip_ndjson_entry<T: DeserializeOwned>(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    index: usize,
    declared: u64,
    limits: &BundleLimits,
    max_records: usize,
    limit_name: &'static str,
    entry_name: &'static str,
    budget: &mut ZipReadBudget,
) -> Result<Vec<T>, BundleError> {
    let (cap, cap_limit, cap_max) =
        budget.entry_cap(limits.max_bundle_bytes as u64, "max_bundle_bytes");
    let file = archive.by_index(index).map_err(|error| BundleError::Zip {
        context: "read bundle zip entry",
        reason: error.to_string(),
    })?;
    let mut reader = BufReader::with_capacity(
        64 * 1024,
        BoundedCountingReader {
            inner: file,
            read: 0,
            max_bytes: cap,
            overflowed: false,
            io_error: None,
        },
    );
    let parsed = decode_ndjson_records_limited(
        &mut reader,
        &limits.ndjson,
        max_records,
        limit_name,
        entry_name,
    );
    let mut drain_err = None;
    if parsed.is_ok() {
        let mut drain = [0u8; 4096];
        loop {
            match reader.read(&mut drain) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error) => {
                    drain_err = Some(error.to_string());
                    break;
                }
            }
        }
    }
    let inner = reader.into_inner();
    if inner.overflowed {
        return Err(BundleError::LimitExceeded {
            limit: cap_limit,
            actual: cap_max.saturating_add(1),
            maximum: cap_max,
        });
    }
    if let Some(reason) = inner.io_error.or(drain_err) {
        return Err(BundleError::Zip {
            context: "read bundle zip entry",
            reason,
        });
    }
    let records = parsed?;
    budget.record(inner.read);
    if inner.read != declared {
        return Err(BundleError::CorruptContainer {
            reason: format!(
                "entry {entry_name:?} size mismatch: declared {declared}, read {}",
                inner.read
            ),
        });
    }
    Ok(records)
}
