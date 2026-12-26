# Background consent: preflight for brief 174

1. Another terminal under the same OS user can read and modify that user's Claude records and copy Terax environment values.
2. Those records, titles, folders and inherited values cannot themselves grant consent.
3. Unix control peers now have kernel-verified process identity and lifetime; invented request PIDs cannot select another caller.
4. TCP has no authenticated peer and must never acquire background-consent rights.
5. Each request must also prove a live Claude ancestor, registry start time, exact session/job and project.
6. Consent must remain in memory, bound to that full identity, and expire on exit, restart or explicit revocation.
7. Only the person in the Terax window may grant it; a tool, hook or CLI may request but never grant it.
8. Descendant workers must stay within project writes and no network, with permission requests routed to the person.
9. This grants no additional OS rights to a same-user attacker, but borrowing another conversation's consent remains forbidden.
10. Descriptor proxying or code injection into an approved process is outside peer authentication; unproven requirements must still refuse.

## Accepted prerequisites

175 authenticates the Unix peer and its lifetime. 176 enforces the descendant
worker boundary, including the owner's native read-only run at b7957b1d.
Consent now uses these accepted prerequisites; TCP cannot request or reuse it.
Claude 2.1.352 hook result delivery has not been proven for background leads.
Results therefore remain visibly queued and are retrieved with agent_read.
