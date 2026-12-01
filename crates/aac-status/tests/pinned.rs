//! The composer's words, over small fixture inputs. No share, no database, no clock: every
//! test passes `nowMs` itself.

use aac_num::ecma::parse_instant;
use aac_status::pinned::{ComposeInput, PinnedUpdate, compose};
use serde_json::{Value, json};

const NOW: i64 = 1_794_116_000_000; // 2026-11-08T05:33:20Z
const OFFSET: i64 = -300; // the dashboard's zone, for clock times

fn input(extra: Value) -> ComposeInput {
    let base = json!({ "nowMs": NOW, "utcOffsetMinutes": OFFSET });
    let mut merged = base.as_object().unwrap().clone();
    for (key, value) in extra.as_object().unwrap() {
        merged.insert(key.clone(), value.clone());
    }
    serde_json::from_value(Value::Object(merged)).unwrap()
}

fn pin(id: &str, order: Value) -> Value {
    json!({
        "machine": "vm", "id": id, "title": format!("Thread {id}"),
        "pinnedAt": "2026-11-08T10:00:00Z", "pinOrderKey": order
    })
}

fn thread(fields: Value) -> Value {
    // The composer takes the thread's fields flattened, as the TypeScript side projects them.
    let mut merged = json!({
        "writer": "vm.pm7-build", "writtenAt": "2026-11-08T05:30:00Z", "writtenAtMs": NOW - 200_000,
        "seq": 12, "state": "working", "ttlSeconds": 1800
    })
    .as_object()
    .unwrap()
    .clone();
    for (key, value) in fields.as_object().unwrap() {
        merged.insert(key.clone(), value.clone());
    }
    Value::Object(merged)
}

fn one_update(input: &ComposeInput) -> PinnedUpdate {
    compose(input).updates.into_iter().next().unwrap()
}

fn check_day_only_rollover(day: &str, encoded: &str, midnight: &str, offset_ms: i64) {
    let midnight = parse_instant(midnight).unwrap();
    let mut fixture = json!({
        "nowMs": midnight - offset_ms,
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "writtenAtMs": midnight - 1_800_000,
            "next": "Send the result", "nextBy": encoded
        }))],
        "tasks": [{
            "writer":"vm.pm7-build", "writtenAtMs": midnight - 1_800_000, "seq":1,
            "project":"pm7", "stream":"f",
            "items":[{"id":"a","title":"Send results","state":"todo","dueDay":day}]
        }]
    });
    for (now, label, late) in [
        (midnight - offset_ms, "by Wed", false),
        (midnight - 1, "by Wed", false),
        (midnight, "late, was due by Wed", true),
    ] {
        fixture["nowMs"] = json!(now);
        let update = as_json(&one_update(&input(fixture.clone())));
        assert_eq!(update["nextTime"], json!({"text": label, "late": late}));
        assert_eq!(update["left"][0]["time"], update["nextTime"]);
        assert_eq!(update["lateCount"], if late { 2 } else { 0 });
    }
}

#[test]
fn november_writer_day_only_next_and_task_turn_late_together() {
    check_day_only_rollover("2026-11-18", "2026-11-19T04:59:59Z", "2026-11-19T05:00:00Z", 500);
}

#[test]
fn july_writer_day_only_next_and_task_turn_late_at_est_midnight() {
    check_day_only_rollover("2026-07-15", "2026-07-16T03:59:59Z", "2026-07-16T05:00:00Z", 1_800_000);
}

#[test]
fn explicitly_timed_next_can_use_the_same_instant_as_a_legacy_day_marker() {
    let mut fixture = json!({
        "nowMs": parse_instant("2026-11-19T04:59:59.500Z").unwrap(),
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "writtenAtMs": parse_instant("2026-11-19T04:50:00Z").unwrap(),
            "next": "Send the result", "nextBy": "2026-11-19T04:59:59Z", "nextByDay": null
        }))]
    });
    let view = one_update(&input(fixture.clone()));
    assert_eq!(
        as_json(&view)["nextTime"],
        json!({"text":"late, was due 11:59 PM","late":true})
    );

    let thread = &mut fixture["threads"][0];
    thread["nextByDay"] = json!("2026-11-18");
    thread.as_object_mut().unwrap().remove("nextBy");
    let view = one_update(&input(fixture));
    assert_eq!(as_json(&view)["nextTime"], json!({"text":"by Wed","late":false}));
}

#[test]
fn an_alias_board_wins_over_a_newer_shared_board() {
    let mut fixture = json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [
            thread(json!({"t3Thread":"t1","project":"pm7","stream":"f"})),
            thread(json!({"t3Thread":"t1","writer":"vm.old-name","writtenAtMs":NOW-300_000,
                          "project":"pm7","stream":"f"}))
        ],
        "tasks": [
            {"writer":"vm.old-name","writtenAtMs":NOW-100_000,"seq":1,"project":"pm7","stream":"f",
             "items":[{"id":"own","title":"Wait for the test logs","state":"waiting"}]},
            {"writer":"vm.peer-fixture","writtenAtMs":NOW,"seq":9,"project":"pm7","stream":"f",
             "items":[{"id":"peer","title":"Run the next batch","state":"working"}]}
        ]
    });
    let update = as_json(&one_update(&input(fixture.clone())));
    assert_eq!(update["displayState"], "waiting");
    assert_eq!(update["board"]["writer"], "vm.old-name");
    assert_eq!(update["board"]["shared"], false);
    assert_eq!(update["left"][0]["id"], "own");

    fixture["tasks"].as_array_mut().unwrap().remove(0);
    let update = as_json(&one_update(&input(fixture)));
    assert_eq!(update["displayState"], "working");
    assert_eq!(update["board"]["writer"], "vm.peer-fixture");
    assert_eq!(update["board"]["shared"], true);
    assert_eq!(update["left"][0]["id"], "peer");
}

#[test]
fn the_full_update_from_a_reporting_thread() {
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "name": "pm7-build", "harness": "claude",
            "model": "claude-opus-5-5", "modelLabel": "Opus 5.5", "effort": "xhigh",
            "project": "puppet-master", "stream": "F",
            "doing": "Windows 10 sweep for stream F, batch 9."
        }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "puppet-master", "projectLabel": "Puppet Master",
            "stream": "F", "streamLabel": "PM7 follow-ups",
            "items": [
                { "id": "F-07", "title": "Tray icon sharp at 125% scale", "state": "fixing",
                  "updatedAtMs": null,
                  "reviews": [
                    { "atMs": NOW - 3_600_000, "verdict": "fail" },
                    { "atMs": NOW - 1_800_000, "verdict": "fail" },
                    { "atMs": NOW - 600_000, "verdict": "fail" }
                  ] },
                { "id": "F-08", "title": "Sticker block landed", "state": "landed",
                  "landed": { "atMs": NOW - 500_000 } },
                { "id": "F-01", "title": "Plan the sweep", "state": "done",
                  "updatedAtMs": NOW - 900_000 }
            ]
        })]
    }));
    let view = compose(&built);
    assert_eq!(view.head, "1 pinned in T3 · 1 looping");
    let update = &view.updates[0];
    assert_eq!(
        update.who.as_deref(),
        Some("Puppet Master · pm7-build · Opus 5.5 xhigh")
    );
    assert_eq!(update.report_state, "fresh");
    assert_eq!(update.percent.as_ref().unwrap().text, "66%");
    assert_eq!(update.percent.as_ref().unwrap().done, Some(2));
    assert_eq!(update.percent.as_ref().unwrap().of, Some(3));
    assert_eq!(update.now.as_deref(), Some("Windows 10 sweep for stream F, batch 9."));
    assert_eq!(update.blocked.as_ref().unwrap().text, "None.");
    assert_eq!(update.looping.answer, "yes");
    assert_eq!(
        update.looping.text,
        "Yes. F-07 has gone back for fixes 3 times without a passing review."
    );
    // Left has the looping item first; done is newest landed first.
    let left: Vec<&str> = update
        .left
        .as_ref()
        .unwrap()
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    assert_eq!(left, ["F-07"]);
    let done: Vec<&str> = update
        .done
        .as_ref()
        .unwrap()
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    assert_eq!(done, ["F-08", "F-01"]);
    assert_eq!(update.updated.as_ref().unwrap().text, "Updated 3 min ago");
    assert_eq!(view.counts.looping, 1);
    assert_eq!(view.counts.waiting_on_you, 0);
}

#[test]
fn the_who_line_labels_the_project_and_the_model_or_says_what_it_knows() {
    // No board and a model the catalog does not know: the project id and the raw model
    // id show as written, never invented labels — and the bare stream letter stays out.
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "name": "some-thread",
            "model": "some/unknown-1", "effort": "high",
            "project": "some-project", "stream": "X"
        }))]
    }));
    assert_eq!(
        one_update(&built).who.as_deref(),
        Some("some-project · some-thread · some/unknown-1 high")
    );
    // No name at all: the board's stream label stands in for the middle part.
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "project": "puppet-master", "stream": "F"
        }))],
        "tasks": [json!({
            "writer": "vm.other", "writtenAtMs": NOW - 100_000, "seq": 1,
            "project": "puppet-master", "projectLabel": "Puppet Master",
            "stream": "F", "streamLabel": "PM7 follow-ups",
            "items": []
        })]
    }));
    assert_eq!(
        one_update(&built).who.as_deref(),
        Some("Puppet Master · PM7 follow-ups")
    );
}

#[test]
fn a_standalone_status_refusal_attaches_to_its_pin() {
    // F13: a pinned writer whose status.json was refused with no good copy carries the
    // refusal on its own pin, not only at panel level. The thread report matches the
    // pin by the normalised id (B8); the refusal matches the thread's writer.
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "mcp:launch:t1", "doing": "Sweeping." }))],
        "statusProblems": [json!({
            "file": "writers/vm.pm7-build/status.json",
            "reason": "status.json looping.state is missing or not valid",
            "sinceMs": NOW - 600_000
        })]
    }));
    let view = compose(&built);
    let update = &view.updates[0];
    // The thread reports, so the pin is not "not reporting yet".
    assert_eq!(update.report_state, "fresh");
    let refusal = update.refusal.as_ref().expect("refusal on the pin");
    assert_eq!(refusal.file, "writers/vm.pm7-build/status.json");
    assert_eq!(refusal.reason, "status.json looping.state is missing or not valid");
    assert_eq!(refusal.since_ms, Some(NOW - 600_000));
    // The panel entry stays, too.
    assert_eq!(view.status_problems.len(), 1);
    assert_eq!(view.status_problems[0].file, "writers/vm.pm7-build/status.json");
}

#[test]
fn waiting_on_you_names_the_card_and_keeps_the_reported_waits() {
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "project": "pm7", "stream": "f",
            "blockedOn": { "kind": "owner", "what": "Pick the reviewers for batch B09", "since": null }
        }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f",
            "items": [
                { "id": "F-02", "title": "Icon set", "state": "blocked",
                  "blockedOn": { "kind": "owner", "what": "Choose the icon set", "since": null } },
                { "id": "F-03", "title": "Build icons", "state": "todo",
                  "blockedOn": { "kind": "review", "what": "A reviewer for F-02", "since": null } }
            ]
        })],
        "openCards": [json!({
            "writer": "vm.pm7-build", "id": "card-1", "seq": 3, "title": "Which tray icon?"
        })],
        "statuses": [json!({
            "writer": "vm.pm7-build", "writtenAt": "2026-11-08T05:00:00Z",
            "writtenAtMs": NOW - 2_000_000, "seq": 18, "t3Thread": "t1",
            "summary": "Sweeping.", "percent": null,
            "blockers": [ { "text": "Say yes or no to the tray icon", "waitingOn": "owner" } ]
        })]
    }));
    let update = one_update(&built);
    assert!(update.blocked.as_ref().unwrap().waiting_on_you);
    assert_eq!(
        update.blocked.as_ref().unwrap().text,
        "Waiting on you: Which tray icon? Blocked: Pick the reviewers for batch B09 (waiting on owner); \
         Choose the icon set (waiting on owner); A reviewer for F-02 (waiting on review); Say yes or no to the tray icon (waiting on owner)."
    );
}

#[test]
fn only_question_judgement_and_action_cards_make_a_pin_wait_on_you() {
    // D10: an objection ("shipping tonight unless you object") and a sample card must
    // not read as "Waiting on you"; a judgement card and a kindless card must.
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1" }))],
        "openCards": [
            json!({ "writer": "vm.pm7-build", "id": "obj", "seq": 1,
                    "title": "Shipping tonight unless you object.", "kind": "objection" }),
            json!({ "writer": "vm.pm7-build", "id": "sam", "seq": 1,
                    "title": "A format sample.", "kind": "sample" }),
            json!({ "writer": "vm.pm7-build", "id": "jud", "seq": 1,
                    "title": "Measure the tray at 125%?", "kind": "judgement" }),
            json!({ "writer": "vm.pm7-build", "id": "que", "seq": 1,
                    "title": "Which tray icon?" }),
        ]
    }));
    let update = one_update(&built);
    let blocked = update.blocked.as_ref().unwrap();
    assert!(blocked.waiting_on_you);
    assert_eq!(
        blocked.text,
        "Waiting on you: Measure the tray at 125%?; Which tray icon?"
    );
    // Objection and sample cards alone leave the pin without a wait.
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1" }))],
        "openCards": [
            json!({ "writer": "vm.pm7-build", "id": "obj", "seq": 1,
                    "title": "Shipping tonight unless you object.", "kind": "objection" }),
            json!({ "writer": "vm.pm7-build", "id": "sam", "seq": 1,
                    "title": "A format sample.", "kind": "sample" }),
        ]
    }));
    assert_eq!(one_update(&built).blocked, None);
}

#[test]
fn a_blocked_state_without_a_reason_stays_blocked() {
    // `thread@1.state = "blocked"` (or a `tasks@1` item) with no `blockedOn`: the state is
    // known, the reason is not, and the update must say both — never "None." (Sol M1).
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "state": "blocked" }))]
    }));
    let update = one_update(&built);
    assert_eq!(
        update.blocked.as_ref().unwrap().text,
        "Blocked; the report does not say on what."
    );
    assert!(!update.blocked.as_ref().unwrap().waiting_on_you);

    // A blocked item without a reason names the item, still never "None."
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f",
            "items": [ { "id": "B-1", "title": "Fixture blocked item", "state": "blocked" } ]
        })]
    }));
    let update = one_update(&built);
    assert_eq!(
        update.blocked.as_ref().unwrap().text,
        "Blocked on B-1; the report does not say on what."
    );
    assert!(!update.blocked.as_ref().unwrap().waiting_on_you);

    // A blocked thread and a named blocker together: the named one reads as before, the
    // unexplained one says so beside it.
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "state": "blocked", "project": "pm7", "stream": "f",
            "blockedOn": { "kind": "review", "what": "A reviewer for B-2", "since": null }
        }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f",
            "items": [ { "id": "B-2", "title": "Fixture blocked item", "state": "blocked" } ]
        })]
    }));
    let update = one_update(&built);
    assert_eq!(
        update.blocked.as_ref().unwrap().text,
        "Blocked: A reviewer for B-2 (waiting on review). Blocked on B-2; the report does not say on what."
    );
}

#[test]
fn a_thread_with_no_report_says_so_and_stops() {
    let built = input(json!({ "pins": [pin("t1", json!("a"))] }));
    let update = one_update(&built);
    assert_eq!(update.report_state, "none");
    assert_eq!(
        update.report_note.as_deref(),
        Some("This thread doesn't report its status yet.")
    );
    assert_eq!(update.percent, None);
    // D8: with no report there is no invented "No task list." sentence or blocker
    // either: null, and the page says "No task lists yet".
    assert_eq!(update.percent_note, None);
    assert_eq!(update.blocked, None);
    assert_eq!(update.left, None);
    assert_eq!(update.done, None);
    assert_eq!(update.looping.answer, "cantTell");
    assert_eq!(update.updated, None);
    assert_eq!(update.who, None);
    let view = compose(&built);
    assert_eq!(view.head, "1 pinned in T3");
}

#[test]
fn stopped_reporting_is_named_with_its_age_and_an_unpin_hint() {
    let stale_at = NOW - 25 * 24 * 60 * 60 * 1000;
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "writtenAt": "2025-10-14T05:30:00Z", "writtenAtMs": stale_at,
            "doing": "Old work."
        }))],
        "statuses": [json!({
            "writer": "vm.pm7-build", "writtenAt": "2025-10-14T05:00:00Z",
            "writtenAtMs": stale_at - 60_000, "seq": 3, "t3Thread": "t1",
            "summary": "The last summary.", "percent": 70
        })]
    }));
    let update = one_update(&built);
    assert_eq!(update.report_state, "stale");
    assert_eq!(
        update.stale_note.as_deref(),
        Some("No status update for 25 days. If it is finished, unpin it in T3.")
    );
    assert_eq!(update.summary.as_deref(), Some("The last summary."));
    assert_eq!(update.updated.as_ref().unwrap().text, "Updated 25 days ago");
    // No task list is reachable without the thread's project and stream match; the estimate
    // stands in.
    assert_eq!(update.percent.as_ref().unwrap().text, "70%");
    assert_eq!(update.percent_note.as_deref(), Some("About 70%, by its own estimate."));
}

#[test]
fn a_past_time_to_live_counts_as_stopped_even_inside_a_day() {
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "writtenAtMs": NOW - 3 * 60 * 60 * 1000,
            "ttlSeconds": 1800
        }))]
    }));
    assert_eq!(one_update(&built).report_state, "stale");
}

#[test]
fn an_unreadable_report_greys_the_last_good_copy_with_a_clock_time() {
    let since = NOW - 4 * 60 * 60 * 1000;
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "writtenAtMs": NOW - 60_000,
            "problem": "its content is not valid", "problemSinceMs": since
        }))]
    }));
    let update = one_update(&built);
    assert_eq!(update.report_state, "unreadable");
    // The problem began at 01:33:20Z, which the dashboard's zone (UTC-5) shows as 8:33 PM.
    assert_eq!(
        update.unreadable_note.as_deref(),
        Some("Could not be read since 8:33 PM.")
    );
}

#[test]
fn the_task_list_and_the_estimate_disagreeing_is_said_both_ways() {
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f",
            "items": [
                { "id": "F-01", "title": "a", "state": "done" },
                { "id": "F-02", "title": "b", "state": "todo" },
                { "id": "F-03", "title": "c", "state": "todo" }
            ]
        })],
        "statuses": [json!({
            "writer": "vm.pm7-build", "writtenAt": "2026-11-08T05:00:00Z",
            "writtenAtMs": NOW - 2_000_000, "seq": 18, "t3Thread": "t1",
            "summary": "Sweeping.", "percent": 70
        })]
    }));
    let update = one_update(&built);
    assert_eq!(update.percent.as_ref().unwrap().text, "33%");
    assert_eq!(
        update.percent_note.as_deref(),
        Some("Its task list says 1 of 3 (33%); the thread estimates 70%.")
    );
}

#[test]
fn no_task_list_and_an_estimate_shows_the_estimate_by_its_own_words() {
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "statuses": [json!({
            "writer": "vm.pm7-build", "writtenAt": "2026-11-08T05:00:00Z",
            "writtenAtMs": NOW - 2_000_000, "seq": 18, "t3Thread": "t1",
            "summary": "Half done.", "percent": 50,
            "left": [ { "id": "F-07", "title": "Tray icon sharp at 125% scale" } ],
            "done": [ { "id": "F-08", "title": "Sticker block landed" } ]
        })]
    }));
    let update = one_update(&built);
    assert_eq!(update.percent.as_ref().unwrap().text, "50%");
    assert_eq!(update.percent_note.as_deref(), Some("About 50%, by its own estimate."));
    // Without a task list, the status document's own left and done stand in.
    assert_eq!(update.left.as_ref().unwrap()[0].id, "F-07");
    assert_eq!(update.done.as_ref().unwrap()[0].id, "F-08");
    assert_eq!(update.now.as_deref(), Some("Half done."));
}

#[test]
fn the_loop_rule_fires_at_three_failing_reviews_in_a_row_and_names_the_item() {
    let board = |reviews: Value| {
        input(json!({
            "pins": [pin("t1", json!("a"))],
            "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
            "tasks": [json!({
                "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
                "project": "pm7", "stream": "f",
                "items": [ { "id": "F-07", "title": "Tray icon", "state": "fixing",
                              "reviews": reviews } ]
            })]
        }))
    };
    let two = board(json!([
        { "atMs": NOW - 3_600_000, "verdict": "fail" },
        { "atMs": NOW - 1_800_000, "verdict": "fail" }
    ]));
    assert_eq!(one_update(&two).looping.answer, "no");

    let three = board(json!([
        { "atMs": NOW - 3_600_000, "verdict": "fail" },
        { "atMs": NOW - 1_800_000, "verdict": "fail" },
        { "atMs": NOW - 600_000, "verdict": "fail" }
    ]));
    assert_eq!(one_update(&three).looping.answer, "yes");

    // A passing round starts the count over, so old failures do not loop.
    let passed = board(json!([
        { "atMs": NOW - 3_600_000, "verdict": "fail" },
        { "atMs": NOW - 1_800_000, "verdict": "fail" },
        { "atMs": NOW - 1_200_000, "verdict": "pass" },
        { "atMs": NOW - 600_000, "verdict": "fail" }
    ]));
    assert_eq!(one_update(&passed).looping.answer, "no");
}

#[test]
fn reviews_count_by_date_not_list_order() {
    // F11: four fails and then a pass, written newest first: by list order the pass
    // resets and the fails loop; by date the fails build and the pass clears it.
    let newest_first = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f",
            "items": [ { "id": "F-07", "title": "Tray icon", "state": "review",
                "reviews": [
                    { "atMs": NOW - 600_000, "verdict": "pass" },
                    { "atMs": NOW - 1_800_000, "verdict": "fail" },
                    { "atMs": NOW - 2_400_000, "verdict": "fail" },
                    { "atMs": NOW - 3_000_000, "verdict": "fail" },
                    { "atMs": NOW - 3_600_000, "verdict": "fail" }
                ] } ]
        })]
    }));
    assert_eq!(one_update(&newest_first).looping.answer, "no");
}

#[test]
fn a_passing_or_unclear_verdict_never_counts_as_a_failing_round() {
    let board = |reviews: Value| {
        input(json!({
            "pins": [pin("t1", json!("a"))],
            "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
            "tasks": [json!({
                "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
                "project": "pm7", "stream": "f",
                "items": [ { "id": "F-07", "title": "Tray icon", "state": "review",
                              "reviews": reviews } ]
            })]
        }))
    };
    // Passing with follow-ups is a pass, however it is spelled.
    for verdict in [
        "PASS WITH FOLLOW-UPS",
        " pass with notes ",
        "Pass with nonblocking follow-ups",
        "passed",
        "LGTM",
    ] {
        let follow_ups = board(json!([
            { "atMs": NOW - 3_600_000, "verdict": "PASS WITH FOLLOW-UPS" },
            { "atMs": NOW - 1_800_000, "verdict": "PASS WITH FOLLOW-UPS" },
            { "atMs": NOW - 600_000, "verdict": verdict }
        ]));
        assert_eq!(
            one_update(&follow_ups).looping.answer,
            "no",
            "verdict {verdict} must not count as a failing round"
        );
    }
    // A verdict that says neither (the reviewer's own words) is unclear: it never counts
    // toward a loop, and since B3 it no longer resets the count either - free wording
    // between two fails must not hide the loop those fails make.
    let unclear = board(json!([
        { "atMs": NOW - 3_600_000, "verdict": "fail" },
        { "atMs": NOW - 1_800_000, "verdict": "fail" },
        { "atMs": NOW - 1_200_000, "verdict": "inconclusive: rerun the probes" },
        { "atMs": NOW - 600_000, "verdict": "fail" }
    ]));
    assert_eq!(one_update(&unclear).looping.answer, "yes");
    // Alone it is still never a loop: unclear rounds never count.
    let only_unclear = board(json!([
        { "atMs": NOW - 1_800_000, "verdict": "fail" },
        { "atMs": NOW - 1_200_000, "verdict": "inconclusive: rerun the probes" },
        { "atMs": NOW - 600_000, "verdict": "inconclusive: rerun the probes" }
    ]));
    assert_eq!(one_update(&only_unclear).looping.answer, "no");

    // The documented failure spellings still fail, case and trim included.
    for verdict in ["FAIL", " Failed ", "BLOCK", "blocked", "CHANGES REQUESTED", "rejected"] {
        let failing = board(json!([
            { "atMs": NOW - 3_600_000, "verdict": "fail" },
            { "atMs": NOW - 1_800_000, "verdict": "fail" },
            { "atMs": NOW - 600_000, "verdict": verdict }
        ]));
        assert_eq!(
            one_update(&failing).looping.answer,
            "yes",
            "verdict {verdict} must count as a failing round"
        );
    }
}

#[test]
fn reviews_outside_the_loop_window_do_not_loop_and_undated_ones_do() {
    // The window spans four days (B3): a daily-fail loop is still a loop, and only reviews
    // older than that stop counting.
    let outside = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f",
            "items": [ { "id": "F-07", "title": "Tray icon", "state": "fixing",
                "reviews": [
                    { "atMs": NOW - 6 * 24 * 60 * 60 * 1000, "verdict": "fail" },
                    { "atMs": NOW - 5 * 24 * 60 * 60 * 1000, "verdict": "fail" },
                    { "atMs": NOW - 4 * 24 * 60 * 60 * 1000 - 1, "verdict": "fail" }
                ] } ]
        })]
    }));
    // D8: with every review outside the window the board proves nothing about looping now,
    // so it says "Can't tell.", never an invented "No.".
    assert_eq!(one_update(&outside).looping.answer, "cantTell");

    let undated = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f",
            "items": [ { "id": "F-07", "title": "Tray icon", "state": "fixing",
                "reviews": [ { "atMs": null, "verdict": "fail" },
                             { "atMs": null, "verdict": "fail" },
                             { "atMs": null, "verdict": "fail" } ] } ]
        })]
    }));
    assert_eq!(one_update(&undated).looping.answer, "yes");
}

#[test]
fn the_threads_own_looping_answer_is_used_when_the_board_stays_quiet() {
    let base = || {
        input(json!({
            "pins": [pin("t1", json!("a"))],
            "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
            "statuses": [json!({
                "writer": "vm.pm7-build", "writtenAt": "2026-11-08T05:00:00Z",
                "writtenAtMs": NOW - 2_000_000, "seq": 18, "t3Thread": "t1",
                "summary": "Sweeping."
            })]
        }))
    };
    let mut said_yes = base();
    said_yes.statuses[0].looping = Some(
        serde_json::from_value(json!({
            "state": "yes", "text": "F-07: 5 fix rounds, same finding"
        }))
        .unwrap(),
    );
    let update = one_update(&said_yes);
    assert_eq!(update.looping.answer, "yes");
    assert_eq!(update.looping.text, "Yes. F-07: 5 fix rounds, same finding");

    let mut said_no = base();
    said_no.statuses[0].looping = Some(serde_json::from_value(json!({ "state": "no" })).unwrap());
    assert_eq!(one_update(&said_no).looping.text, "No.");

    // No board and no answer: can't tell.
    assert_eq!(one_update(&base()).looping.text, "Can't tell.");
}

#[test]
fn a_machine_that_could_not_be_read_is_named_with_its_reason() {
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "machineProblems": [
            { "machine": "mac", "code": "did_not_answer" },
            { "machine": "windows", "code": "shape" },
            { "machine": "nas1", "code": "io" }
        ]
    }));
    let view = compose(&built);
    assert_eq!(view.machine_problems.len(), 3);
    assert_eq!(
        view.machine_problems[0].text,
        "Pinned threads unavailable on the Mac: it did not answer."
    );
    assert_eq!(
        view.machine_problems[1].text,
        "Pinned threads unavailable on Windows: T3's state file changed shape."
    );
    assert_eq!(
        view.machine_problems[2].text,
        "Pinned threads unavailable on Nas1: T3's state file could not be read."
    );
    assert_eq!(view.machine_problems[0].label, "the Mac");
}

#[test]
fn a_truncated_pin_list_shows_its_pins_and_names_the_remainder() {
    // Past the reader's row budget the list is not blanked: the pins compose as usual and
    // the machine note counts the ones not shown, in so many words.
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "machineProblems": [
            { "machine": "vm", "code": "truncated", "notShown": 5 }
        ]
    }));
    let view = compose(&built);
    assert_eq!(view.updates.len(), 1);
    assert_eq!(view.machine_problems.len(), 1);
    assert_eq!(
        view.machine_problems[0].text,
        "Pinned threads on the VM: showing the first 1000, and 5 more pinned threads not shown."
    );
}

#[test]
fn the_head_counts_looping_and_waiting_pins() {
    let built = input(json!({
        "pins": [pin("t1", json!("a")), pin("t2", json!("b"))],
        "threads": [
            thread(json!({ "writer": "vm.pm7-design", "t3Thread": "t1", "project": "pm7", "stream": "f",
                "blockedOn": { "kind": "owner", "what": "Pick reviewers", "since": null } })),
            thread(json!({ "writer": "vm.pm7-build", "t3Thread": "t2", "project": "pm7", "stream": "g" }))
        ],
        "openCards": [{"writer": "vm.pm7-design", "id": "pick", "seq": 1, "title": "Who should review?"}],
        "tasks": [
            json!({
                "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
                "project": "pm7", "stream": "g",
                "items": [ { "id": "F-07", "title": "Tray icon", "state": "fixing",
                    "reviews": [ { "atMs": NOW - 600_000, "verdict": "fail" },
                                 { "atMs": NOW - 300_000, "verdict": "fail" },
                                 { "atMs": NOW - 100_000, "verdict": "fail" } ] } ]
            })
        ]
    }));
    let view = compose(&built);
    assert_eq!(view.head, "2 pinned in T3 · 1 looping · 1 waiting on you");
    assert_eq!(view.counts.pinned, 2);
}

#[test]
fn age_words_use_plain_units() {
    let at = |ms| {
        let built = input(json!({
            "pins": [pin("t1", json!("a"))],
            "threads": [thread(json!({ "t3Thread": "t1", "writtenAtMs": NOW - ms }))]
        }));
        one_update(&built).updated.as_ref().unwrap().text.clone()
    };
    assert_eq!(at(30_000), "Updated just now");
    assert_eq!(at(6 * 60_000), "Updated 6 min ago");
    assert_eq!(at(3 * 60 * 60 * 1000), "Updated 3 hours ago");
    assert_eq!(at(60 * 60 * 1000), "Updated 1 hour ago");
    assert_eq!(at(2 * 24 * 60 * 60 * 1000), "Updated 2 days ago");
}

#[test]
fn dropped_items_never_count_against_the_percent_or_the_left_list() {
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f",
            "items": [
                { "id": "F-01", "title": "a", "state": "done" },
                { "id": "F-02", "title": "b", "state": "dropped" },
                { "id": "F-03", "title": "c", "state": "dropped" },
                { "id": "F-04", "title": "d", "state": "todo" }
            ]
        })]
    }));
    let update = one_update(&built);
    assert_eq!(update.percent.as_ref().unwrap().text, "50%");
    assert_eq!(update.percent.as_ref().unwrap().of, Some(2));
    let left: Vec<&str> = update
        .left
        .as_ref()
        .unwrap()
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    assert_eq!(left, ["F-04"]);
}

#[test]
fn two_threads_of_one_pin_uses_the_newest_report() {
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [
            thread(json!({ "t3Thread": "t1", "writtenAtMs": NOW - 500_000,
                           "doing": "Old doing." })),
            thread(json!({ "t3Thread": "t1", "writtenAtMs": NOW - 60_000,
                           "doing": "New doing." }))
        ]
    }));
    assert_eq!(one_update(&built).now.as_deref(), Some("New doing."));
}

#[test]
fn a_task_board_that_cannot_be_read_says_so_beside_its_counts() {
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f", "problem": "its content is not valid",
            "items": [ { "id": "F-01", "title": "a", "state": "done" },
                       { "id": "F-02", "title": "b", "state": "todo" } ]
        })]
    }));
    let update = one_update(&built);
    assert_eq!(update.percent.as_ref().unwrap().text, "50%");
    assert_eq!(
        update.percent_note.as_deref(),
        Some("Its task list could not be read; these counts are its last good copy.")
    );
}

#[test]
fn a_task_read_problem_still_warns_when_the_estimate_disagrees() {
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f", "problem": "EIO",
            "items": [
                { "id": "F-01", "title": "a", "state": "done" },
                { "id": "F-02", "title": "b", "state": "todo" }
            ]
        })],
        "statuses": [json!({
            "writer": "vm.pm7-build", "writtenAt": "2026-11-08T05:00:00Z",
            "writtenAtMs": NOW - 2_000_000, "seq": 18, "t3Thread": "t1",
            "summary": "Sweeping.", "percent": 90
        })]
    }));
    let update = one_update(&built);
    assert_eq!(update.percent.as_ref().unwrap().text, "50%");
    assert_eq!(update.percent.as_ref().unwrap().done, Some(1));
    assert_eq!(update.percent.as_ref().unwrap().of, Some(2));
    assert_eq!(
        update.percent_note.as_deref(),
        Some(
            "Its task list says 1 of 2 (50%); the thread estimates 90%. Its task list could not be read; these counts are its last good copy."
        )
    );
}

#[test]
fn a_thread_waiting_on_a_question_card_is_never_stale() {
    // F4: waiting through an open question card is waiting on the owner. A waiting
    // report three hours past its ttl must not read as stale while its card is open.
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "state": "waiting", "ttlSeconds": 1800,
            "writtenAtMs": NOW - 3 * 60 * 60 * 1000
        }))],
        "openCards": [json!({
            "writer": "vm.pm7-build", "id": "card-1", "seq": 3,
            "title": "Which tray icon?", "kind": "question"
        })]
    }));
    let update = one_update(&built);
    assert_eq!(update.report_state, "fresh");
    let blocked = update.blocked.as_ref().unwrap();
    assert!(blocked.waiting_on_you);
    assert_eq!(blocked.text, "Waiting on you: Which tray icon?");
    // An objection card asks nothing of the owner: the same report is stale.
    let objected = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "state": "waiting", "ttlSeconds": 1800,
            "writtenAtMs": NOW - 3 * 60 * 60 * 1000
        }))],
        "openCards": [json!({
            "writer": "vm.pm7-build", "id": "card-1", "seq": 3,
            "title": "Shipping tonight unless you object.", "kind": "objection"
        })]
    }));
    assert_eq!(one_update(&objected).report_state, "stale");
}

#[test]
fn a_blocked_or_waiting_state_without_a_heartbeat_is_never_stale() {
    // N4 (composer side): the documented null-ttl rule exempts blocked/waiting states.
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "state": "waiting", "ttlSeconds": null,
            "writtenAtMs": NOW - 3 * 24 * 60 * 60 * 1000
        }))]
    }));
    assert_eq!(one_update(&built).report_state, "fresh");
    // With a ttl set, the state alone does not exempt: the same report is stale.
    let set = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "state": "waiting", "ttlSeconds": 1800,
            "writtenAtMs": NOW - 3 * 24 * 60 * 60 * 1000
        }))]
    }));
    assert_eq!(one_update(&set).report_state, "stale");
}

#[test]
fn a_legacy_owner_wait_without_a_card_does_not_exempt_a_lapsed_heartbeat() {
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "state": "blocked", "ttlSeconds": null,
            "writtenAtMs": NOW - 3 * 24 * 60 * 60 * 1000,
            "blockedOn": {
                "kind": "owner", "what": "Approve the redesign",
                "since": "2026-11-07T04:03:20Z", "sinceMs": NOW - 90 * 60 * 1000
            }
        }))]
    }));
    let update = one_update(&built);
    assert_eq!(update.report_state, "fresh");
    assert!(!update.blocked.as_ref().unwrap().waiting_on_you);
    assert_eq!(
        update.blocked.as_ref().unwrap().text,
        "Blocked: Approve the redesign (waiting on owner)."
    );
    // A heartbeat that lapsed while it waits says nothing either.
    let lapsed = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "state": "waiting", "ttlSeconds": 1800,
            "writtenAtMs": NOW - 3 * 60 * 60 * 1000,
            "blockedOn": { "kind": "owner", "what": "Pick the reviewers", "sinceMs": null }
        }))]
    }));
    let update = one_update(&lapsed);
    assert_eq!(update.report_state, "stale");
    assert_eq!(
        update.blocked.as_ref().unwrap().text,
        "Blocked: Pick the reviewers (waiting on owner)."
    );
}

#[test]
fn one_wait_from_two_tasks_names_both_tasks() {
    // RECHECK-1 L9: the same owner-wait words from two different tasks used to collapse into one
    // line, so the page was one task short. One line, both tasks named; the structured waits stay
    // two, so the sheet lists each task's wait.
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "state": "working", "writtenAtMs": NOW - 200_000
        }))],
        "tasks": [{
            "writer":"vm.pm7-build", "writtenAtMs": NOW - 200_000, "seq":1,
            "project":"pm7", "stream":"f",
            "items":[
                {"id":"F-01","title":"Icon","state":"blocked",
                 "blockedOn":{"kind":"owner","what":"Approve the plan","since":null}},
                {"id":"F-02","title":"Tray","state":"blocked",
                 "blockedOn":{"kind":"owner","what":"Approve the plan","since":null}}
            ]
        }]
    }));
    let update = one_update(&built);
    assert_eq!(update.waits.len(), 2, "both tasks keep their own wait");
    assert_eq!(
        update.blocked.as_ref().unwrap().text,
        "Blocked: Approve the plan (waiting on owner) (F-01, F-02)."
    );
    // One task's words stay one plain line: the task list only appears when it disambiguates.
    let single = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "state": "working", "writtenAtMs": NOW - 200_000
        }))],
        "tasks": [{
            "writer":"vm.pm7-build", "writtenAtMs": NOW - 200_000, "seq":1,
            "project":"pm7", "stream":"f",
            "items":[{"id":"F-01","title":"Icon","state":"blocked",
                      "blockedOn":{"kind":"owner","what":"Approve the plan","since":null}}]
        }]
    }));
    assert_eq!(
        one_update(&single).blocked.as_ref().unwrap().text,
        "Blocked: Approve the plan (waiting on owner)."
    );
}

#[test]
fn the_loop_rule_matches_fail_wording_by_prefix() {
    // B3: reviewers here word a failing round "FAIL, one Medium"; the rule must read it as a
    // fail the way it already reads "PASS WITH NOTES" as a pass.
    let day = 24 * 60 * 60 * 1000i64;
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f",
            "items": [
                { "id": "S-01", "title": "Sweep", "state": "fixing", "reviews": [
                    { "atMs": NOW - 9 * 3_600_000, "verdict": "FAIL, one Medium" },
                    { "atMs": NOW - 6 * 3_600_000, "verdict": "FAIL, one Medium" },
                    { "atMs": NOW - 3 * 3_600_000, "verdict": "FAIL, one Medium" }
                ] },
                { "id": "S-02", "title": "Daily", "state": "fixing", "reviews": [
                    { "atMs": NOW - 4 * day + 3_600_000, "verdict": "fail" },
                    { "atMs": NOW - 3 * day + 3_600_000, "verdict": "fail" },
                    { "atMs": NOW - 2 * day + 3_600_000, "verdict": "fail" },
                    { "atMs": NOW - day + 3_600_000, "verdict": "fail" }
                ] },
                { "id": "S-03", "title": "Unclear", "state": "fixing", "reviews": [
                    { "atMs": NOW - 9 * 3_600_000, "verdict": "fail" },
                    { "atMs": NOW - 6 * 3_600_000, "verdict": "cannot verify on the phone" },
                    { "atMs": NOW - 3 * 3_600_000, "verdict": "fail" },
                    { "atMs": NOW - 2 * 3_600_000, "verdict": "fail" }
                ] },
                { "id": "S-04", "title": "Never a loop", "state": "fixing", "reviews": [
                    { "atMs": NOW - 9 * 3_600_000, "verdict": "cannot verify on the phone" },
                    { "atMs": NOW - 6 * 3_600_000, "verdict": "cannot verify on the phone" },
                    { "atMs": NOW - 3 * 3_600_000, "verdict": "cannot verify on the phone" },
                    { "atMs": NOW - 2 * 3_600_000, "verdict": "cannot verify on the phone" }
                ] }
            ]
        })]
    }));
    let view = compose(&built);
    let update = &view.updates[0];
    // Before the rule read these boards, every one of S-01..S-03 said "No." (an unknown
    // verdict reset the count; a day-old fail fell out of the window). Now the worst item
    // of the board loops and is named; S-04's unclear verdicts never loop on their own.
    assert_eq!(update.looping.answer, "yes");
    assert!(
        update
            .looping
            .text
            .starts_with("Yes. S-02 has gone back for fixes 4 times")
            || update
                .looping
                .text
                .starts_with("Yes. S-03 has gone back for fixes 4 times"),
        "the worst loop must say four rounds: {}",
        update.looping.text
    );
    assert_eq!(view.counts.looping, 1);
    // The prefix fail alone, on its own board: this fails without the prefix fix (F5).
    let prefix_only = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f",
            "items": [ { "id": "S-01", "title": "Sweep", "state": "fixing", "reviews": [
                { "atMs": NOW - 9 * 3_600_000, "verdict": "FAIL, one Medium" },
                { "atMs": NOW - 6 * 3_600_000, "verdict": "FAIL, one Medium" },
                { "atMs": NOW - 3 * 3_600_000, "verdict": "FAIL, one Medium" }
            ] } ]
        })]
    }));
    let prefix_update = one_update(&prefix_only);
    assert_eq!(prefix_update.looping.answer, "yes");
    assert_eq!(prefix_update.looping.task.as_deref(), Some("S-01"));
    // A board whose only reviews are unclear says "Can't tell", never "No.": unknown
    // verdicts prove nothing either way (F7).
    let unclear = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f",
            "items": [ { "id": "S-04", "title": "Never a loop", "state": "fixing", "reviews": [
                { "atMs": NOW - 9 * 3_600_000, "verdict": "cannot verify on the phone" },
                { "atMs": NOW - 6 * 3_600_000, "verdict": "cannot verify on the phone" },
                { "atMs": NOW - 3 * 3_600_000, "verdict": "cannot verify on the phone" }
            ] } ]
        })]
    }));
    let update = one_update(&unclear);
    assert_eq!(update.looping.answer, "cantTell");
}

#[test]
fn a_pinned_thread_with_only_status_json_still_gets_its_board() {
    // B8: a board used to be found only through thread@1's project and stream, so a thread
    // that reports only status.json never got one. The same writer's tasks.json is its board.
    let built = input(json!({
        "pins": [pin("mcp:launch:ba7eba5e", json!("a"))],
        "statuses": [json!({
            "writer": "vm.flash", "writtenAt": "2026-11-08T05:00:00Z",
            "writtenAtMs": NOW - 600_000, "seq": 3, "t3Thread": "mcp:launch:ba7eba5e",
            "summary": "Sweeping", "percent": 40,
            "left": [ { "id": "R-02", "title": "Second pass" } ],
            "done": [ { "id": "R-01", "title": "First pass" } ]
        })],
        "tasks": [json!({
            "writer": "vm.flash", "writtenAtMs": NOW - 300_000, "seq": 7,
            "project": "flash", "stream": "research",
            "items": [
                { "id": "R-01", "title": "First pass", "state": "done" },
                { "id": "R-02", "title": "Second pass", "state": "working" },
                { "id": "R-03", "title": "Write-up", "state": "todo" }
            ]
        })]
    }));
    let update = one_update(&built);
    assert_eq!(update.report_state, "fresh");
    // The board's own counts, not the status estimate and not "No task list.".
    assert_eq!(update.percent.as_ref().unwrap().text, "33%");
    assert_eq!(update.percent.as_ref().unwrap().done, Some(1));
    assert_eq!(update.percent.as_ref().unwrap().of, Some(3));
}

#[test]
fn the_pin_match_tolerates_the_id_forms_reports_carry() {
    // B8: the match was an exact string compare, so a report that spelled the id the way
    // T3's own links and run ids spell it read as "doesn't report its status yet".
    let hex = "320669b2e6cf23a317d2030821cc8a74289073eab144883a2c9b47acdade3c44";
    let plain = format!("mcp:launch:{hex}");
    // Percent-encoded, as run ids spell it: the thread.json matches.
    let encoded = input(json!({
        "pins": [pin(&plain, json!("a"))],
        "threads": [thread(json!({
            "t3Thread": format!("mcp%3Alaunch%3A{hex}"), "doing": "Encoded id."
        }))]
    }));
    let update = one_update(&encoded);
    assert_eq!(update.report_state, "fresh");
    assert_eq!(update.now.as_deref(), Some("Encoded id."));
    // A t3-thread:// link, as the thread panels spell it: the status document matches.
    let linked = input(json!({
        "pins": [pin(&plain, json!("a"))],
        "statuses": [json!({
            "writer": "vm.lead", "writtenAt": "2026-11-08T05:00:00Z",
            "writtenAtMs": NOW - 600_000, "seq": 2,
            "t3Thread": format!("t3-thread://v2/ef60010f-0371-4770-ad52-d8378888411b/{plain}"),
            "summary": "Linked id."
        })]
    }));
    assert_eq!(one_update(&linked).summary.as_deref(), Some("Linked id."));
    // The bare tail, and case, still match; another thread's id never does.
    let bare = input(json!({
        "pins": [pin(&plain, json!("a"))],
        "threads": [thread(json!({ "t3Thread": hex.to_uppercase(), "doing": "Bare id." }))]
    }));
    assert_eq!(one_update(&bare).now.as_deref(), Some("Bare id."));
    let other = input(json!({
        "pins": [pin(&plain, json!("a"))],
        "threads": [thread(json!({ "t3Thread": format!("mcp:launch:{hex}dead"), "doing": "Other." }))]
    }));
    let update = one_update(&other);
    assert_eq!(update.report_state, "none");
    assert_eq!(
        update.report_note.as_deref(),
        Some("This thread doesn't report its status yet.")
    );
}

#[test]
fn a_board_with_no_review_in_the_window_cannot_say_no_about_looping() {
    // D8: "Looping: No." appeared whenever a task list existed, even with no review recorded
    // anywhere. Only a review inside the window - or the thread's own answer - may say no.
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 40,
            "project": "pm7", "stream": "f",
            "items": [
                { "id": "F-01", "title": "First", "state": "todo", "reviews": [] },
                { "id": "F-02", "title": "Second", "state": "working", "reviews": [] }
            ]
        })]
    }));
    let update = one_update(&built);
    assert_eq!(update.looping.answer, "cantTell");
    assert_eq!(update.looping.text, "Can't tell.");
    // One review inside the window, and the board may answer.
    let with_review = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "pm7", "stream": "f" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 41,
            "project": "pm7", "stream": "f",
            "items": [ { "id": "F-01", "title": "First", "state": "review",
                "reviews": [ { "atMs": NOW - 3_600_000, "verdict": "pass" } ] } ]
        })]
    }));
    assert_eq!(one_update(&with_review).looping.answer, "no");
}

#[test]
fn a_thread_with_no_task_list_sends_nulls_not_invented_all_clears() {
    // D8: with no task list the update carried "None." / "No task list." / empty lists, which
    // the page drew as "Nothing blocked" and "0 of 0 tasks". Null now, and the page says
    // "No task lists yet"; a real blocker still arrives with no board at all.
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "doing": "Sweeping.", "state": "working" }))]
    }));
    let update = one_update(&built);
    assert_eq!(update.percent, None);
    assert_eq!(update.percent_note, None);
    assert_eq!(update.blocked, None);
    assert_eq!(update.left, None);
    assert_eq!(update.done, None);
    // A blocker named by the thread itself still shows without any board.
    let blocked = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread": "t1", "state": "blocked", "doing": "Waiting.",
            "blockedOn": { "kind": "owner", "what": "Approve the plan", "sinceMs": null }
        }))]
    }));
    let update = one_update(&blocked);
    assert_eq!(
        update.blocked.as_ref().unwrap().text,
        "Blocked: Approve the plan (waiting on owner)."
    );
    assert!(!update.blocked.as_ref().unwrap().waiting_on_you);
}

#[test]
fn one_unknown_task_state_only_marks_its_row() {
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "project", "stream": "work" }))],
        "tasks": [{ "writer": "vm.pm7-build", "writtenAtMs": NOW, "seq": 1, "project": "project", "stream": "work",
            "items": [{ "id": "good", "title": "Good", "state": "done" }, { "id": "bad", "title": "Bad", "state": "future-state" }] }]
    }));
    let update = one_update(&built);
    assert_eq!(update.done.unwrap().len(), 1);
    assert_eq!(
        update.left.unwrap()[0].title,
        "Bad (state not recognised: future-state)"
    );
    assert!(update.unreadable_note.is_none());
    assert!(update.refusal.is_none());
}

#[test]
fn v2_fields_reach_the_view_without_changing_existing_rendered_fields() {
    let stages = json!([{ "label": "Build", "state": "done" }, { "label": "Land", "state": "next" }]);
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "title": "New title", "now": "New now", "next": "Land", "stages": stages }))]
    }));
    let update = serde_json::to_value(one_update(&built)).unwrap();
    assert_eq!(update["reported"]["stages"], stages);
    assert_eq!(update["reported"]["next"], "Land");
    assert_eq!(update["reported"]["state"], "working");
    assert_eq!(update["reported"]["writer"], "vm.pm7-build");
    assert_eq!(update["title"], "Thread t1");
}

#[test]
fn thread_only_progress_reaches_reported() {
    let progress = json!({ "done": 2, "total": 5, "unit": "items" });
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "progress": progress }))]
    }));
    let update = serde_json::to_value(one_update(&built)).unwrap();
    assert_eq!(update["reported"]["progress"], progress);
}

// ---- 2026-11-13: what the Status page lost (status-reporting FINDINGS.md) ----------------------
// These read the serialized update, as the page does, so they also run against a composer that
// lacks the fields (and fail there by assertion, not by a compile error).

fn as_json(update: &PinnedUpdate) -> Value {
    serde_json::to_value(update).unwrap()
}

/// The shape of a real settings-managers report (2026-11-11): one owner wait written by
/// `--waiting-on-you` to both the thread and its status, and a board whose items wait on the
/// owner, on a machine, on a review and on an agent.
fn settings_shaped() -> ComposeInput {
    let wait = "Open the preview and answer card SM-0 and the design questions SM-1 to SM-8";
    input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "writer": "vm.settings-lead", "t3Thread": "t1", "name": "settings-lead",
            "project": "puppet-master", "stream": "SETTINGS-MANAGERS",
            "state": "blocked", "ttlSeconds": null, "writtenAtMs": NOW - 120_000,
            "doing": "The review said READY; the press test is paused until the browsers are free.",
            "blockedOn": { "kind": "owner", "what": wait, "since": "2026-11-07T16:54:51Z", "sinceMs": NOW - 45_000_000 }
        }))],
        "tasks": [json!({
            "writer": "vm.settings-lead", "writtenAtMs": NOW - 130_000, "seq": 9,
            "project": "puppet-master", "projectLabel": "Puppet Master",
            "stream": "SETTINGS-MANAGERS", "streamLabel": "Settings managers",
            "items": [
                { "id": "SWEEP", "title": "Press test", "state": "blocked",
                  "blockedOn": { "kind": "resource", "what": "Browsers on the VM and Nas1 are reserved for stream F's landing.",
                                 "since": "2026-11-07T18:21:07Z", "sinceMs": NOW - 40_000_000 } },
                { "id": "WORK-LANES", "title": "Work lanes", "state": "blocked",
                  "blockedOn": { "kind": "owner", "what": "Answers to the work-lanes cards WL1 to WL5." } },
                { "id": "PAGE-FRAME", "title": "Page frame", "state": "review",
                  "blockedOn": { "kind": "review", "what": "Second reviewer pass on the page frame." } },
                { "id": "GLM-FIXES", "title": "GLM fixes", "state": "working",
                  "blockedOn": { "kind": "agent", "what": "The fix worker's rebuild.", "short": "Rebuild" } },
                { "id": "SHARE", "title": "Share", "state": "done" }
            ]
        })],
        "statuses": [json!({
            "writer": "vm.settings-lead", "writtenAt": "2026-11-06T18:33:20Z",
            "writtenAtMs": NOW - 35 * 3_600_000, "seq": 93, "t3Thread": "t1",
            "summary": "The review said READY; the press test is paused until the browsers are free.",
            "percent": 95, "done": [], "left": [],
            "blockers": [ { "text": wait, "waitingOn": "owner" } ],
            "looping": { "state": "no", "text": null }
        })]
    }))
}

#[test]
fn waits_on_others_are_kept_beside_an_owner_wait_and_the_owner_wait_shows_once() {
    let update = one_update(&settings_shaped());
    let blocked = update.blocked.as_ref().unwrap();
    assert!(!blocked.waiting_on_you);
    // The legacy wait the thread and its status both carry is said once, in the sentence too.
    assert_eq!(blocked.text.matches("answer card SM-0").count(), 1, "{}", blocked.text);
    assert!(blocked.text.contains("Browsers on the VM and Nas1"), "{}", blocked.text);
    let waits = as_json(&update)["waits"].clone();
    let rows: Vec<(String, String, Option<String>)> = waits
        .as_array()
        .expect("structured waits")
        .iter()
        .map(|w| {
            (
                w["on"].as_str().unwrap().to_string(),
                w["from"].as_str().unwrap().to_string(),
                w["task"].as_str().map(str::to_string),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("owner".to_string(), "thread".to_string(), None),
            ("resource".into(), "tasks".into(), Some("SWEEP".into())),
            ("owner".into(), "tasks".into(), Some("WORK-LANES".into())),
            ("review".into(), "tasks".into(), Some("PAGE-FRAME".into())),
            ("agent".into(), "tasks".into(), Some("GLM-FIXES".into())),
        ]
    );
    assert_eq!(waits[1]["since"], "2026-11-07T18:21:07Z");
    assert_eq!(waits[4]["short"], "Rebuild");
}

#[test]
fn an_old_human_update_keeps_its_own_age_beside_a_recent_heartbeat() {
    let update = one_update(&settings_shaped());
    let out = as_json(&update);
    // The newest clock alone says 2 minutes: that is the heartbeat, not the summary.
    assert_eq!(update.updated.as_ref().unwrap().age_seconds, 120);
    assert_eq!(out["statusUpdated"]["ageSeconds"], 35 * 3600);
    assert_eq!(out["statusUpdated"]["at"], "2026-11-06T18:33:20Z");
    assert_eq!(out["heartbeat"]["ageSeconds"], 120);
    assert_eq!(out["heartbeat"]["text"], "Active 2 min ago");
}

/// Two threads under one stream: the stream lead keeps the board, the other reports the same
/// project and stream, and the board's item has failed four reviews in a row.
fn shared_stream() -> ComposeInput {
    let fails: Vec<Value> = (1..=4)
        .map(|n| json!({ "atMs": NOW - n * 3_600_000, "verdict": "fail" }))
        .collect();
    input(json!({
        "pins": [pin("lead", json!("a")), pin("split", json!("b"))],
        "threads": [
            thread(json!({ "writer": "vm.projects-lead", "t3Thread": "lead", "project": "puppet-master", "stream": "P" })),
            thread(json!({ "writer": "vm.split-worker", "t3Thread": "split", "project": "puppet-master", "stream": "P" }))
        ],
        "tasks": [json!({
            "writer": "vm.projects-lead", "writtenAtMs": NOW - 100_000, "seq": 4,
            "project": "puppet-master", "stream": "P", "streamLabel": "Projects",
            "items": [ { "id": "P-BATCH2", "title": "Batch 2", "state": "fixing", "reviews": fails } ]
        })],
        "statuses": [json!({
            "writer": "vm.split-worker", "writtenAt": "2026-11-08T05:30:00Z", "writtenAtMs": NOW - 200_000,
            "seq": 2, "t3Thread": "split", "summary": "Splitting the v3 files.", "percent": 40,
            "looping": { "state": "no", "text": null }
        })]
    }))
}

#[test]
fn a_shared_stream_board_is_labelled_with_its_owner_and_stream() {
    let view = compose(&shared_stream());
    // One loop on one board: counted once, however many pins report its stream (review 1, M1).
    assert_eq!(view.head, "2 pinned in T3 · 1 looping");
    assert_eq!(view.counts.looping, 1);
    let lead = as_json(&view.updates[0]);
    let split = as_json(&view.updates[1]);
    assert_eq!(lead["board"]["writer"], "vm.projects-lead");
    assert_eq!(lead["board"]["shared"], false);
    assert_eq!(
        view.updates[0].looping.text,
        "Yes. P-BATCH2 has gone back for fixes 4 times without a passing review."
    );
    assert_eq!(split["board"]["writer"], "vm.projects-lead");
    assert_eq!(split["board"]["stream"], "P");
    assert_eq!(split["board"]["shared"], true);
    assert_eq!(
        view.updates[1].looping.text,
        "Yes. On the shared Projects board kept by vm.projects-lead, P-BATCH2 has gone back for fixes 4 times \
         without a passing review. This thread's own report says it is not looping."
    );
}

#[test]
fn two_tasks_blocked_on_the_same_words_are_two_waits() {
    // Agents copy blocker words across items: each task's wait must still show (review 1, M2).
    let words = "Browsers on the VM and Nas1 are reserved.";
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "t3Thread": "t1", "project": "puppet-master", "stream": "S" }))],
        "tasks": [json!({
            "writer": "vm.pm7-build", "writtenAtMs": NOW - 100_000, "seq": 3,
            "project": "puppet-master", "stream": "S",
            "items": [
                { "id": "SWEEP", "title": "Sweep", "state": "blocked", "blockedOn": { "kind": "resource", "what": words } },
                { "id": "PRESS", "title": "Press test", "state": "blocked", "blockedOn": { "kind": "resource", "what": words } }
            ]
        })],
        "statuses": [json!({
            "writer": "vm.pm7-build", "writtenAt": "2026-11-08T05:30:00Z", "writtenAtMs": NOW - 200_000,
            "seq": 2, "t3Thread": "t1", "summary": "Waiting for browsers.",
            "blockers": [ { "text": words, "waitingOn": "resource" } ]
        })]
    }));
    let waits = as_json(&one_update(&built))["waits"].clone();
    let tasks: Vec<Option<&str>> = waits.as_array().unwrap().iter().map(|w| w["task"].as_str()).collect();
    // The status's copy names no task, so it fills the first; the second task keeps its own row.
    assert_eq!(tasks, [Some("SWEEP"), Some("PRESS")]);
}

#[test]
fn a_board_kept_by_the_same_pins_other_writer_is_its_own() {
    // One thread reporting under its hashed writer (thread.json) and its named writer (status and
    // board): the board is this pin's own, not a shared one (review 1, L5).
    let built = input(json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({ "writer": "vm.t3-22f204f1", "t3Thread": "t1", "project": "puppet-master", "stream": "PERF" }))],
        "tasks": [json!({
            "writer": "vm.pm7-perf", "writtenAtMs": NOW - 100_000, "seq": 3,
            "project": "puppet-master", "stream": "PERF", "items": [ { "id": "P-1", "title": "Idle drift", "state": "working" } ]
        })],
        "statuses": [json!({
            "writer": "vm.pm7-perf", "writtenAt": "2026-11-08T05:30:00Z", "writtenAtMs": NOW - 300_000,
            "seq": 2, "t3Thread": "t1", "summary": "Measuring idle drift."
        })]
    }));
    let board = as_json(&one_update(&built))["board"].clone();
    assert_eq!(board["writer"], "vm.pm7-perf");
    assert_eq!(board["shared"], false);
}

#[test]
fn contract_v3_legacy_rows_determine_work_and_supply_their_lines() {
    let why = "The second integration pass is running on three machines before the batch can land. The candidate is available for review.";
    let mut fixture = json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({"t3Thread": "t1", "state": "idle"}))],
        "tasks": [{
            "writer": "vm.pm7-build", "writtenAtMs": NOW, "seq": 1,
            "project": "pm7", "stream": "f",
            "items": [
                {"id":"a","title":"Batch","state":"landing","why":why},
                {"id":"b","title":"Review","state":"fixing","note":"Checking the last browser run.","why":"Old reason"},
                {"id":"c","title":"Another batch","state":"ready"},
                {"id":"d","title":"Later","state":"queued"},
                {"id":"e","title":"Replaced","state":"superseded"},
                {"id":"f","title":"Previous batch","state":"landed"},
                {"id":"g","title":"Dependencies","state":"waiting","blockedOn":{"kind":"owner","what":"Other agents must answer"}}
            ]
        }]
    });
    let update = as_json(&one_update(&input(fixture.clone())));
    assert_eq!(update["displayState"], "working");
    assert_eq!(update["blocked"]["waitingOnYou"], false);
    assert_eq!(
        update["thinReport"],
        "Thin report: no next step, no times, 3 rows with no line."
    );
    let rows = update["left"].as_array().unwrap();
    let row = |id| rows.iter().find(|r| r["id"] == id).unwrap();
    assert_eq!(row("a")["state"], "working");
    assert_eq!(
        row("a")["note"],
        "The second integration pass is running on three machines before the batch can land. The candidate is…"
    );
    assert_eq!(row("b")["state"], "review");
    assert_eq!(row("b")["note"], "Checking the last browser run.");
    assert_eq!(row("c")["state"], "working");
    assert_eq!(row("d")["state"], "todo");
    assert_eq!(row("g")["state"], "waiting");
    assert_eq!(update["done"][0]["state"], "done");
    assert_eq!(rows.len(), 5);
    fixture["tasks"][0]["items"] = json!([row("g")]);
    for state in ["idle", "working"] {
        fixture["threads"][0]["state"] = json!(state);
        assert_eq!(as_json(&one_update(&input(fixture.clone())))["displayState"], "waiting");
    }
}

#[test]
fn contract_v3_uses_card_titles_and_reads_dates_as_eastern_time() {
    let mut fixture = json!({
        "utcOffsetMinutes": 330,
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({"t3Thread":"t1", "state":"working"}))],
        "statuses": [{
            "writer":"vm.pm7-build", "seq":1,"t3Thread":"t1","writtenAt":"2026-11-08T05:30:00Z",
            "writtenAtMs":NOW-200_000,"summary":"Running tests.", "next":"Send the result",
            "goal":"Finish the integration check","nextBy":"2026-11-09T14:30:00Z",
            "saidAt":"2026-11-08T04:00:00Z","more":"Each machine uses the same fixtures."
        }],
        "openCards": [{"writer":"vm.pm7-build","id":"card-1","seq":1,"title":"Which result should land first?"}],
        "tasks": [{
            "writer":"vm.pm7-build", "writtenAtMs":NOW, "seq":1,"project":"pm7","stream":"f",
            "items":[
                {"id":"a","title":"Run the check","state":"working","note":"The last check is running.",
                 "due":"2026-11-08T23:30:00Z","dueWas":"2026-11-08T23:00:00Z",
                 "blockedOn":{"kind":"agent","who":"Browser tools","what":"The final browser slot"}},
                {"id":"b","title":"Send results","state":"todo","dueDay":"2026-11-09"},
                {"id":"c","title":"Draft note","state":"todo","dueNote":"after:the checks pass"},
                {"id":"d","title":"Publish note","state":"todo","dueNote":"unknown:waiting for a slot"},
                {"id":"e","title":"Finish build","state":"done","doneAt":"2026-11-08T05:15:00Z","outcome":"The build passed on Nas1."}
            ]
        }]
    });
    let update = as_json(&one_update(&input(fixture.clone())));
    assert_eq!(update["displayState"], "needsYou");
    assert_eq!(update["cardTitle"], "Which result should land first?");
    assert_eq!(update["nextTime"]["text"], "Mon 9:30 AM");
    assert_eq!(update["statusUpdated"]["clock"], "Sat 11:00 PM");
    assert_eq!(update["heartbeat"]["at"], "2026-11-08T05:30:00Z");
    assert_eq!(update["reported"]["goal"], "Finish the integration check");
    assert_eq!(update["reported"]["more"], "Each machine uses the same fixtures.");
    assert_eq!(update["left"][0]["time"]["text"], "6:30 PM, was 6:00 PM");
    assert_eq!(update["left"][1]["time"]["text"], "by Mon");
    assert_eq!(update["left"][2]["time"]["text"], "the checks pass");
    assert_eq!(update["left"][3]["time"]["text"], "no time: waiting for a slot");
    assert_eq!(update["waits"][0]["who"], "Browser tools");
    assert_eq!(update["done"][0]["outcome"], "The build passed on Nas1.");
    assert_eq!(update["done"][0]["time"]["text"], "12:15 AM");
    fixture["openCards"] = json!([]);
    let update = as_json(&one_update(&input(fixture)));
    assert_eq!(update["displayState"], "working");
    assert_eq!(update["blocked"]["waitingOnYou"], false);
}

#[test]
fn agent_report_19_notes_deadlines_waits_and_open_task_cards() {
    let mut fixture = json!({
        "pins": [pin("t1", json!("a"))],
        "threads": [thread(json!({
            "t3Thread":"t1", "state":"waiting", "next":"Start the final check",
            "nextBy":"2026-11-10T04:59:59Z",
            "blockedOn":{"kind":"agent","who":"Browser tools","what":"a free browser slot","until":"2026-11-09T15:30:00Z"}
        }))],
        "statuses":[{
            "writer":"vm.pm7-build","seq":1,"t3Thread":"t1","writtenAt":"2026-11-08T05:30:00Z",
            "writtenAtMs":NOW-200_000,"summary":"The browser checks wait for a second machine.",
            "blockers":[{"text":"Browser tools: a free browser slot","waitingOn":"agent","who":"Browser tools","until":"2026-11-09T15:30:00Z"}]
        }],
        "tasks": [{
            "writer":"vm.pm7-build","writtenAtMs":NOW,"seq":1,"project":"pm7","stream":"f",
            "items":[{"id":"a","title":"Run the check","state":"working","note":"The last check is running.",
                "dueNote":"the machine has no reservation yet","needsYou":"vm.pm7-build--Q1",
                "blockedOn":{"kind":"agent","who":"Browser tools","what":"a free browser slot"}}]
        }],
        "openCards":[{"id":"vm.pm7-build--Q1","writer":"vm.pm7-build","seq":1,"title":"Which check should run first?"}]
    });
    let update = as_json(&one_update(&input(fixture.clone())));
    assert_eq!(update["nextTime"]["text"], "by Mon");
    let waits = update["waits"].as_array().unwrap();
    assert_eq!(waits.len(), 2);
    assert!(waits[0].get("task").is_none());
    assert_eq!(waits[1]["task"], "a");
    assert_eq!(update["waits"][0]["untilTime"]["text"], "until Mon 10:30 AM");
    assert_eq!(
        update["left"][0]["time"]["text"],
        "no time: the machine has no reservation yet"
    );
    assert_eq!(update["left"][0]["needsYou"], "Which check should run first?");
    fixture["openCards"][0]["writer"] = json!("vm.another");
    fixture["threads"][0]["nextBy"] = Value::Null;
    fixture["threads"][0]["nextByNote"] = json!("the machine has no reservation yet");
    let update = as_json(&one_update(&input(fixture)));
    assert_eq!(
        update["nextTime"]["text"],
        "no time: the machine has no reservation yet"
    );
    assert!(update["left"][0].get("needsYou").is_none());
    assert_eq!(update["blocked"]["waitingOnYou"], false);
}
