use super::*;
use serde_json::json;

const NOW: u64 = 1_730_947_200_000;
const ORDERS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

fn feed(limits: &mut Limits, method: &str, at_ms: u64, body: &Value) -> bool {
    let source = limits.source.clone();
    limits.observe(&source, method, at_ms, &serde_json::to_vec(body).unwrap())
}

fn read(body: &Value) -> Limits {
    let mut limits = Limits::default();
    assert!(feed(&mut limits, READ, NOW, body));
    limits
}

#[test]
fn a_sparse_percentage_preserves_a_known_duration_without_inventing_a_reset() {
    let body = |primary| json!({"rateLimits": {"limitId": "a", "primary": primary}});
    let result = body(json!({"usedPercent": 10, "windowDurationMins": 15}));
    let patch = body(json!({"usedPercent": 20}));
    for delayed in [false, true] {
        let mut limits = Limits::default();
        if !delayed {
            assert!(feed(&mut limits, READ, 1000, &result));
        }
        assert!(feed(&mut limits, UPDATED, 2000, &patch));
        if delayed {
            assert!(feed(&mut limits, READ, 1000, &result));
        }
        let primary = limits.primary().unwrap().primary.unwrap();
        assert_eq!(primary.used_percent, 20);
        assert_eq!(primary.duration_mins, Some(15));
        assert_eq!(primary.freshness(2000), Freshness::Unknown);
    }
}

#[test]
fn a_delayed_read_replays_only_same_tick_events_received_after_dispatch() {
    let mut limits = Limits::default();
    let earlier = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 10}}});
    let later = json!({"rateLimits": {"limitId": "a", "secondary": {"usedPercent": 25}}});
    let result = json!({"rateLimits": {"limitId": "a", "primary": null,
        "secondary": {"usedPercent": 5, "resetsAt": 3}}});

    assert!(feed(&mut limits, UPDATED, 1000, &earlier));
    let start = limits.start_read(1000);
    let source = limits.source.clone();
    assert!(feed(&mut limits, UPDATED, 1000, &later));
    assert!(limits.finish_read(&source, &start, &serde_json::to_vec(&result).unwrap()));

    let bucket = limits.primary().unwrap();
    assert!(bucket.primary.is_none());
    let secondary = bucket.secondary.unwrap();
    assert_eq!(secondary.used_percent, 25);
    assert_eq!(secondary.resets_at_secs, Some(3));
}

#[test]
fn a_read_start_is_only_valid_for_its_original_snapshot_and_source() {
    let mut limits = Limits::default();
    let first = limits.new_source();
    let body = br#"{"rateLimits":{"limitId":"a","primary":{"usedPercent":0}}}"#;
    let start = limits.start_read(NOW);
    assert!(limits.finish_read(&first, &start, body));
    assert!(!limits.finish_read(&first, &start, body));

    let pending = limits.start_read(NOW);
    let second = limits.new_source();
    assert!(!limits.finish_read(&first, &pending, body));
    assert!(!limits.finish_read(&second, &pending, body));
    assert!(limits.primary().is_none());
}

#[test]
fn delayed_reads_respect_intermediate_window_changes() {
    let body = |primary| json!({"rateLimits": {"limitId": "a", "primary": primary}});
    let result = body(json!({"usedPercent": 10, "windowDurationMins": 15, "resetsAt": 10}));
    for (change, restore, expected) in [
        (
            json!({"usedPercent": 20, "windowDurationMins": 30}),
            json!({"usedPercent": 21, "windowDurationMins": 15}),
            (Some(15), None),
        ),
        (
            json!({"usedPercent": 20, "resetsAt": 20}),
            json!({"usedPercent": 21, "resetsAt": 10}),
            (None, Some(10)),
        ),
    ] {
        for delayed in [false, true] {
            let mut limits = Limits::default();
            if !delayed {
                assert!(feed(&mut limits, READ, 1000, &result));
            }
            assert!(feed(&mut limits, UPDATED, 2000, &body(change.clone())));
            assert!(feed(&mut limits, UPDATED, 3000, &body(restore.clone())));
            if delayed {
                assert!(feed(&mut limits, READ, 1000, &result));
            }
            let primary = limits.primary().unwrap().primary.unwrap();
            assert_eq!((primary.duration_mins, primary.resets_at_secs), expected);
            assert_eq!((primary.used_percent, primary.observed_at_ms), (21, 3000));
        }
    }
}

#[test]
fn rolling_updates_match_chronological_delivery_at_every_read_position() {
    let body = |primary| json!({"rateLimits": {"limitId": "a", "primary": primary}});
    let result = body(json!({"usedPercent": 1, "windowDurationMins": 15, "resetsAt": 10}));
    let events = [
        Value::Null,
        json!({"usedPercent": 2}),
        json!({"usedPercent": 3, "resetsAt": 10}),
        json!({"usedPercent": 4, "resetsAt": 20}),
        json!({"usedPercent": 5, "windowDurationMins": 15}),
        json!({"usedPercent": 6, "windowDurationMins": 30}),
        json!({"usedPercent": 7, "resetsAt": null}),
        json!({"usedPercent": 8, "windowDurationMins": null}),
    ]
    .map(body);
    for first in &events {
        for second in &events {
            for third in &events {
                let samples = [first, second, third];
                let run = |position, order: [usize; 3]| {
                    let mut limits = Limits::default();
                    for (i, index) in order.into_iter().enumerate() {
                        if position == i {
                            assert!(feed(&mut limits, READ, 1000, &result));
                        }
                        let observed =
                            feed(&mut limits, UPDATED, 2000 + index as u64, samples[index]);
                        if order[..i].iter().all(|&earlier| earlier < index) {
                            assert!(observed);
                        }
                    }
                    if position == 3 {
                        assert!(feed(&mut limits, READ, 1000, &result));
                    }
                    limits.primary().unwrap().primary.map(|window| {
                        (
                            window.used_percent,
                            window.duration_mins,
                            window.resets_at_secs,
                            window.observed_at_ms,
                        )
                    })
                };
                let expected = run(0, ORDERS[0]);
                for order in ORDERS {
                    for position in 0..=3 {
                        assert_eq!(run(position, order), expected, "{order:?} {position}");
                    }
                }
            }
        }
    }
}

#[test]
fn restoring_a_cleared_duration_does_not_restore_the_previous_reset() {
    let body = |primary| json!({"rateLimits": {"limitId": "a", "primary": primary}});
    let result = body(json!({"usedPercent": 10, "windowDurationMins": 15, "resetsAt": 10}));
    let clear = body(json!({"usedPercent": 20, "windowDurationMins": null}));
    let restore = body(json!({"usedPercent": 21, "windowDurationMins": 15}));
    for delayed in [false, true] {
        let mut limits = Limits::default();
        if !delayed {
            assert!(feed(&mut limits, READ, 1000, &result));
        }
        assert!(feed(&mut limits, UPDATED, 2000, &clear));
        assert!(feed(&mut limits, UPDATED, 3000, &restore));
        if delayed {
            assert!(feed(&mut limits, READ, 1000, &result));
        }
        let primary = limits.primary().unwrap().primary.unwrap();
        assert_eq!(primary.used_percent, 21);
        assert_eq!(primary.duration_mins, Some(15));
        assert_eq!(primary.resets_at_secs, None);
        assert_eq!(primary.freshness(3000), Freshness::Unknown);
    }
}

#[test]
fn a_late_second_bucket_can_make_an_earlier_unnamed_percentage_ambiguous() {
    let result = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 10}}});
    let extra = json!({"rateLimits": {"limitId": "b", "primary": {"usedPercent": 20}}});
    let unnamed = json!({"rateLimits": {"primary": {"usedPercent": 90}}});
    for delayed in [false, true] {
        let mut limits = Limits::default();
        if !delayed {
            assert!(feed(&mut limits, READ, NOW, &result));
        }
        assert!(feed(&mut limits, UPDATED, NOW + 2, &unnamed));
        assert!(feed(&mut limits, UPDATED, NOW + 1, &extra));
        if delayed {
            assert!(feed(&mut limits, READ, NOW, &result));
        }
        assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 10);
        assert_eq!(limits.buckets()["b"].primary.unwrap().used_percent, 20);
    }
}

#[test]
fn two_samples_of_a_second_bucket_establish_when_the_primary_became_ambiguous() {
    let result = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 10}}});
    let events = [
        json!({"rateLimits": {"limitId": "b", "primary": {"usedPercent": 20}}}),
        json!({"rateLimits": {"primary": {"usedPercent": 90}}}),
        json!({"rateLimits": {"limitId": "b", "primary": {"usedPercent": 30}}}),
    ];
    for order in ORDERS {
        for position in 0..=3 {
            let mut limits = Limits::default();
            for (i, index) in order.into_iter().enumerate() {
                if i == position {
                    assert!(feed(&mut limits, READ, NOW, &result));
                }
                feed(&mut limits, UPDATED, NOW + index as u64 + 1, &events[index]);
            }
            if position == 3 {
                assert!(feed(&mut limits, READ, NOW, &result));
            }
            let a = limits.primary().unwrap().primary.unwrap();
            let b = limits.buckets()["b"].primary.unwrap();
            assert_eq!(
                (a.used_percent, a.observed_at_ms),
                (10, NOW),
                "{order:?} {position}"
            );
            assert_eq!((b.used_percent, b.observed_at_ms), (30, NOW + 3));
        }
    }
}

#[test]
fn a_new_snapshot_rechecks_unnamed_updates_against_its_own_buckets() {
    for ambiguous in [false, true] {
        let mut next = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 15}}});
        if ambiguous {
            next["rateLimitsByLimitId"] = json!({"b": {}});
        }
        let events = [
            (
                READ,
                json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 10}}}),
            ),
            (
                UPDATED,
                json!({"rateLimits": {"limitId": "b", "primary": {"usedPercent": 20}}}),
            ),
            (READ, next),
            (UPDATED, json!({"rateLimits": {"primary": null}})),
            (
                UPDATED,
                json!({"rateLimits": {"limitId": "b", "primary": {"usedPercent": 30}}}),
            ),
        ];
        for order in ORDERS {
            for first in 0..=3 {
                for second in 0..=4 {
                    let mut sequence = order.map(|i| [1, 3, 4][i]).to_vec();
                    sequence.insert(first, 0);
                    sequence.insert(second, 2);
                    let mut limits = Limits::default();
                    for &index in &sequence {
                        let (method, body) = &events[index];
                        feed(&mut limits, method, NOW + index as u64, body);
                    }
                    let a = limits.primary().unwrap();
                    assert_eq!(
                        a.primary.map(|window| window.used_percent),
                        ambiguous.then_some(15),
                        "{sequence:?}"
                    );
                    assert_eq!(a.observed_at_ms, NOW + if ambiguous { 2 } else { 3 });
                    let b = limits.buckets()["b"].primary.unwrap();
                    assert_eq!((b.used_percent, b.observed_at_ms), (30, NOW + 4));
                }
            }
        }
    }
}

#[test]
fn a_late_duration_change_still_invalidates_a_reset_on_a_newer_sparse_window() {
    let mut limits = read(&json!({"rateLimits": {"limitId": "a", "primary": {
        "usedPercent": 5, "windowDurationMins": 15, "resetsAt": 1730947300
    }}}));
    let usage = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 21}}});
    let duration = json!({"rateLimits": {"limitId": "a", "primary": {
        "usedPercent": 20, "windowDurationMins": 30
    }}});
    assert!(feed(&mut limits, UPDATED, NOW + 2, &usage));
    assert!(feed(&mut limits, UPDATED, NOW + 1, &duration));
    let window = limits.primary().unwrap().primary.unwrap();
    assert_eq!((window.used_percent, window.observed_at_ms), (21, NOW + 2));
    assert_eq!(
        (window.duration_mins, window.resets_at_secs),
        (Some(30), None)
    );
}

#[test]
fn a_clear_in_the_same_millisecond_as_compaction_still_applies() {
    let mut limits = Limits::default();
    let usage = json!({"rateLimits": {
        "limitId": "a", "limitName": "x".repeat(MAX_PAYLOAD_BYTES / 2),
        "primary": {"usedPercent": 90}
    }});
    let clear = json!({"rateLimits": {"limitId": "a", "primary": null}});
    assert!(feed(&mut limits, UPDATED, NOW, &usage));
    assert_eq!(limits.discarded_through, Some(NOW));
    assert!(feed(&mut limits, UPDATED, NOW, &clear));
    assert!(!feed(&mut limits, READ, NOW, &usage));
    assert!(limits.buckets()["a"].primary.is_none());
}

#[test]
fn an_unnamed_clear_before_the_initial_read_waits_for_a_unique_primary() {
    let named = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 20}}});
    let clear = json!({"rateLimits": {"primary": null}});
    for ambiguous in [false, true] {
        let mut limits = Limits::default();
        assert!(feed(&mut limits, UPDATED, NOW + 1, &named));
        assert!(feed(&mut limits, UPDATED, NOW + 2, &clear));
        assert!(limits.primary().is_none());
        let mut result = json!({"rateLimits": {"limitId": "a"}});
        if ambiguous {
            result["rateLimitsByLimitId"] = json!({"b": {}});
        }
        assert!(feed(&mut limits, READ, NOW, &result));
        let window = limits.primary().unwrap().primary;
        assert_eq!(window.map(|w| w.used_percent), ambiguous.then_some(20));
    }
}

#[test]
fn a_future_bucket_does_not_make_an_earlier_anonymous_clear_ambiguous() {
    let messages = [
        (
            READ,
            NOW + 2,
            json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 10}}}),
        ),
        (UPDATED, NOW + 3, json!({"rateLimits": {"primary": null}})),
        (
            UPDATED,
            NOW + 4,
            json!({"rateLimits": {"limitId": "b", "primary": {"usedPercent": 20}}}),
        ),
    ];
    for order in ORDERS {
        let mut limits = read(&json!({"rateLimits": {"limitId": "a"}}));
        for i in order {
            let (method, at, body) = &messages[i];
            assert!(feed(&mut limits, method, *at, body), "{order:?} at {i}");
        }
        assert!(limits.primary().unwrap().primary.is_none());
        assert_eq!(limits.buckets()["b"].primary.unwrap().used_percent, 20);
    }
}

#[test]
fn a_delayed_read_can_make_a_previously_unambiguous_update_ambiguous() {
    let mut limits = read(&json!({"rateLimits": {"limitId": "a"}}));
    let update = json!({"rateLimits": {"primary": {"usedPercent": 90}}});
    let result = json!({
        "rateLimits": {"limitId": "a", "primary": {"usedPercent": 10}},
        "rateLimitsByLimitId": {"a": {}, "b": {}}
    });
    assert!(feed(&mut limits, UPDATED, NOW + 3, &update));
    assert!(feed(&mut limits, READ, NOW + 2, &result));
    assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 10);
}

#[test]
fn two_sparse_updates_keep_supplied_metadata_when_the_read_arrives_last() {
    let mut limits = Limits::default();
    let body = |primary| json!({"rateLimits": {"limitId": "a", "primary": primary}});
    let duration = body(json!({"usedPercent": 20, "windowDurationMins": 15}));
    let usage = body(json!({"usedPercent": 21}));
    let result = body(json!({"usedPercent": 10, "resetsAt": 10}));
    assert!(feed(&mut limits, UPDATED, 2000, &duration));
    assert!(feed(&mut limits, UPDATED, 3000, &usage));
    assert!(feed(&mut limits, READ, 1000, &result));
    let primary = limits.primary().unwrap().primary.unwrap();
    assert_eq!(primary.used_percent, 21);
    assert_eq!(primary.duration_mins, Some(15));
    assert_eq!(primary.resets_at_secs, Some(10));
}

#[test]
fn a_later_named_window_does_not_replace_an_unnamed_label() {
    let mut limits = Limits::default();
    let label = json!({"rateLimits": {"limitName": "Standard"}});
    let usage = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 20}}});
    let result = json!({"rateLimits": {"limitId": "a"}});
    assert!(feed(&mut limits, UPDATED, 3, &label));
    assert!(feed(&mut limits, UPDATED, 4, &usage));
    assert!(feed(&mut limits, READ, 2, &result));
    let bucket = limits.primary().unwrap();
    assert_eq!(bucket.name.as_deref(), Some("Standard"));
    assert_eq!(bucket.primary.unwrap().used_percent, 20);
}

#[test]
fn matching_null_resets_allow_complementary_duration_in_one_read() {
    let limits = read(&json!({
        "rateLimits": {"limitId": "a", "primary": {
            "usedPercent": 5, "windowDurationMins": 15, "resetsAt": null
        }},
        "rateLimitsByLimitId": {"a": {"primary": {"usedPercent": 5, "resetsAt": null}}}
    }));
    let primary = limits.primary().unwrap().primary.unwrap();
    assert_eq!(primary.duration_mins, Some(15));
    assert_eq!(primary.resets_at_secs, None);
}

#[test]
fn late_reads_fill_untouched_fields_without_reviving_clears() {
    let mut limits = Limits::default();
    let result = json!({"rateLimits": {
        "limitId": "a", "primary": {"usedPercent": 10, "resetsAt": 1730947300},
        "secondary": {"usedPercent": 30}
    }});
    let patch = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 80}}});
    assert!(feed(&mut limits, UPDATED, NOW + 20, &patch));
    assert!(feed(&mut limits, READ, NOW + 10, &result));
    let bucket = limits.primary().unwrap();
    let primary = bucket.primary.unwrap();
    assert_eq!(primary.used_percent, 80);
    assert_eq!(primary.resets_at_secs, Some(1_730_947_300));
    assert_eq!(bucket.secondary.unwrap().used_percent, 30);
    assert_eq!(bucket.secondary.unwrap().observed_at_ms, NOW + 10);

    let patch = json!({"rateLimits": {
        "limitId": "a", "primary": null,
        "secondary": {"usedPercent": 90, "resetsAt": 1730947400}
    }});
    assert!(feed(&mut limits, UPDATED, NOW + 40, &patch));
    assert!(feed(&mut limits, READ, NOW + 30, &result));
    let bucket = limits.primary().unwrap();
    assert!(bucket.primary.is_none());
    let secondary = bucket.secondary.unwrap();
    assert_eq!(secondary.used_percent, 90);
    assert_eq!(secondary.resets_at_secs, Some(1_730_947_400));
}

#[test]
fn an_unnamed_update_cannot_choose_between_buckets_in_either_order() {
    let result = json!({
        "rateLimits": {"limitId": "a", "primary": {"usedPercent": 10}},
        "rateLimitsByLimitId": {"a": {}, "b": {"primary": {"usedPercent": 20}}}
    });
    let patch = json!({"rateLimits": {"primary": {"usedPercent": 90}}});
    let mut limits = read(&result);
    assert!(!feed(&mut limits, UPDATED, NOW + 20, &patch));
    assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 10);

    let mut limits = Limits::default();
    assert!(feed(&mut limits, UPDATED, NOW + 20, &patch));
    assert!(feed(&mut limits, READ, NOW + 10, &result));
    assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 10);
    assert_eq!(limits.buckets()["b"].primary.unwrap().used_percent, 20);
}

#[test]
fn matching_read_views_complete_a_window_without_a_known_reset() {
    let limits = read(&json!({
        "rateLimits": {"limitId": "a", "primary": {"usedPercent": 5, "windowDurationMins": 15}},
        "rateLimitsByLimitId": {"a": {"primary": {"usedPercent": 5}}}
    }));
    let primary = limits.buckets()["a"].primary.unwrap();
    assert_eq!(primary.duration_mins, Some(15));
    assert_eq!(primary.freshness(NOW), Freshness::Unknown);
}

#[test]
fn legacy_windows_keep_their_units_and_expire_at_the_reset_second() {
    let limits = read(&json!({
        "rateLimits": {
            "primary": {"usedPercent": 0, "windowDurationMins": 15, "resetsAt": 1730947201},
            "secondary": {"usedPercent": 100, "windowDurationMins": 10080}
        }
    }));
    assert!(limits.buckets().is_empty());
    let bucket = limits.primary().unwrap();
    let first = bucket.primary.unwrap();
    let second = bucket.secondary.unwrap();
    assert_eq!((first.used_percent, first.remaining_percent()), (0, 100));
    assert_eq!((second.used_percent, second.remaining_percent()), (100, 0));
    assert_eq!(first.duration_mins, Some(15));
    assert_eq!(second.duration_mins, Some(10080));
    assert_eq!(first.resets_at_secs, Some(1_730_947_201));
    assert_eq!(first.observed_at_ms, NOW);
    assert_eq!(first.freshness(NOW - 1), Freshness::Unknown);
    assert_eq!(first.freshness(NOW + 999), Freshness::Current);
    assert_eq!(first.freshness(NOW + 1000), Freshness::Expired);
    assert_eq!(first.freshness(NOW + 1001), Freshness::Expired);
    assert_eq!(second.freshness(NOW), Freshness::Unknown);
}

#[test]
fn alias_and_bucket_keys_are_distinct_and_sparse_updates_are_local() {
    let mut limits = read(&json!({
        "rateLimits": {"limitId": "codex", "primary": {"usedPercent": 25}},
        "rateLimitsByLimitId": {
            "codex": {
                "limitId": "codex", "limitName": "Standard", "planType": "plus",
                "primary": {"usedPercent": 25, "windowDurationMins": 15, "resetsAt": 1730948100},
                "secondary": {"usedPercent": 60}
            },
            "primary": {"primary": {"usedPercent": 42}}
        }
    }));
    assert_eq!(limits.buckets().len(), 2);
    let body = json!({"rateLimits": {
        "limitId": "codex", "limitName": null, "primary": {"usedPercent": 31},
        "future": {"usedPercent": 98}
    }});
    assert!(feed(&mut limits, UPDATED, NOW + 20, &body));
    let main = limits.primary().unwrap();
    assert!(std::ptr::eq(main, &limits.buckets()["codex"]));
    assert_eq!(main.name.as_deref(), Some("Standard"));
    assert_eq!(main.plan_type.as_deref(), Some("plus"));
    let window = main.primary.unwrap();
    assert_eq!((window.used_percent, window.remaining_percent()), (31, 69));
    assert_eq!(window.duration_mins, Some(15));
    assert_eq!(window.resets_at_secs, Some(1_730_948_100));
    assert_eq!(window.observed_at_ms, NOW + 20);
    assert_eq!(main.secondary.unwrap().observed_at_ms, NOW);
    assert_eq!(limits.buckets()["primary"].observed_at_ms, NOW);
    let body = json!({
        "rateLimits": {"limitId": "codex", "primary": {"usedPercent": 2}}
    });
    assert!(!feed(&mut limits, UPDATED, NOW + 10, &body));
    let body = json!({
        "rateLimits": {"limitId": "primary", "primary": {"usedPercent": 43}}
    });
    assert!(feed(&mut limits, UPDATED, NOW + 10, &body));
    assert_eq!(
        limits.buckets()["primary"].primary.unwrap().used_percent,
        43
    );
    assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 31);
}

#[test]
fn late_reads_protect_newer_buckets_and_source_changes_discard_late_messages() {
    let mut limits = Limits::default();
    let old = limits.new_source();
    let body = br#"{"rateLimits":{"limitId":"a","primary":{"usedPercent":80}}}"#;
    assert!(limits.observe(&old, UPDATED, NOW + 20, body));
    let result = json!({
        "rateLimits": {"limitId": "a", "limitName": "Standard", "primary": {"usedPercent": 10}},
        "rateLimitsByLimitId": {"b": {"primary": {"usedPercent": 30}}}
    });
    assert!(feed(&mut limits, READ, NOW + 10, &result));
    assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 80);
    assert_eq!(limits.primary().unwrap().name.as_deref(), Some("Standard"));
    assert_eq!(limits.buckets()["b"].primary.unwrap().used_percent, 30);
    assert!(!limits.observe(&old, READ, NOW, body));
    let new = limits.new_source();
    assert!(limits.primary().is_none() && limits.buckets().is_empty());
    for method in [READ, UPDATED] {
        assert!(!limits.observe(&old, method, NOW + 30, body));
    }
    assert!(limits.primary().is_none() && limits.buckets().is_empty());
    assert!(limits.observe(&new, READ, NOW, body));
    assert_eq!(limits.primary().unwrap().observed_at_ms, NOW);
}

#[test]
fn a_legacy_alias_never_claims_a_named_bucket_and_old_updates_cannot_revive_it() {
    let mut limits = read(&json!({
        "rateLimits": {"limitId": null, "primary": {"usedPercent": 7}},
        "rateLimitsByLimitId": {"primary": {"primary": {"usedPercent": 8}}}
    }));
    let patch = json!({"rateLimits": {"limitId": "primary", "primary": {"usedPercent": 9}}});
    assert!(feed(&mut limits, UPDATED, NOW + 1, &patch));
    assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 7);
    assert_eq!(limits.buckets().len(), 1);
    let result = json!({"rateLimits": {}, "rateLimitsByLimitId": {}});
    assert!(feed(&mut limits, READ, NOW + 3, &result));
    assert!(!feed(&mut limits, UPDATED, NOW + 2, &patch));
    assert!(limits.buckets().is_empty());
}

#[test]
fn cleared_malformed_and_expired_windows_do_not_inherit_metadata() {
    let result = json!({"rateLimits": {
        "limitId": "codex", "planType": "plus",
        "primary": {"usedPercent": 18, "windowDurationMins": 60, "resetsAt": 1730947201},
        "secondary": {"usedPercent": 12}
    }});
    for (elapsed, primary, reset) in [
        (1, json!({"usedPercent": 20, "resetsAt": null}), None),
        (2, json!({"usedPercent": 20, "resetsAt": NOW}), None),
        (
            3,
            json!({"usedPercent": 20, "windowDurationMins": "60"}),
            None,
        ),
        (
            4,
            json!({"usedPercent": 20, "resetsAt": 1730948200}),
            Some(1_730_948_200),
        ),
        (1000, json!({"usedPercent": 0}), None),
    ] {
        let mut limits = read(&result);
        let patch =
            json!({"rateLimits": {"primary": primary, "secondary": null, "planType": null}});
        assert!(feed(&mut limits, UPDATED, NOW + elapsed, &patch));
        let bucket = limits.primary().unwrap();
        assert_eq!(bucket.plan_type.as_deref(), Some("plus"));
        assert!(bucket.secondary.is_none());
        let window = bucket.primary.unwrap();
        assert_eq!((window.duration_mins, window.resets_at_secs), (None, reset));
    }
}

#[test]
fn a_read_older_than_retained_updates_cannot_replace_the_latest_observation() {
    let mut limits = Limits::default();
    let patch = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 71}}});
    let count = MAX_PAYLOAD_BYTES / std::mem::size_of::<Update>() + 2;
    for i in 1..=count {
        assert!(feed(&mut limits, UPDATED, NOW + i as u64, &patch));
    }
    assert!(limits.update_bytes + limits.current.text_bytes <= MAX_PAYLOAD_BYTES);
    let body = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 23}}});
    assert!(!feed(&mut limits, READ, NOW, &body));
    let bucket = &limits.buckets()["a"];
    assert_eq!(bucket.primary.unwrap().used_percent, 71);
    assert_eq!(bucket.observed_at_ms, NOW + count as u64);
    assert!(feed(&mut limits, READ, NOW + count as u64 + 1, &body));
    assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 23);
    assert!(limits.updates.is_empty());
    assert_eq!(limits.update_bytes, 0);
}

#[test]
fn a_delayed_read_can_identify_a_previously_ambiguous_update() {
    let both = json!({
        "rateLimits": {"limitId": "a", "primary": {"usedPercent": 10}},
        "rateLimitsByLimitId": {"b": {"primary": {"usedPercent": 20}}}
    });
    let update = json!({"rateLimits": {"primary": {"usedPercent": 75}}});
    for update_first in [false, true] {
        let mut limits = Limits::default();
        if update_first {
            assert!(feed(&mut limits, UPDATED, 3000, &update));
        }
        assert!(feed(&mut limits, READ, 1000, &both));
        if !update_first {
            assert!(!feed(&mut limits, UPDATED, 3000, &update));
        }
        assert_eq!(limits.buckets()["a"].primary.unwrap().used_percent, 10);
        assert_eq!(limits.buckets()["b"].primary.unwrap().used_percent, 20);

        let unique = json!({"rateLimits": {"limitId": "b",
            "primary": {"usedPercent": 8, "windowDurationMins": 15, "resetsAt": 3},
            "secondary": {"usedPercent": 40}
        }});
        assert!(feed(&mut limits, READ, 2000, &unique));
        let b = &limits.buckets()["b"];
        let window = b.primary.unwrap();
        assert_eq!((window.used_percent, window.observed_at_ms), (75, 3000));
        assert_eq!((window.duration_mins, window.resets_at_secs), (None, None));
        assert_eq!(b.secondary.unwrap().observed_at_ms, 2000);
    }
}

#[test]
fn an_unnamed_notification_stays_private_until_a_read_identifies_its_bucket() {
    let update = json!({"rateLimits": {"primary": {"usedPercent": 75}}});
    let result = json!({"rateLimits": {"limitId": "b", "primary": {"usedPercent": 8}}});
    let mut limits = Limits::default();
    assert!(feed(&mut limits, UPDATED, NOW + 2, &update));
    assert!(limits.primary().is_none());
    assert!(limits.buckets().is_empty());
    assert!(feed(&mut limits, READ, NOW + 1, &result));
    let b = limits.buckets()["b"].primary.unwrap();
    assert_eq!((b.used_percent, b.observed_at_ms), (75, NOW + 2));
    assert_eq!(limits.buckets().len(), 1);
}

#[test]
fn a_legacy_primary_is_not_an_unassigned_update() {
    let update = json!({"rateLimits": {"primary": {"usedPercent": 75}}});
    let named = json!({"rateLimits": {"limitId": "b", "primary": {"usedPercent": 8}}});
    let legacy = json!({"rateLimits": {"limitId": null, "primary": {"usedPercent": 10}}});
    for late_initial in [false, true] {
        let mut limits = Limits::default();
        if !late_initial {
            assert!(feed(&mut limits, READ, NOW, &legacy));
        }
        assert!(feed(&mut limits, UPDATED, NOW + 2, &update));
        if late_initial {
            assert!(feed(&mut limits, READ, NOW, &legacy));
        }
        assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 75);
        assert!(feed(&mut limits, READ, NOW + 1, &named));
        let b = limits.buckets()["b"].primary.unwrap();
        assert_eq!((b.used_percent, b.observed_at_ms), (8, NOW + 1));
    }
}

#[test]
fn a_delayed_read_cannot_retarget_an_unnamed_event_to_a_different_primary() {
    let update = json!({"rateLimits": {"primary": {"usedPercent": 75}}});
    let result = json!({"rateLimits": {"limitId": "b", "primary": {"usedPercent": 8}}});
    for future_bucket in [false, true] {
        let mut limits = read(&json!({"rateLimits": {"limitId": "a"}}));
        if future_bucket {
            let label = json!({"rateLimits": {"limitId": "b", "limitName": "Standard"}});
            assert!(feed(&mut limits, UPDATED, NOW + 3, &label));
        }
        assert!(feed(&mut limits, UPDATED, NOW + 2, &update));
        assert_eq!(limits.buckets()["a"].primary.unwrap().used_percent, 75);
        assert!(feed(&mut limits, READ, NOW + 1, &result));
        assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 8);
        assert_eq!(limits.buckets().len(), 1);
    }
}

#[test]
fn repeated_updates_share_the_read_budget_and_overflow_is_atomic() {
    let mut limits = Limits::default();
    let name = "x".repeat(MAX_PAYLOAD_BYTES / 2);
    let patch = |id| json!({"rateLimits": {"limitId": id, "limitName": name}});
    assert!(feed(&mut limits, UPDATED, NOW, &patch("a")));
    assert!(feed(&mut limits, UPDATED, NOW + 1, &patch("a")));
    assert!(!feed(&mut limits, UPDATED, NOW + 2, &patch("b")));
    assert_eq!(limits.buckets().len(), 1);
    assert_eq!(limits.buckets()["a"].observed_at_ms, NOW + 1);
}

#[test]
fn missing_or_malformed_fields_do_not_become_zero_or_invent_units() {
    for used in json!([-1, 101, 1.5, "0", null, true]).as_array().unwrap() {
        let mut limits = read(&json!({
            "rateLimitsByLimitId": null,
            "rateLimits": {
                "primary": {"usedPercent": 5},
                "secondary": {"usedPercent": 8, "windowDurationMins": -1, "resetsAt": NOW},
                "individualLimit": {"remainingPercent": 75},
                "credits": {"balance": "42"}, "future": [1, 2]
            },
            "rateLimitResetCredits": {"availableCount": 2}, "future": true
        }));
        let patch = json!({"rateLimits": {"primary": {"usedPercent": used}}});
        assert!(feed(&mut limits, UPDATED, NOW + 1, &patch));
        let bucket = limits.primary().unwrap();
        assert!(bucket.primary.is_none());
        let partial = bucket.secondary.unwrap();
        assert_eq!(partial.used_percent, 8);
        assert_eq!(
            (partial.duration_mins, partial.resets_at_secs),
            (None, None)
        );
    }
    let limits = read(&json!({"rateLimits": {"primary": {"remainingPercent": 5}}}));
    let empty = limits.primary().unwrap();
    assert!(empty.primary.is_none() && empty.secondary.is_none());
}

#[test]
fn only_documented_bodies_within_the_existing_byte_limit_are_accepted() {
    let mut limits = Limits::default();
    let source = limits.new_source();
    let mut body = br#"{"rateLimits":{"primary":{"usedPercent":23}}}"#.to_vec();
    for method in [
        "account/usage/read",
        "account/rateLimitResetCredit/consume",
        "other",
    ] {
        assert!(!limits.observe(&source, method, NOW, &body));
    }
    for bad in [
        "{",
        "{}",
        "[]",
        "[{}]",
        r#"{"rateLimits":null}"#,
        r#"{"rateLimits":[]}"#,
        r#"{"rateLimits":{"limitId":false}}"#,
        r#"{"rateLimits":{},"rateLimitsByLimitId":{"a":{"limitId":"b"}}}"#,
        r#"{"rateLimits":{},"rateLimitsByLimitId":{"":{}}}"#,
        r#"{"result":{"rateLimits":{}}}"#,
    ] {
        assert!(!limits.observe(&source, READ, NOW, bad.as_bytes()));
    }
    body.resize(MAX_PAYLOAD_BYTES, b' ');
    assert!(limits.observe(&source, READ, NOW, &body));
    body.push(b' ');
    assert!(!limits.observe(&source, UPDATED, NOW + 1, &body));
    assert_eq!(limits.primary().unwrap().observed_at_ms, NOW);
}
