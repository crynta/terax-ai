//! Updater state transitions. The desktop adapter supplies time, storage and I/O.

use serde::Serialize;
use specta::Type;

use crate::workspace::close::Loss;

/// Time to say "Later" before a restart that had to wait.
const RESTART_NOTICE_MS: u64 = 15_000;
const STARTUP_THROTTLE_MS: u64 = 30 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NativeUpdateInfo {
    pub version: String,
    pub body: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ManualUpdateInfo {
    pub version: String,
    pub current_version: String,
    pub body: String,
    pub release_url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum UpdaterStatus {
    #[default]
    Idle,
    Checking,
    Uptodate,
    Available {
        update: NativeUpdateInfo,
    },
    ManualAvailable {
        info: ManualUpdateInfo,
    },
    Downloading {
        #[specta(type = f64)]
        downloaded: u64,
        #[specta(type = Option<f64>)]
        content_length: Option<u64>,
    },
    /// Downloaded. It installs once nothing would be lost by a restart.
    Waiting {
        losses: Vec<Loss>,
    },
    Ready,
    Error {
        message: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterSnapshot {
    pub status: UpdaterStatus,
    #[specta(type = Option<f64>)]
    pub last_check: Option<u64>,
}

pub enum CheckResult {
    Current { checked_at: u64 },
    Available(NativeUpdateInfo),
    ManualAvailable(ManualUpdateInfo),
    Failed(String),
}

impl UpdaterSnapshot {
    pub fn begin_check(&mut self, now_ms: u64, manual: bool) -> bool {
        if matches!(
            self.status,
            UpdaterStatus::Checking
                | UpdaterStatus::Downloading { .. }
                | UpdaterStatus::Waiting { .. }
                | UpdaterStatus::Ready
        ) || (!manual
            && (self.status != UpdaterStatus::Idle
                || self
                    .last_check
                    .is_some_and(|last| now_ms.saturating_sub(last) < STARTUP_THROTTLE_MS)))
        {
            return false;
        }
        self.status = UpdaterStatus::Checking;
        true
    }

    pub fn finish_check(&mut self, result: CheckResult) {
        if self.status != UpdaterStatus::Checking {
            return;
        }
        self.status = match result {
            CheckResult::Current { checked_at } => {
                self.last_check = Some(checked_at);
                UpdaterStatus::Uptodate
            }
            CheckResult::Available(update) => UpdaterStatus::Available { update },
            CheckResult::ManualAvailable(info) => UpdaterStatus::ManualAvailable { info },
            CheckResult::Failed(message) => UpdaterStatus::Error { message },
        };
    }

    pub fn begin_install(&mut self) -> bool {
        if !matches!(self.status, UpdaterStatus::Available { .. }) {
            return false;
        }
        self.status = UpdaterStatus::Downloading {
            downloaded: 0,
            content_length: None,
        };
        true
    }

    pub fn download_progress(&mut self, bytes: u64, length: Option<u64>) {
        if let UpdaterStatus::Downloading {
            downloaded,
            content_length,
        } = &mut self.status
        {
            *downloaded = downloaded.saturating_add(bytes);
            *content_length = length.or(*content_length);
        }
    }

    /// Reports whether the screen has something new to say.
    pub fn wait(&mut self, losses: Vec<Loss>) -> bool {
        if !matches!(
            self.status,
            UpdaterStatus::Downloading { .. } | UpdaterStatus::Waiting { .. }
        ) {
            return false;
        }
        let next = UpdaterStatus::Waiting { losses };
        let changed = self.status != next;
        self.status = next;
        changed
    }

    pub fn finish_download(&mut self) {
        if matches!(
            self.status,
            UpdaterStatus::Downloading { .. } | UpdaterStatus::Waiting { .. }
        ) {
            self.status = UpdaterStatus::Ready;
        }
    }

    pub fn fail_install(&mut self, message: String) {
        if matches!(
            self.status,
            UpdaterStatus::Downloading { .. }
                | UpdaterStatus::Waiting { .. }
                | UpdaterStatus::Ready
        ) {
            self.status = UpdaterStatus::Error { message };
        }
    }

    pub fn dismiss(&mut self) -> bool {
        if matches!(
            self.status,
            UpdaterStatus::Idle
                | UpdaterStatus::Checking
                | UpdaterStatus::Downloading { .. }
                | UpdaterStatus::Ready
        ) {
            return false;
        }
        self.status = UpdaterStatus::Idle;
        true
    }
}

/// Decides when a downloaded update may restart Terax.
#[derive(Default)]
pub struct Patience {
    waited: bool,
    free_since: Option<u64>,
}

impl Patience {
    /// With nothing to lose it goes at once. After a wait the person may be in
    /// the middle of something else, so it says so first.
    pub fn may_restart(&mut self, losses: &[Loss], now_ms: u64) -> bool {
        if !losses.is_empty() {
            self.waited = true;
            self.free_since = None;
            return false;
        }
        let since = *self.free_since.get_or_insert(now_ms);
        !self.waited || now_ms.saturating_sub(since) >= RESTART_NOTICE_MS
    }
}

fn version_parts(version: &str) -> impl Iterator<Item = f64> + '_ {
    let version = version.strip_prefix('v').unwrap_or(version);
    let numeric = version.split('-').next().unwrap_or_default();
    numeric.split('.').map(|part| {
        let part = part.trim_start();
        let digits = part.strip_prefix('+').unwrap_or(part);
        let len = digits.bytes().take_while(u8::is_ascii_digit).count();
        digits[..len].parse().unwrap_or(0.0)
    })
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    let mut remote = version_parts(remote);
    let mut current = version_parts(current);
    loop {
        let (next_remote, next_current) = (remote.next(), current.next());
        if next_remote.is_none() && next_current.is_none() {
            return false;
        }
        let a = next_remote.unwrap_or_default();
        let b = next_current.unwrap_or_default();
        if a != b {
            return a > b;
        }
    }
}

#[cfg(test)]
#[path = "tests/state.rs"]
mod tests;
