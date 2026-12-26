use super::*;

fn consent() -> Consent {
    Consent {
        identity: Identity {
            pid: 123,
            start: 456,
            session: "session".into(),
            job: "job".into(),
            cwd: "/p".into(),
        },
        project: "/p".into(),
        request: "request".into(),
        decision: Decision::Pending,
        plan: false,
        agent: None,
    }
}
#[test]
fn background_consent_is_exact_and_cannot_be_reanswered_or_inherited() {
    let mut c = consent();
    assert!(c
        .check(&c.identity, "/p")
        .unwrap_err()
        .message
        .contains("Continue with other work"));
    c.answer(true).unwrap();
    assert!(c.check(&c.identity, "/p").is_ok());
    assert!(c.answer(false).is_err());
    assert!(c.check(&c.identity, "/other-project").is_err());
    for field in 0..6 {
        let mut successor = c.identity.clone();
        match field {
            0 => successor.pid += 1,
            1 => successor.start += 1,
            2 => successor.session.push('2'),
            3 => successor.job.push('2'),
            4 => successor.cwd.push_str("/other"),
            _ => {
                successor.pid += 1;
                successor.start += 1;
            }
        }
        assert!(c.check(&successor, "/p").is_err());
    }
    c.decision = Decision::Denied;
    assert!(c
        .check(&c.identity, "/p")
        .unwrap_err()
        .message
        .contains("Do not retry"));
    assert!(c.answer(true).is_err());
    let mut refused = consent();
    refused.answer(false).unwrap();
    assert!(refused.answer(true).is_err());
    assert!(
        Consents::default().sessions.is_empty(),
        "restart has no grants"
    );
}
