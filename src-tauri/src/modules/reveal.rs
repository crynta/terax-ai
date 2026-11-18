//! A desktop tool (MenuTools) shows the terminal an agent runs in: `pane.reveal`
//! names a process, Terax finds the pane whose shell is that process or one of
//! its parents, and the window brings the pane forward with a short highlight.

use serde::Serialize;
use terax_control_protocol::PaneRevealParams;

/// Agent states the highlight can tell apart, in MenuTools' words.
const STATES: &[&str] = &["input", "running", "done", "idle"];

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct RevealTarget {
    pub pane_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<&'static str>,
}

pub fn resolve(
    params: &PaneRevealParams,
    shells: &[(u32, u32)],
    parent: impl Fn(u32) -> Option<u32>,
) -> Result<RevealTarget, (&'static str, &'static str)> {
    if params.pid <= 1 {
        return Err(("invalid_params", "pid must name a process"));
    }
    let state = match params.state.as_deref() {
        None => None,
        Some(state) => Some(
            *STATES
                .iter()
                .find(|known| **known == state)
                .ok_or(("invalid_params", "unknown state"))?,
        ),
    };
    let pane_id = crate::modules::mobile::process::pane_of(params.pid, shells, parent).ok_or((
        "not_in_terax",
        "the process does not run in a Terax terminal",
    ))?;
    Ok(RevealTarget { pane_id, state })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn params(pid: u32, state: Option<&str>) -> PaneRevealParams {
        PaneRevealParams {
            pid,
            state: state.map(str::to_string),
        }
    }

    fn parents(pairs: &[(u32, u32)]) -> impl Fn(u32) -> Option<u32> {
        let map: HashMap<u32, u32> = pairs.iter().copied().collect();
        move |pid| map.get(&pid).copied()
    }

    #[test]
    fn finds_the_pane_of_an_agent_below_its_shell() {
        let tree = parents(&[(900, 800), (800, 300), (300, 1)]);
        assert_eq!(
            resolve(&params(900, Some("input")), &[(300, 7), (400, 8)], &tree),
            Ok(RevealTarget {
                pane_id: 7,
                state: Some("input")
            })
        );
        assert_eq!(
            resolve(&params(300, None), &[(300, 7)], &tree),
            Ok(RevealTarget {
                pane_id: 7,
                state: None
            })
        );
    }

    #[test]
    fn refuses_processes_outside_terax_and_bad_input() {
        let tree = parents(&[(900, 800), (800, 1)]);
        assert_eq!(
            resolve(&params(900, None), &[(300, 7)], &tree)
                .unwrap_err()
                .0,
            "not_in_terax"
        );
        for pid in [0, 1] {
            assert_eq!(
                resolve(&params(pid, None), &[(1, 7)], &tree).unwrap_err().0,
                "invalid_params"
            );
        }
        assert_eq!(
            resolve(&params(300, Some("<script>")), &[(300, 7)], &tree).unwrap_err(),
            ("invalid_params", "unknown state")
        );
    }

    #[test]
    fn params_refuse_unknown_fields() {
        let parsed: Result<PaneRevealParams, _> =
            serde_json::from_value(serde_json::json!({ "pid": 5, "command": "rm" }));
        assert!(parsed.is_err());
    }
}
