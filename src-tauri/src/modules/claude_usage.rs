use serde::Deserialize;
use serde_json::Value;
use terax_control_protocol::hook::MAX_PAYLOAD_BYTES;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ParseError {
    Oversized,
    Invalid,
    Stale,
}

#[derive(Clone, Copy)]
pub(super) struct Window {
    pub observed_at_ms: u64,
    pub duration_minutes: Option<u32>,
    pub used_percent: Option<f64>,
    pub resets_at_secs: Option<u64>,
}

impl Window {
    fn new(
        at: u64,
        duration_minutes: Option<u32>,
        used_percent: Option<f64>,
        resets_at_secs: Option<u64>,
    ) -> Option<Self> {
        (used_percent.is_some() || resets_at_secs.is_some()).then_some(Self {
            observed_at_ms: at,
            duration_minutes,
            used_percent,
            resets_at_secs,
        })
    }

    pub fn remaining_at(&self, now_ms: u64) -> Option<f64> {
        if now_ms < self.observed_at_ms || self.resets_at_secs.is_some_and(|t| now_ms / 1000 >= t) {
            return None;
        }
        Some((100.0 - self.used_percent?).max(0.0))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Period {
    Daily,
    Weekly,
    Monthly,
}

#[derive(Clone, Copy)]
pub(super) struct SpendLimit {
    pub window: Option<Window>,
    pub estimated_used_usd: Option<f64>,
    pub limit_usd: Option<f64>,
    pub period: Option<Period>,
}

impl SpendLimit {
    fn parse(value: &Value, observed_at_ms: u64) -> Option<Self> {
        let window = Window::new(
            observed_at_ms,
            None,
            nonnegative(&value["used_percentage"]),
            reset(value),
        );
        let estimated_used_usd = nonnegative(&value["used_usd"]);
        let limit_usd = nonnegative(&value["limit_usd"]);
        let period = match value["period"].as_str() {
            Some("daily") => Some(Period::Daily),
            Some("weekly") => Some(Period::Weekly),
            Some("monthly") => Some(Period::Monthly),
            _ => None,
        };
        if window.is_none()
            && estimated_used_usd.is_none()
            && limit_usd.is_none()
            && period.is_none()
        {
            return None;
        }
        Some(Self {
            window,
            estimated_used_usd,
            limit_usd,
            period,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Usage {
    pub observed_at_ms: u64,
    pub five_hour: Option<Window>,
    pub seven_day: Option<Window>,
    pub spend_limit: Option<SpendLimit>,
    pub context_used_percent: Option<f64>,
    pub session_cost_usd: Option<f64>,
}

fn nonnegative(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite() && *n >= 0.0)
}

fn percentage(value: &Value) -> Option<f64> {
    nonnegative(&value["used_percentage"]).filter(|n| *n <= 100.0)
}

fn reset(value: &Value) -> Option<u64> {
    value["resets_at"]
        .as_u64()
        .filter(|t| *t <= 253_402_300_799)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct StatusLine {
    rate_limits: Value,
    context_window: Value,
    cost: Value,
}

impl Usage {
    pub fn read(
        input: &[u8],
        observed_at_ms: u64,
        previous: Option<&Self>,
    ) -> Result<Self, ParseError> {
        if input.len() > MAX_PAYLOAD_BYTES {
            return Err(ParseError::Oversized);
        }
        if previous.is_some_and(|snapshot| snapshot.observed_at_ms > observed_at_ms) {
            return Err(ParseError::Stale);
        }
        if !input.trim_ascii_start().starts_with(b"{") {
            return Err(ParseError::Invalid);
        }
        let status: StatusLine = serde_json::from_slice(input).map_err(|_| ParseError::Invalid)?;
        let limits = &status.rate_limits;
        let account_window = |key: &str, minutes| {
            let window = &limits[key];
            Window::new(
                observed_at_ms,
                Some(minutes),
                percentage(window),
                reset(window),
            )
        };
        Ok(Self {
            observed_at_ms,
            five_hour: account_window("five_hour", 5 * 60),
            seven_day: account_window("seven_day", 7 * 24 * 60),
            spend_limit: SpendLimit::parse(&limits["spend_limit"], observed_at_ms),
            context_used_percent: percentage(&status.context_window),
            session_cost_usd: nonnegative(&status.cost["total_cost_usd"]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: u64 = 1_800_000_000_000;
    const RESET: u64 = NOW / 1000 + 1;

    fn read(value: Value) -> Usage {
        Usage::read(&serde_json::to_vec(&value).unwrap(), NOW, None).unwrap()
    }

    #[test]
    fn old_clients_and_new_sessions_do_not_imply_unused_limits() {
        for input in [
            json!({}),
            json!({"rate_limits":null}),
            json!({"rate_limits":{}}),
            json!({
                "version":"1.0", "context_window":{"used_percentage":61},
                "cost":{"total_cost_usd":0.45}, "unknown":{"five_hour":{"used_percentage":0}}
            }),
        ] {
            let usage = read(input);
            assert!(usage.five_hour.is_none() && usage.seven_day.is_none());
            assert!(usage.spend_limit.is_none());
        }
    }

    #[test]
    fn each_window_can_be_the_only_one_present() {
        for (key, short, minutes) in [("five_hour", true, 300), ("seven_day", false, 10080)] {
            for used in [0.0, 23.5, 100.0] {
                let usage = read(
                    json!({"rate_limits":{(key):{"used_percentage":used,"resets_at": RESET}}}),
                );
                let (present, missing) = if short {
                    (usage.five_hour, usage.seven_day)
                } else {
                    (usage.seven_day, usage.five_hour)
                };
                assert!(missing.is_none());
                let window = present.unwrap();
                assert_eq!(window.duration_minutes, Some(minutes));
                assert_eq!(window.observed_at_ms, NOW);
                assert_eq!(window.used_percent, Some(used));
                assert_eq!(window.resets_at_secs, Some(RESET));
                assert_eq!(window.remaining_at(NOW - 1), None);
                assert_eq!(window.remaining_at(NOW + 999), Some(100.0 - used));
                assert_eq!(window.remaining_at(NOW + 1000), None);
                assert_eq!(window.remaining_at(NOW + 1001), None);
            }
        }
    }

    #[test]
    fn gateway_estimates_are_independent_of_context_cost_and_account_windows() {
        let usage = read(json!({
            "context_window":{"used_percentage":92.5,"remaining_percentage":7.5},
            "cost":{"total_cost_usd":0.125},
            "rate_limits":{
                "five_hour":{"used_percentage":4.5},"seven_day":{"used_percentage":80},
                "spend_limit":{"used_percentage":104.25,"resets_at":RESET,"period":"monthly",
                    "used_usd":9.75,"limit_usd":10}
            }
        }));
        assert_eq!(usage.context_used_percent, Some(92.5));
        assert_eq!(usage.session_cost_usd, Some(0.125));
        assert_eq!(usage.five_hour.unwrap().remaining_at(NOW), Some(95.5));
        assert_eq!(usage.seven_day.unwrap().remaining_at(NOW), Some(20.0));
        let spend = usage.spend_limit.unwrap();
        assert_eq!(spend.estimated_used_usd, Some(9.75));
        assert_eq!(spend.limit_usd, Some(10.0));
        assert_eq!(spend.period, Some(Period::Monthly));
        let window = spend.window.unwrap();
        assert!(window.duration_minutes.is_none());
        assert_eq!(window.used_percent, Some(104.25));
        assert_eq!(window.remaining_at(NOW), Some(0.0));
        assert_eq!(window.remaining_at(RESET * 1000), None);
    }

    #[test]
    fn optional_spend_fields_never_fill_each_other() {
        let only_percent = read(json!({"rate_limits":{"spend_limit":{"used_percentage":0.5}}}));
        let spend = only_percent.spend_limit.unwrap();
        assert_eq!(spend.window.unwrap().used_percent, Some(0.5));
        assert!(
            spend.estimated_used_usd.is_none()
                && spend.limit_usd.is_none()
                && spend.period.is_none()
        );
        for (period, expected) in [
            ("daily", Some(Period::Daily)),
            ("weekly", Some(Period::Weekly)),
            ("yearly", None),
        ] {
            let usage = read(
                json!({"rate_limits":{"spend_limit":{"used_usd":0,"limit_usd":-3,"period":period}}}),
            );
            let spend = usage.spend_limit.unwrap();
            assert!(spend.window.is_none());
            assert_eq!(spend.estimated_used_usd, Some(0.0));
            assert!(spend.limit_usd.is_none());
            assert_eq!(spend.period, expected);
        }
    }

    #[test]
    fn bad_units_and_bad_fields_do_not_corrupt_a_sibling() {
        for bad in [
            json!(null),
            json!(-1),
            json!(100.5),
            json!("4"),
            json!(false),
            json!([]),
        ] {
            let usage = read(json!({
                "rate_limits":{
                    "five_hour":{"used_percentage":bad,"resets_at":RESET},
                    "seven_day":{"used_percentage":99.75,"resets_at":RESET*1000},
                    "spend_limit":{"used_usd":"17","resets_at":-2,"used_percentage":-1}
                },
                "cost":{"total_cost_usd":-0.1},
                "context_window":{"used_percentage":null}
            }));
            let short = usage.five_hour.unwrap();
            assert_eq!(short.remaining_at(NOW), None);
            assert_eq!(short.resets_at_secs, Some(RESET));
            let week = usage.seven_day.unwrap();
            assert_eq!(week.used_percent, Some(99.75));
            assert!(week.resets_at_secs.is_none());
            assert!(usage.spend_limit.is_none());
            assert!(usage.session_cost_usd.is_none() && usage.context_used_percent.is_none());
        }
    }

    #[test]
    fn a_new_snapshot_can_drop_expired_windows_and_an_older_one_cannot_restore_them() {
        let first =
            br#"{"rate_limits":{"five_hour":{"used_percentage":5,"resets_at":1800000001}}}"#;
        let old = Usage::read(first, NOW, None).unwrap();
        let latest = Usage::read(b"{}", RESET * 1000, Some(&old)).unwrap();
        assert_eq!(latest.observed_at_ms, RESET * 1000);
        assert!(latest.five_hour.is_none());
        assert_eq!(
            Usage::read(first, NOW, Some(&latest)).err(),
            Some(ParseError::Stale)
        );
    }

    #[test]
    fn invalid_and_oversized_input_return_only_a_category() {
        for input in [
            "",
            "false",
            "[]",
            "{",
            "{ } trailing",
            r#"{"rate_limits":{},"rate_limits":null}"#,
        ] {
            assert_eq!(
                Usage::read(input.as_bytes(), NOW, None).err(),
                Some(ParseError::Invalid)
            );
        }
        let mut bytes = vec![b' '; MAX_PAYLOAD_BYTES];
        bytes[..2].copy_from_slice(b"{}");
        assert!(Usage::read(&bytes, NOW, None).is_ok());
        bytes.push(b' ');
        assert_eq!(
            Usage::read(&bytes, NOW, None).err(),
            Some(ParseError::Oversized)
        );
    }
}
