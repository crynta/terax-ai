//! What Claude's status line reports: the context window of one pane and the
//! account's limits, merged into the snapshot when it is sent. Claude tells the
//! limits only with an answer, so the last ones are kept for the next start, and
//! what Claude itself last fetched counts too.
use super::*;
use std::time::Duration;
use terax_control_protocol::hook::{StatusLimit, StatusReport};

const WINDOWS: [u64; 2] = [300, 10_080];
const MAX_PANES: usize = 64;
/// A transcript written this long after a report has moved on without one.
const OUTRUN_MS: i64 = 30_000;
/// Two sources name the same reset a little apart.
const SAME_RESET_MS: i64 = 60_000;

struct PaneReport {
    pty_id: u32,
    key: String,
    window: Option<u64>,
    tokens: Option<u64>,
    at: i64,
}

#[derive(Default)]
pub(super) struct Reports {
    /// Oldest report first.
    panes: Vec<PaneReport>,
    /// By window length, with the time the numbers last changed.
    limits: BTreeMap<u64, (FoundWindow, i64)>,
    file: Option<PathBuf>,
    fetched: fetched::Fetched,
}

impl Reports {
    /// The limits of the last run. What arrived before this wins.
    pub(super) fn open(&mut self, file: PathBuf, now: i64) {
        let saved = std::fs::read(&file)
            .ok()
            .and_then(|text| serde_json::from_slice::<Vec<(FoundWindow, i64)>>(&text).ok())
            .unwrap_or_default();
        self.file = Some(file);
        for (window, at) in saved {
            let sound = WINDOWS.contains(&window.minutes)
                && (0.0..=100.0).contains(&window.used_percent)
                && at <= now;
            if sound && window.known(at, now).is_some() {
                self.limits.entry(window.minutes).or_insert((window, at));
            }
        }
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let limits: Vec<_> = self.limits.values().collect();
        let saved = serde_json::to_vec(&limits)
            .map_err(std::io::Error::other)
            .and_then(|text| crate::modules::fs::file::write_atomic(file, &text));
        if let Err(error) = saved {
            log::warn!("could not keep the usage limits: {error}");
        }
    }

    pub(super) fn forget(&mut self) {
        self.panes.clear();
        self.limits.clear();
        self.fetched = Default::default();
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
    }

    /// True when something that is shown changed.
    pub(super) fn record(&mut self, pty_id: u32, report: &StatusReport, now: i64) -> bool {
        self.measured(report, now, now) | self.pane(pty_id, report, now)
    }

    /// Looks at what Claude last fetched for itself. True when that is news.
    pub(super) fn look(&mut self, file: &Path, now: i64) -> bool {
        let Some((report, at)) = self.fetched.read(file, now) else {
            return false;
        };
        self.measured(&report, at, now)
    }

    /// What Claude answered just now, which needs no comparing.
    pub(super) fn answered(&mut self, report: &StatusReport, now: i64) -> Vec<FoundLimits> {
        for (minutes, limit) in WINDOWS
            .into_iter()
            .zip([report.five_hour, report.seven_day])
        {
            if limit.is_some() {
                self.limits.remove(&minutes);
            }
        }
        self.measured(report, now, now);
        self.known(now, |at| at).into_iter().collect()
    }

    fn measured(&mut self, report: &StatusReport, at: i64, now: i64) -> bool {
        let mut changed = false;
        for (minutes, limit) in WINDOWS
            .into_iter()
            .zip([report.five_hour, report.seven_day])
        {
            if let Some(limit) = limit {
                changed |= self.limit(minutes, limit, at, now);
            }
        }
        if changed {
            self.save();
        }
        changed
    }

    /// An idle session repeats old numbers, so the order of arrival says
    /// nothing: a later reset wins, and within one window the higher figure.
    fn limit(&mut self, minutes: u64, limit: StatusLimit, at: i64, now: i64) -> bool {
        // A reset further away than the window is long is not this window's.
        let latest = now.saturating_add((minutes as i64 + 24 * 60) * 60_000);
        let next = FoundWindow {
            minutes,
            used_percent: limit.used_percentage.clamp(0.0, 100.0).round(),
            resets_at: limit
                .resets_at
                .map(|at| at.saturating_mul(1000))
                .filter(|at| *at <= latest),
        };
        if next.known(at, now).is_none() {
            return false;
        }
        if let Some((old, old_at)) = self.limits.get(&minutes) {
            let old_live = old.expires(*old_at) > now;
            let keep = match (old.resets_at, next.resets_at) {
                (Some(old), Some(reset)) if (old - reset).abs() > SAME_RESET_MS => reset < old,
                (Some(_), Some(_)) => next.used_percent <= old.used_percent,
                (Some(_), None) => old_live,
                (None, Some(reset)) => old_live && reset <= now,
                (None, None) => at < *old_at || old_live && next.used_percent == old.used_percent,
            };
            if keep {
                return false;
            }
        }
        self.limits.insert(minutes, (next, at));
        true
    }

    fn pane(&mut self, pty_id: u32, report: &StatusReport, now: i64) -> bool {
        let Some(session) = report.session_id.as_deref() else {
            return false;
        };
        let key = format!("claude:{session}");
        let old = self
            .panes
            .iter()
            .position(|p| p.pty_id == pty_id)
            .map(|at| self.panes.remove(at))
            .filter(|p| p.key == key);
        // The same rounding as the transcripts, so equal means shown equal.
        let tokens = report
            .context_tokens
            .map(|n| FoundContext::new(n, None).tokens);
        let window = report
            .context_window
            .or_else(|| old.as_ref().and_then(|p| p.window));
        let changed = old.as_ref().map(|p| (p.window, p.tokens)) != Some((window, tokens));
        if self.panes.len() >= MAX_PANES {
            self.panes.remove(0);
        }
        self.panes.push(PaneReport {
            pty_id,
            key,
            window,
            tokens,
            at: now,
        });
        changed
    }

    pub(super) fn apply(&self, found: &mut FoundSessions, now: i64) {
        for pane in &mut found.panes {
            let Some(report) = self
                .panes
                .iter()
                .find(|r| r.pty_id == pane.pty_id && pane.key.as_ref() == Some(&r.key))
            else {
                continue;
            };
            let read = pane.context;
            let outrun = pane.active_at > report.at.saturating_add(OUTRUN_MS);
            let tokens = read
                .filter(|_| outrun || report.tokens.is_none())
                .map(|c| c.tokens)
                .or(report.tokens);
            if let Some(tokens) = tokens {
                let window = report.window.or_else(|| read.and_then(|c| c.window));
                pane.context = Some(FoundContext::new(tokens, window));
            }
        }
        found
            .limits
            .extend(self.known(now, |at| at - at.rem_euclid(60_000)));
    }

    fn known(&self, now: i64, round: impl Fn(i64) -> i64) -> Option<FoundLimits> {
        let known: Vec<_> = self
            .limits
            .values()
            .filter_map(|(window, at)| Some((window.known(*at, now)?, *at)))
            .collect();
        let at = known.iter().map(|(_, at)| *at).max()?;
        Some(FoundLimits {
            provider: "claude".into(),
            id: "claude".into(),
            at: round(at),
            windows: known.into_iter().map(|(window, _)| window).collect(),
        })
    }

    pub(super) fn next_reset(&self, now: i64) -> Option<Duration> {
        self.limits
            .values()
            .map(|(window, at)| window.expires(*at))
            .filter(|at| *at > now)
            .min()
            .map(|at| Duration::from_millis((at - now) as u64 + 1000))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;
    const A: &str = "11111111-2222-4333-a444-555555555555";
    const B: &str = "aaaaaaaa-2222-4333-a444-555555555555";

    #[test]
    fn an_answer_replaces_what_an_idle_session_said() {
        let limit = |used: f64| StatusReport {
            five_hour: Some(StatusLimit {
                used_percentage: used,
                resets_at: Some(NOW / 1000 + 3600),
            }),
            ..StatusReport::default()
        };
        let mut reports = Reports::default();
        reports.record(1, &limit(40.0), NOW - 9_000);
        let answer = reports.answered(&limit(30.0), NOW);
        assert_eq!(
            (answer[0].at, answer[0].windows[0].used_percent),
            (NOW, 30.0)
        );
        // The same figure still counts as fresh.
        assert_eq!(reports.answered(&limit(30.0), NOW + 5)[0].at, NOW + 5);
    }

    #[test]
    fn the_limits_survive_a_restart_until_they_reset() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("usage-limits.json");
        let mut reports = Reports::default();
        reports.open(file.clone(), NOW);
        reports.record(
            1,
            &StatusReport {
                five_hour: used(12.0, 3600),
                seven_day: used(40.0, 86_400),
                ..Default::default()
            },
            NOW,
        );
        let at = |now: i64| {
            let mut next = Reports::default();
            next.open(file.clone(), now);
            let mut found = FoundSessions::default();
            next.apply(&mut found, now);
            found
                .limits
                .first()
                .map(|l| l.windows.iter().map(|w| w.used_percent).collect::<Vec<_>>())
        };
        assert_eq!(at(NOW + 1000), Some(vec![12.0, 40.0]));
        // A week after its reset a window is no longer worth a place.
        assert_eq!(at(NOW + 3_601_000 + 7 * 86_400_000), Some(vec![40.0]));
        assert_eq!(at(NOW + 90_000_000 + 7 * 86_400_000), None);
        reports.forget();
        assert_eq!(at(NOW + 1000), None);
        std::fs::write(&file, "[[{\"minutes\":1}").unwrap();
        assert_eq!(at(NOW + 1000), None);
    }

    #[test]
    fn what_claude_fetched_is_there_before_any_session_and_the_newest_wins() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".claude.json");
        let utc = |ms: i64| chrono::DateTime::from_timestamp_millis(ms).unwrap();
        let write = |at: i64, percent: f64, reset: i64| {
            let text = serde_json::json!({"cachedUsageUtilization":{"fetchedAtMs":at,"utilization":{
                "five_hour":{"utilization":percent,"resets_at":utc(reset).to_rfc3339()},
                "seven_day":{"utilization":79,"resets_at":utc(NOW - 60_000).to_rfc3339()}}}});
            fs::write(&file, format!("{text}{}", " ".repeat(percent as usize))).unwrap();
        };
        let hour = NOW + 3_600_000;
        write(NOW - 600_000, 19.0, hour + 400);
        let mut reports = Reports::default();
        assert!(reports.look(&file, NOW));
        let found = shown(&reports, vec![], NOW);
        assert_eq!(five_hour(&found), (19.0, Some(hour)));
        assert_eq!(found.limits[0].at, NOW - 600_000);
        // The week was over before this start: said, not passed off as now.
        assert_eq!(found.limits[0].windows[1].resets_at, Some(NOW - 60_000));

        // A session knows more, and an older fetch does not take it back.
        assert!(reports.record(1, &report(A, None, used(25.0, 3590)), NOW));
        write(NOW - 500_000, 21.0, hour);
        assert!(!reports.look(&file, NOW));
        assert_eq!(five_hour(&shown(&reports, vec![], NOW)).0, 25.0);
        write(NOW - 100, 31.0, hour);
        assert!(reports.look(&file, NOW));
        assert_eq!(five_hour(&shown(&reports, vec![], NOW)).0, 31.0);
        assert!(!reports.look(&file, NOW));
        // Turned off and on again, the unchanged file counts as new.
        reports.forget();
        assert!(reports.look(&file, NOW));
    }

    fn used(percentage: f64, resets_in: i64) -> Option<StatusLimit> {
        Some(StatusLimit {
            used_percentage: percentage,
            resets_at: Some(NOW / 1000 + resets_in),
        })
    }

    fn report(session: &str, tokens: Option<u64>, five_hour: Option<StatusLimit>) -> StatusReport {
        StatusReport {
            session_id: Some(session.into()),
            context_window: Some(1_000_000),
            context_tokens: tokens,
            five_hour,
            seven_day: None,
        }
    }

    fn pane(pty_id: u32, key: &str, context: Option<FoundContext>) -> FoundPane {
        FoundPane {
            pty_id,
            tab_id: None,
            leaf_id: None,
            project_root: None,
            worktree: None,
            branch: None,
            key: Some(key.into()),
            title_match: None,
            model: None,
            effort: None,
            context,
            active_at: 0,
            rollout: None,
        }
    }

    fn shown(reports: &Reports, panes: Vec<FoundPane>, now: i64) -> FoundSessions {
        let mut found = FoundSessions {
            panes,
            ..Default::default()
        };
        reports.apply(&mut found, now);
        found
    }

    fn five_hour(found: &FoundSessions) -> (f64, Option<i64>) {
        let window = &found.limits[0].windows[0];
        (window.used_percent, window.resets_at)
    }

    #[test]
    fn two_sessions_keep_their_panes_and_share_the_account_limit() {
        let mut reports = Reports::default();
        assert!(reports.record(1, &report(A, Some(1_000), used(10.0, 600)), NOW));
        assert!(reports.record(2, &report(B, Some(2_000), used(12.0, 600)), NOW));
        let keys = [format!("claude:{A}"), format!("claude:{B}")];
        let found = shown(
            &reports,
            vec![pane(1, &keys[0], None), pane(2, &keys[1], None)],
            NOW,
        );
        assert_eq!(
            found.panes.iter().map(|p| p.context).collect::<Vec<_>>(),
            [1_000, 2_000].map(|n| Some(FoundContext::new(n, Some(1_000_000))))
        );
        assert_eq!(
            (&*found.limits[0].provider, &*found.limits[0].id),
            ("claude", "claude")
        );
        assert_eq!(found.limits[0].windows.len(), 1);
        assert_eq!(five_hour(&found).0, 12.0);

        // The idle one repeats an older figure, then one of the window before.
        assert!(!reports.record(1, &report(A, Some(1_000), used(10.0, 600)), NOW + 1));
        assert!(!reports.record(1, &report(A, Some(1_000), used(99.0, 300)), NOW + 2));
        assert_eq!(five_hour(&shown(&reports, vec![], NOW)).0, 12.0);
        // A later reset replaces the figure even though it is lower.
        assert!(reports.record(1, &report(A, Some(1_000), used(3.0, 900)), NOW + 3));
        assert_eq!(
            five_hour(&shown(&reports, vec![], NOW)),
            (3.0, Some(NOW + 900_000))
        );
    }

    #[test]
    fn unchanged_numbers_are_not_a_change() {
        let mut reports = Reports::default();
        assert!(reports.record(1, &report(A, Some(41_600), used(10.0, 600)), NOW));
        assert!(!reports.record(1, &report(A, Some(42_400), used(10.4, 600)), NOW + 90_000));
        assert_eq!(shown(&reports, vec![], NOW).limits[0].at, NOW);
        assert!(reports.record(1, &report(A, Some(43_000), used(10.0, 600)), NOW + 1));
        assert!(reports.record(1, &report(A, Some(43_000), used(11.0, 600)), NOW + 2));
    }

    #[test]
    fn a_report_only_reaches_the_pane_that_still_runs_its_session() {
        let mut reports = Reports::default();
        reports.record(1, &report(A, Some(5_000), None), NOW);
        let read = Some(FoundContext::new(9_000, None));
        for other in [
            pane(1, "codex:x", read),
            pane(2, &format!("claude:{A}"), read),
        ] {
            assert_eq!(shown(&reports, vec![other], NOW).panes[0].context, read);
        }
        // Nothing but a session id, or no id at all, changes nothing shown.
        let mut anonymous = report(A, Some(5_000), None);
        anonymous.session_id = None;
        assert!(!reports.record(3, &anonymous, NOW));
    }

    #[test]
    fn the_transcript_wins_when_it_is_newer_or_the_report_is_empty() {
        let mut reports = Reports::default();
        let key = format!("claude:{A}");
        let read = Some(FoundContext::new(9_000, None));
        let with_window = |n| Some(FoundContext::new(n, Some(1_000_000)));
        reports.record(1, &report(A, Some(5_000), None), NOW);
        let mut later = pane(1, &key, read);
        later.active_at = NOW + OUTRUN_MS + 1;
        assert_eq!(
            shown(&reports, vec![later], NOW).panes[0].context,
            with_window(9_000)
        );
        // After /compact and before the first answer there is no count.
        reports.record(1, &report(A, None, None), NOW);
        assert_eq!(
            shown(&reports, vec![pane(1, &key, read)], NOW).panes[0].context,
            with_window(9_000)
        );
        assert_eq!(
            shown(&reports, vec![pane(1, &key, None)], NOW).panes[0].context,
            None
        );
    }

    #[test]
    fn a_window_that_started_again_says_so_and_nonsense_is_bounded() {
        let mut reports = Reports::default();
        let week = 7 * 86_400;
        reports.record(1, &report(A, None, used(50.0, -week)), NOW);
        assert!(reports.limits.is_empty());
        // One that started again keeps its place and says when it did.
        reports.record(1, &report(A, None, used(50.0, -1)), NOW);
        assert_eq!(
            five_hour(&shown(&reports, vec![], NOW)),
            (50.0, Some(NOW - 1000))
        );
        assert_eq!(reports.next_reset(NOW), None);
        reports.record(1, &report(A, None, used(1e300, 600)), NOW);
        assert_eq!(five_hour(&shown(&reports, vec![], NOW)).0, 100.0);
        assert_eq!(reports.next_reset(NOW), Some(Duration::from_secs(601)));
        assert_eq!(reports.next_reset(NOW + 600_000), None);
        let later = NOW + (600 + week) * 1000;
        assert!(shown(&reports, vec![], later).limits.is_empty());
        // A reset years away cannot pin the figure.
        let mut reports = Reports::default();
        reports.record(1, &report(A, None, used(80.0, 100_000_000)), NOW);
        assert!(reports.record(1, &report(A, None, used(2.0, 600)), NOW));
        assert_eq!(five_hour(&shown(&reports, vec![], NOW)).0, 2.0);
        for pty in 0..200 {
            reports.record(pty, &report(A, Some(1), None), NOW);
        }
        assert_eq!(reports.panes.len(), MAX_PANES);
    }
}
