//! The limits Claude fetched for itself. They lie among its own settings, in a
//! form nobody promised, so anything unexpected is no answer. Only these
//! numbers are taken from the file and nothing about it is ever logged.
use super::*;
use std::io::Read;
use terax_control_protocol::hook::{StatusLimit, StatusReport};

const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(serde::Deserialize)]
struct Settings {
    #[serde(rename = "cachedUsageUtilization")]
    cached: Option<serde_json::Value>,
}

/// Claude keeps this file beside its folder, or inside a folder that was named.
pub(super) fn file() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => dirs::home_dir(),
    }
    .map(|dir| dir.join(".claude.json"))
}

/// The state of the file at the last look. Claude writes it often, mostly for
/// other reasons, so an unchanged one costs no read.
#[derive(Default)]
pub(super) struct Fetched {
    seen: Option<(PathBuf, SystemTime, u64)>,
}

impl Fetched {
    /// The numbers and when Claude got them, once for every state of the file.
    pub(super) fn read(&mut self, path: &Path, now: i64) -> Option<(StatusReport, i64)> {
        let meta = fs::metadata(path).ok().filter(|m| m.is_file())?;
        let state = (path.to_owned(), meta.modified().ok()?, meta.len());
        if self.seen.as_ref() == Some(&state) {
            return None;
        }
        let large = meta.len() > MAX_BYTES;
        self.seen = Some(state);
        if large {
            return None;
        }
        let file = fs::File::open(path).ok()?.take(MAX_BYTES);
        let settings: Settings = serde_json::from_reader(std::io::BufReader::new(file)).ok()?;
        numbers(&settings.cached?, now)
    }
}

fn numbers(cached: &serde_json::Value, now: i64) -> Option<(StatusReport, i64)> {
    let at = cached["fetchedAtMs"].as_i64()?;
    let report = report(&cached["utilization"])?;
    (at > 0 && at <= now).then_some((report, at))
}

/// Claude names the windows the same way wherever it tells them.
pub(super) fn report(windows: &serde_json::Value) -> Option<StatusReport> {
    let limit = |name: &str| {
        let window = &windows[name];
        let used = window["utilization"].as_f64()?;
        // Nothing resets while nothing was used.
        let resets_at = match &window["resets_at"] {
            serde_json::Value::Null => None,
            at => Some(chrono::DateTime::parse_from_rfc3339(at.as_str()?).ok()?),
        };
        (used.is_finite() && used >= 0.0).then(|| StatusLimit {
            used_percentage: used,
            resets_at: resets_at.map(|at| at.timestamp()),
        })
    };
    let report = StatusReport {
        five_hour: limit("five_hour"),
        seven_day: limit("seven_day"),
        ..StatusReport::default()
    };
    (report.five_hour.is_some() || report.seven_day.is_some()).then_some(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000_000;

    #[test]
    fn only_the_expected_numbers_are_an_answer() {
        let window = |used: serde_json::Value, resets: serde_json::Value| json!({"utilization":used,"resets_at":resets});
        let reset = "2027-01-15T09:00:00.25+01:00";
        let good = json!({"fetchedAtMs":NOW,"accountUuid":"private","utilization":{
            "five_hour":window(json!(19.4), json!(reset)),"seven_day":null}});
        let (report, at) = numbers(&good, NOW).unwrap();
        assert_eq!(at, NOW);
        assert_eq!(
            report.five_hour,
            Some(StatusLimit {
                used_percentage: 19.4,
                resets_at: Some(NOW / 1000)
            })
        );
        assert!(report.seven_day.is_none() && report.session_id.is_none());
        for bad in [
            json!(null),
            json!([1]),
            json!({"fetchedAtMs":NOW}),
            json!({"fetchedAtMs":NOW + 1,"utilization":good["utilization"]}),
            json!({"fetchedAtMs":"x","utilization":good["utilization"]}),
            json!({"fetchedAtMs":NOW,"utilization":{"five_hour":window(json!("19"), json!(reset))}}),
            json!({"fetchedAtMs":NOW,"utilization":{"five_hour":window(json!(-1), json!(reset))}}),
            json!({"fetchedAtMs":NOW,"utilization":{"five_hour":window(json!(1), json!("soon"))}}),
        ] {
            assert!(numbers(&bad, NOW).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_missing_torn_or_foreign_file_is_no_answer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".claude.json");
        let mut fetched = Fetched::default();
        assert!(fetched.read(&path, NOW).is_none());
        for text in ["", "{\"cachedUsageUtilization\":{", "[]", "{\"other\":1}"] {
            fs::write(&path, text).unwrap();
            assert!(fetched.read(&path, NOW).is_none(), "{text}");
        }
        assert!(fetched.read(dir.path(), NOW).is_none());
    }
}
