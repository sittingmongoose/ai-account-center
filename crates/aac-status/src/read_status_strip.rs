use super::*;
fn listed(names: &[String]) -> String {
    let mut out = names.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > 4 {
        out.push_str(&format!(" and {} more", names.len() - 4));
    }
    out
}
fn one(n: usize, singular: &str, many: &str) -> String {
    if n == 1 { singular.into() } else { many.into() }
}
fn owner(update: &V) -> String {
    let b = &update["board"];
    if b["shared"] == true {
        format!(
            "the {} board kept by {}",
            b["streamLabel"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(s(&b["stream"])),
            s(&b["writer"])
        )
    } else {
        s(&update["title"]).into()
    }
}
pub(super) fn login_attention_item(attention: &V) -> Option<V> {
    if attention["unavailable"] == true {
        return Some(json!({
            "key": "login-attention",
            "value": "?",
            "label": "login warnings unknown",
            "short": "logins",
            "tone": "warn",
            "detail": "The login list could not be read safely, so login warnings are not known. Open Logins in Accounts & Settings.",
        }));
    }
    let ending_soon = attention["endingSoon"].as_u64()?;
    let unapplied = attention["unapplied"].as_u64()?;
    let ended = attention["ended"].as_u64().unwrap_or(0);
    let warnings = ending_soon.checked_add(unapplied)?.checked_add(ended)?;
    if warnings == 0 {
        return None;
    }
    let mut detail = String::new();
    if ended == 1 {
        detail.push_str("1 static login has ended and is still on a computer. ");
    } else if ended > 1 {
        detail.push_str(&format!(
            "{ended} static logins have ended and are still on computers. "
        ));
    }
    if ending_soon == 1 {
        detail.push_str("1 static login ends within 30 days. ");
    } else if ending_soon > 1 {
        detail.push_str(&format!("{ending_soon} static logins end within 30 days. "));
    }
    if unapplied == 1 {
        detail.push_str("1 computer holds a delivered Claude token that no profile uses. ");
    } else if unapplied > 1 {
        detail.push_str(&format!(
            "{unapplied} delivered Claude token copies are unused by any profile on their computers. "
        ));
    }
    detail.push_str("Open Logins in Accounts & Settings.");
    Some(json!({
        "key": "login-attention",
        "value": warnings.to_string(),
        "label": if warnings == 1 { "login warning" } else { "login warnings" },
        "short": "logins",
        "tone": "warn",
        "detail": detail,
    }))
}

pub(super) fn compose(view: &V) -> Option<V> {
    let counts = &view["headline"]["counts"];
    let n = counts["questions"].as_u64()? as usize;
    let decisions = counts["decisions"].as_u64()? as usize;
    let sources = view["sources"].as_array()?;
    let reports = sources.iter().find(|s| s["id"] == "agent-reports")?;
    let unread = source_is_unread(reports);
    let mut items = vec![if n == 0 && unread {
        json!({"key":"questions","section":"questions","value":"–","label":"questions for you","short":"questions","tone":"quiet","detail":format!("Questions for you are unknown: {}",sentence(s(&reports["detail"])))})
    } else {
        json!({"key":"questions","section":"questions","value":n.to_string(),"label":one(n,"question for you","questions for you"),"short":one(n,"question","questions"),"tone":if n>0{"warn"}else{"quiet"},"detail":if n>0{format!("{n} {} for you.",one(n,"question","questions"))}else{"No questions for you.".into()}})
    }];
    if decisions > 0 {
        items.push(json!({"key":"decisions","value":decisions.to_string(),"label":one(decisions,"decision to look at","decisions to look at"),"short":one(decisions,"decision","decisions"),"tone":"warn","section":"questions","detail":format!("{decisions} {} to look at.",one(decisions,"decision","decisions"))}));
    }
    items.extend(login_attention_item(&view["loginAttention"]));
    let mut loops: Vec<V> = Vec::new();
    let mut loop_keys = Vec::new();
    let mut waiting = Vec::new();
    let pinned = &view["pinned"];
    if let Some(updates) = pinned["updates"].as_array() {
        for (index, u) in updates.iter().enumerate() {
            if u["blocked"]["waitingOnYou"] == true {
                waiting.push(u.clone());
            }
            if u["looping"]["answer"] != "yes" {
                continue;
            }
            let key = if u["board"].is_object() && !s(&u["looping"]["task"]).is_empty() {
                format!("board\n{}\n{}", s(&u["board"]["writer"]), s(&u["looping"]["task"]))
            } else {
                format!("pin\n{index}")
            };
            if let Some(at) = loop_keys.iter().position(|k| k == &key) {
                if loops[at]["board"]["shared"] == true && u["board"]["shared"] != true {
                    loops[at] = u.clone();
                }
            } else {
                loop_keys.push(key);
                loops.push(u.clone());
            }
        }
    } else {
        let why = if pinned.is_null() {
            "this server doesn't send them yet"
        } else {
            s(&pinned["unavailable"])
        };
        items.push(json!({"key":"pinned","value":"–","label":"pinned threads","short":"pinned","tone":"quiet","section":"pinned","detail":format!("Pinned threads are unavailable: {}",sentence(why))}));
    }
    if !loops.is_empty() {
        let n = loops.len();
        let names = loops
            .iter()
            .map(|u| {
                if !s(&u["looping"]["task"]).is_empty() {
                    format!("{} (task {})", owner(u), s(&u["looping"]["task"]))
                } else {
                    owner(u)
                }
            })
            .collect::<Vec<_>>();
        let board_only = loops.iter().any(|u| s(&u["looping"]["task"]).trim().is_empty());
        let sentence = if board_only {
            format!("{n} {} on pinned threads: {}.", one(n, "loop", "loops"), listed(&names))
        } else {
            format!(
                "{n} pinned {} looping: {}.",
                one(n, "thread is", "threads are"),
                listed(&names)
            )
        };
        items.push(json!({"key":"looping","value":n.to_string(),"label":one(n,"thread looping","threads looping"),"short":"looping","tone":"bad","section":"pinned","detail":sentence}));
    }
    if !waiting.is_empty() {
        let n = waiting.len();
        items.push(json!({"key":"waiting","value":n.to_string(),"label":"waiting on you","short":one(n,"waits on you","wait on you"),"tone":"warn","section":"pinned","detail":format!("{n} pinned {} on you: {}.",one(n,"thread waits","threads wait"),listed(&waiting.iter().map(|u|s(&u["title"]).to_owned()).collect::<Vec<_>>()))}));
    }
    let blocked = counts["blockedItems"].as_u64()? as usize;
    if blocked > 0 {
        let mut names = Vec::new();
        for p in view["projects"].as_array()? {
            for st in p["streams"].as_array()?.iter().filter(|st| st["stale"] != true) {
                for item in st["items"].as_array()? {
                    if item["state"] == "blocked" {
                        names.push(
                            format!("{} {}", s(&item["id"]), s(&item["title"]))
                                .trim_matches(js_whitespace)
                                .to_owned(),
                        );
                    }
                }
            }
        }
        items.push(json!({"key":"blocked","value":blocked.to_string(),"label":"blocked","short":"blocked","tone":"warn","section":null,"detail":if !names.is_empty(){format!("Blocked: {}.",listed(&names))}else{format!("{blocked} {} blocked.",one(blocked,"item is","items are"))}}));
    }
    let over = if sources.iter().any(|s| s["id"] == "quota-watch" && s["state"] == "ok") {
        view["spend"]["overLimitBudgets"].as_u64()? as usize
    } else {
        0
    };
    if over > 0 {
        items.push(json!({"key":"budgets","value":over.to_string(),"label":"over budget (estimate)","short":"over budget","tone":"bad","section":"spend","detail":format!("{over} {} at or over {} limit (estimate).",one(over,"budget is","budgets are"),one(over,"its","their"))}));
    }
    let mut total = empty_counts();
    for p in view["projects"].as_array()? {
        add_counts(&mut total, &p["counts"])?;
    }
    let stale = crate::http_views::stale_counts(view["projects"].as_array()?);
    for key in std::iter::once("total").chain(STATES) {
        total[key] = json!(total[key].as_u64()?.saturating_sub(stale[key].as_u64().unwrap_or(0)));
    }
    let done = completion(&total)?;
    if done.is_object() {
        let n = done["done"].as_u64()?;
        let of = done["of"].as_u64()?;
        items.push(json!({"key":"done","value":format!("{n}/{of}"),"label":"items done","short":"done","tone":null,"section":null,"detail":format!("{n} of {of} items landed or done (dropped items are not counted).") }));
    }
    let behind: Vec<_> = sources.iter().filter(|s| super::source_is_behind(s)).collect();
    if !behind.is_empty() {
        let n = behind.len();
        let parts = behind
            .iter()
            .map(|s| {
                format!(
                    "{}: {}",
                    super::s(&s["label"]),
                    trim_period(super::s(&s["detail"]).trim_matches(js_whitespace))
                )
            })
            .collect::<Vec<_>>();
        items.push(json!({"key":"sources","value":n.to_string(),"label":one(n,"source not current","sources not current"),"short":"not current","tone":"warn","section":null,"detail":format!("Not current: {}.",parts.join("; "))}));
    }
    let mut worst: Option<&V> = None;
    for u in &loops {
        if worst.is_none_or(|w| {
            number(&u["looping"]["rounds"]).unwrap_or(0.0) > number(&w["looping"]["rounds"]).unwrap_or(0.0)
        }) {
            worst = Some(u);
        }
    }
    let worst = if let Some(u) = worst {
        json!({"state":"looping","word":"Looping","tone":"bad","threadId":u["id"],"title":owner(u),"task":u["looping"]["task"],"detail":sentence(u["looping"]["text"].as_str().filter(|s|!s.is_empty()).unwrap_or("Looping."))})
    } else if let Some(u) = waiting.first() {
        json!({"state":"waiting","word":"Waiting on you","tone":"warn","threadId":u["id"],"title":u["title"],"task":null,"detail":sentence(u["blocked"]["text"].as_str().filter(|s|!s.is_empty()).unwrap_or("Waiting on you."))})
    } else {
        V::Null
    };
    Some(json!({"items":items,"worst":worst}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_attention_is_in_the_status_strip_with_both_reasons() {
        let mut view = view();
        view["loginAttention"] = json!({"endingSoon": 2, "unapplied": 1});
        let strip = compose(&view).expect("Status strip");
        let warning = item(&strip, "login-attention").expect("login attention");
        assert_eq!(warning["value"], "3");
        assert_eq!(warning["tone"], "warn");
        let detail = warning["detail"].as_str().expect("warning detail");
        assert!(detail.contains("2 static logins end within 30 days."));
        assert!(detail.contains("1 computer holds a delivered Claude token that no profile uses."));
        view["loginAttention"] = json!({"endingSoon": 0, "unapplied": 0});
        let strip = compose(&view).expect("quiet Status strip");
        assert!(item(&strip, "login-attention").is_none());
    }

    fn counts(total: u64, blocked: u64, landed: u64, done: u64, todo: u64, working: u64) -> V {
        json!({
            "total": total, "todo": todo, "working": working, "review": 0, "fixing": 0,
            "blocked": blocked, "ready": 0, "landed": landed, "done": done, "dropped": 0
        })
    }

    fn body() -> V {
        json!({
            "version": 1,
            "headline": {"strip": null},
            "sources": [{"id": "agent-reports", "state": "ok", "label": "Agent reports", "detail": "Read 1:00 PM."}],
            "cards": {"open": []},
            "threads": {"rows": []},
            "machines": {"rows": []},
            "usage": {"warnings": []},
            "pinned": {"updates": []},
            "spend": {"overLimitBudgets": 0},
            "projects": [{
                "counts": counts(10, 3, 4, 1, 1, 1),
                "streams": [
                    {
                        "id": "fresh", "label": "Fresh", "stale": false,
                        "counts": counts(6, 0, 3, 1, 1, 1),
                        "items": [{"id": "a1", "title": "A fresh item", "state": "todo"}]
                    },
                    {
                        "id": "stale", "label": "Stale", "stale": true,
                        "counts": counts(4, 3, 1, 0, 0, 0),
                        "items": [
                            {"id": "b1", "title": "Blocked in a stale stream", "state": "blocked"},
                            {"id": "b2", "title": "Blocked in a stale stream", "state": "blocked"},
                            {"id": "b3", "title": "Blocked in a stale stream", "state": "blocked"}
                        ]
                    }
                ]
            }]
        })
    }

    fn view() -> V {
        crate::http_views::status_owned(body()).expect("the headline composes")
    }

    fn item<'a>(strip: &'a V, key: &str) -> Option<&'a V> {
        strip["items"].as_array()?.iter().find(|item| item["key"] == key)
    }

    fn runs(view: &V) -> String {
        view["headline"]["runs"]
            .as_array()
            .map(|runs| runs.iter().map(|run| s(&run["text"])).collect())
            .unwrap_or_default()
    }

    #[test]
    fn a_stale_stream_stays_listed_and_out_of_the_headline_counts() {
        let view = view();
        let streams = view["projects"][0]["streams"]
            .as_array()
            .expect("the project keeps its streams");
        let stale = streams
            .iter()
            .find(|st| st["id"] == "stale")
            .expect("the stale stream stays listed");
        assert_eq!(stale["stale"], true, "the stale stream keeps its chip");
        assert_eq!(stale["label"], "Stale", "and its own label");
        assert_eq!(stale["counts"]["blocked"], 3, "and its last-known numbers");
        assert_eq!(
            view["headline"]["counts"]["blockedItems"], 0,
            "but no headline count says them"
        );
        let text = runs(&view);
        assert!(
            text.contains("4 of 6 items landed"),
            "the completion leaves the stale items out: {text:?}"
        );
        assert!(
            !text.contains("3 blocked"),
            "no headline sentence count says them: {text:?}"
        );
        let strip = compose(&view).expect("the strip composes");
        assert!(
            item(&strip, "blocked").is_none(),
            "the stale stream's blocked items are not headline news: {:?}",
            item(&strip, "blocked")
        );
        let done = item(&strip, "done").expect("the done item");
        assert_eq!(done["value"], "4/6", "the stale stream's four items leave the total");
    }

    #[test]
    fn a_board_only_stale_stream_keeps_the_view() {
        let mut body = body();
        body["projects"][0]["counts"] = counts(6, 0, 3, 1, 1, 1);
        body["projects"][0]["streams"][1] = json!({
            "id": "stale", "label": "Stale", "stale": true, "source": "board-only",
            "counts": null, "completion": null, "items": []
        });
        let view =
            crate::http_views::status_owned(body).expect("a board-only stale stream does not take the headline away");
        let strip = compose(&view).expect("nor the strip: a stream with no counts has nothing to subtract");
        assert_eq!(strip["items"][0]["key"], "questions");
        assert_eq!(item(&strip, "done").expect("the done item")["value"], "4/6");
    }

    #[test]
    fn a_looping_board_is_a_loop_on_pinned_threads() {
        let mut body = body();
        body["pinned"]["updates"] = json!([{
            "id": "t9", "title": "Projects lead",
            "looping": {"answer": "yes", "task": "", "text": "Paging."},
            "board": {"writer": "vm.projects-lead", "shared": true, "streamLabel": "Projects"},
            "blocked": {"waitingOnYou": false, "text": "None."}
        }]);
        let view = crate::http_views::status_owned(body).expect("the headline composes");
        let text = runs(&view);
        assert!(
            text.contains("1 loop on pinned threads (the Projects board kept by vm.projects-lead)"),
            "{text:?}"
        );
        let strip = compose(&view).expect("the strip composes");
        let looping = item(&strip, "looping").expect("the looping item");
        assert_eq!(
            looping["detail"],
            "1 loop on pinned threads: the Projects board kept by vm.projects-lead."
        );

        let mut body = body_with_looping_task();
        body["pinned"]["updates"][0]["title"] = json!("A thread");
        let view = crate::http_views::status_owned(body).expect("the headline composes");
        let text = runs(&view);
        assert!(
            text.contains("1 pinned thread is looping (A thread, task F-07)"),
            "{text:?}"
        );
        let strip = compose(&view).expect("the strip composes");
        assert_eq!(
            item(&strip, "looping").expect("the looping item")["detail"],
            "1 pinned thread is looping: A thread (task F-07)."
        );
    }

    fn body_with_looping_task() -> V {
        let mut body = body();
        body["pinned"]["updates"] = json!([{
            "id": "t9", "title": "Thread t9",
            "looping": {"answer": "yes", "task": "F-07", "text": "Paging."},
            "board": {"writer": "vm.pm7-build", "shared": false},
            "blocked": {"waitingOnYou": false, "text": "None."}
        }]);
        body
    }

    #[test]
    fn unread_reports_leave_the_questions_unknown_in_the_headline_and_the_strip() {
        let mut unread = body();
        unread["sources"][0]["detail"] = json!("Waiting for the first scan.");
        for state in ["missing", "error"] {
            unread["sources"][0]["state"] = json!(state);
            let view = crate::http_views::status_owned(unread.clone()).expect("the headline composes");
            assert!(
                runs(&view).starts_with("Questions for you are unknown"),
                "{}",
                runs(&view)
            );
            let strip = compose(&view).expect("the strip composes");
            assert_eq!(
                item(&strip, "questions").expect("questions")["detail"],
                "Questions for you are unknown: Waiting for the first scan."
            );
        }
        assert!(runs(&view()).starts_with("No questions for you"));
    }

    #[test]
    fn an_all_fresh_view_counts_every_stream() {
        let mut body = body();
        body["projects"][0]["streams"][1]["stale"] = json!(false);
        let view = crate::http_views::status_owned(body).expect("the headline composes");
        assert_eq!(view["headline"]["counts"]["blockedItems"], 3);
        let strip = compose(&view).expect("the strip composes");
        let blocked = item(&strip, "blocked").expect("the blocked item is there");
        assert_eq!(blocked["value"], "3");
        assert!(
            blocked["detail"].as_str().unwrap_or_default().contains("b1"),
            "the three blocked items are named: {:?}",
            blocked["detail"]
        );
        assert_eq!(item(&strip, "done").expect("done")["value"], "5/10");
    }

    #[test]
    fn the_snapshot_read_recomposes_a_supplied_strip() {
        let supplied = json!({
            "version": 1,
            "headline": {"strip": null},
            "sources": [{"id": "agent-reports", "state": "ok", "label": "Agent reports", "detail": "Read 1:00 PM."}],
            "cards": {"open": []},
            "threads": {"rows": []},
            "machines": {"rows": []},
            "usage": {"warnings": []},
            "pinned": {"updates": []},
            "spend": {"overLimitBudgets": 0},
            "projects": [{
                "counts": counts(6, 3, 3, 0, 0, 0),
                "streams": [
                    {
                        "id": "fresh", "label": "Fresh", "stale": false,
                        "counts": counts(3, 1, 2, 0, 0, 0),
                        "items": [
                            {"id": "f1", "title": "Fresh blocker", "state": "blocked"},
                            {"id": "f2", "title": "Fresh landed", "state": "landed"},
                            {"id": "f3", "title": "Fresh landed", "state": "landed"}
                        ]
                    },
                    {
                        "id": "old", "label": "Old", "stale": false,
                        "counts": counts(3, 2, 1, 0, 0, 0),
                        "items": [
                            {"id": "o1", "title": "Old blocker", "state": "blocked"},
                            {"id": "o2", "title": "Old blocker", "state": "blocked"},
                            {"id": "o3", "title": "Old landed", "state": "landed"}
                        ]
                    }
                ]
            }]
        });
        let mut forwarded = crate::http_views::status_owned(supplied).expect("the headline composes");
        forwarded["headline"]["strip"] = compose(&forwarded).expect("the fresh strip composes");
        let fresh = &forwarded["headline"]["strip"];
        assert_eq!(item(fresh, "blocked").expect("blocked")["value"], "3");
        assert_eq!(item(fresh, "done").expect("done")["value"], "3/6");
        forwarded["projects"][0]["streams"][1]["stale"] = json!(true);
        let answered = crate::http_views::status(&forwarded).expect("the snapshot read answers");
        assert_eq!(
            answered["headline"]["counts"]["blockedItems"], 1,
            "the headline leaves it out"
        );
        let strip = &answered["headline"]["strip"];
        let blocked = item(strip, "blocked").expect("the fresh blocker is still news");
        assert_eq!(
            blocked["value"], "1",
            "the strip reads the adjusted headline, not the one it was handed"
        );
        let detail = blocked["detail"].as_str().unwrap_or_default();
        assert!(detail.contains("f1"), "the fresh item is named: {detail:?}");
        assert!(
            !detail.contains("o1") && !detail.contains("o2"),
            "no stale item is named: {detail:?}"
        );
        assert_eq!(
            item(strip, "done").expect("done")["value"],
            "2/3",
            "and the completion leaves the stale stream's items out"
        );
    }
}
