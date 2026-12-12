use super::*;

struct NoJournal;

impl Journal for NoJournal {
    fn save<'a>(&'a self, _: &'a [Value]) -> BoxFuture<'a, Result<(), String>> {
        panic!("the scheduling test never writes")
    }
}

#[test]
fn schedules_a_quiet_gap_but_caps_continuous_updates_at_four_seconds() {
    let start = Instant::now();
    let mut last_saved = None;
    let mut checkpoint = Checkpoint::new(&NoJournal, &[], "test", &mut last_saved);
    assert!(checkpoint.due.is_none());
    checkpoint.changed(start);
    assert_eq!(checkpoint.due, Some(start + Duration::from_secs(1)));

    for tick in 1..=8 {
        checkpoint.changed(start + Duration::from_millis(tick * 500));
    }
    assert_eq!(checkpoint.due, Some(start + Duration::from_secs(4)));
}

#[test]
fn spaces_checkpoints_two_seconds_apart() {
    let start = Instant::now();
    let mut last_saved = Some(start);
    let mut checkpoint = Checkpoint::new(&NoJournal, &[], "test", &mut last_saved);
    checkpoint.changed(start + Duration::from_millis(100));
    assert_eq!(checkpoint.due, Some(start + Duration::from_secs(2)));
}
