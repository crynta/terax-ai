//! The numbers of Claude Code's status line input. The CLI takes them out of
//! Claude's JSON and nothing else of it leaves the hook.
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::MAX_SESSION_ID;

/// The hook event that carries a [`StatusReport`].
pub const STATUS_EVENT: &str = "status";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusReport {
    pub session_id: Option<String>,
    pub context_window: Option<u64>,
    /// Input tokens of the last response, cache reads and writes included.
    pub context_tokens: Option<u64>,
    pub five_hour: Option<StatusLimit>,
    pub seven_day: Option<StatusLimit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatusLimit {
    pub used_percentage: f64,
    /// Unix seconds.
    pub resets_at: Option<i64>,
}

fn limit(value: &Value) -> Option<StatusLimit> {
    Some(StatusLimit {
        used_percentage: value["used_percentage"]
            .as_f64()
            .filter(|p| p.is_finite() && *p >= 0.0)?,
        resets_at: value["resets_at"].as_i64().filter(|at| *at > 0),
    })
}

impl StatusReport {
    /// Every field may be absent, null or of another type. `None` when there
    /// is no number to show.
    pub fn from_claude(input: &Value) -> Option<Self> {
        let window = &input["context_window"];
        let usage = &window["current_usage"];
        // Claude's own `used_percentage` is a share of the auto-compact
        // window, not of `context_window_size`, so only the tokens are taken.
        let tokens = usage["input_tokens"].as_u64().map(|input| {
            ["cache_creation_input_tokens", "cache_read_input_tokens"]
                .iter()
                .filter_map(|key| usage[key].as_u64())
                .fold(input, u64::saturating_add)
        });
        let report = Self {
            session_id: input["session_id"]
                .as_str()
                .filter(|id| !id.is_empty() && id.len() <= MAX_SESSION_ID)
                .map(str::to_owned),
            context_window: window["context_window_size"].as_u64().filter(|n| *n > 0),
            // All zeros stands for "no answer yet", like null.
            context_tokens: tokens.filter(|n| *n > 0),
            five_hour: limit(&input["rate_limits"]["five_hour"]),
            seven_day: limit(&input["rate_limits"]["seven_day"]),
        };
        let empty = Self {
            session_id: report.session_id.clone(),
            ..Self::default()
        };
        (report != empty).then_some(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn full() -> Value {
        json!({
            "session_id": "11111111-2222-4333-a444-555555555555",
            "transcript_path": "/private/transcript.jsonl",
            "cwd": "/private",
            "cost": { "total_cost_usd": 4.2 },
            "context_window": {
                "context_window_size": 1_000_000,
                "used_percentage": 40,
                "current_usage": {
                    "input_tokens": 100,
                    "output_tokens": 9,
                    "cache_creation_input_tokens": 2000,
                    "cache_read_input_tokens": 30000
                }
            },
            "rate_limits": {
                "five_hour": { "used_percentage": 23.5, "resets_at": 1738425600 },
                "seven_day": { "used_percentage": 41, "resets_at": 1738857600 },
                "spend_limit": { "used_percentage": 62, "used_usd": 314.12 }
            }
        })
    }

    #[test]
    fn only_the_numbers_leave_claudes_input() {
        let report = StatusReport::from_claude(&full()).unwrap();
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            json!({
                "session_id": "11111111-2222-4333-a444-555555555555",
                "context_window": 1_000_000,
                "context_tokens": 32_100,
                "five_hour": { "used_percentage": 23.5, "resets_at": 1738425600 },
                "seven_day": { "used_percentage": 41.0, "resets_at": 1738857600 }
            })
        );
    }

    #[test]
    fn missing_null_and_wrong_types_cost_only_their_own_field() {
        for (pointer, value) in [
            ("/session_id", json!(7)),
            ("/context_window", json!(null)),
            ("/context_window", json!("big")),
            ("/context_window/context_window_size", json!(0)),
            ("/context_window/current_usage", json!(null)),
            ("/context_window/current_usage/input_tokens", json!(-1)),
            ("/rate_limits", json!([])),
            ("/rate_limits/five_hour", json!(null)),
            ("/rate_limits/five_hour/used_percentage", json!("23")),
            ("/rate_limits/seven_day/resets_at", json!("soon")),
        ] {
            let mut input = full();
            *input.pointer_mut(pointer).unwrap() = value.clone();
            let report = StatusReport::from_claude(&input).unwrap();
            let broke = |field: &str| pointer.starts_with(field);
            assert_eq!(report.session_id.is_none(), broke("/session_id"));
            assert_eq!(
                report.five_hour.is_none(),
                pointer == "/rate_limits" || broke("/rate_limits/five_hour"),
                "{pointer} {value}"
            );
            assert_eq!(report.seven_day.is_none(), pointer == "/rate_limits");
            assert_eq!(
                report.context_tokens.is_none(),
                pointer == "/context_window" || broke("/context_window/current_usage"),
                "{pointer} {value}"
            );
        }
        let mut zeros = full();
        zeros["context_window"]["current_usage"] =
            json!({"input_tokens":0,"cache_read_input_tokens":0});
        assert_eq!(
            StatusReport::from_claude(&zeros).unwrap().context_tokens,
            None
        );
    }

    #[test]
    fn input_without_numbers_reports_nothing() {
        for input in [
            json!(null),
            json!("text"),
            json!([1]),
            json!({}),
            json!({"session_id":"11111111-2222-4333-a444-555555555555","cost":{"total_cost_usd":1}}),
            json!({"context_window":{"current_usage":{"output_tokens":5}},"rate_limits":{}}),
        ] {
            assert_eq!(StatusReport::from_claude(&input), None, "{input}");
        }
    }
}
