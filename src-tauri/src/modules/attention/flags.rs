use super::*;
#[cfg(any(unix, test))]
use terax_orchestrator::{error, mcp::FlagKind, OrchErrorCode as Code, Result};

impl Ledger {
    #[cfg(any(unix, test))]
    pub fn flag(
        &mut self,
        key: &str,
        kind: FlagKind,
        text: String,
        now: u64,
    ) -> Result<Option<String>> {
        let session = self
            .live
            .get(key)
            .filter(|a| a.checked && a.working.is_some())
            .ok_or_else(|| error(Code::CallerUnknown, "Expected a working Terax session"))?;
        let turn = session.turn;
        let lead = session.lead.clone();
        let project = session.project.clone();
        if let Some(row) = self.book.rows.get(key) {
            if row.flag_turn == Some(turn) {
                return Err(error(Code::BudgetExceeded, "Only one flag call per turn"));
            }
            if kind != FlagKind::Clear {
                if row.muted {
                    return Err(error(
                        Code::NotPermittedForAgents,
                        "Flags muted for this session",
                    ));
                }
                if row.flags.len() >= 3 {
                    return Err(error(Code::CapReached, "Three flags already open"));
                }
            }
        }
        self.edit(key, &project, now, |r| {
            r.lead = lead.clone();
            r.flag_turn = Some(turn);
            if kind == FlagKind::Clear {
                r.flags.clear();
            } else {
                r.flags.push(Flag {
                    kind: if kind == FlagKind::Ready {
                        AttentionKind::Ready
                    } else {
                        AttentionKind::NeedsYou
                    },
                    text,
                    at: now,
                });
            }
            true
        });
        Ok(lead)
    }
    pub fn person_sent(&mut self, key: &str) {
        if let Some(row) = self.book.rows.get_mut(key) {
            if row.written() {
                self.touch(key);
            }
        }
    }
}
