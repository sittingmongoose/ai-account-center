//! The words of a drawn Home that name an age, told again at a later time. The page keeps the rows it has drawn while
//! Home cannot be answered; the readings stay, and every age and time left is counted to now.

use super::{duration, runs_text, words_of};
use crate::js::valid_date;
use aac_api::home::{HomeView, MeterView};
use serde_json::Value;

const STALE_MS: i64 = 30 * 60_000;
const SOON_MS: i64 = 7_200_000;

pub(super) fn ago(at: i64, now: i64) -> String {
    let delta = now - at;
    if delta < 10_000 {
        "just now".into()
    } else {
        format!("{} ago", duration(delta))
    }
}

pub(super) fn reset_in(at: i64, now: i64) -> String {
    let delta = at - now;
    if delta <= 0 {
        "reset due".into()
    } else {
        format!("resets in {}", duration(delta))
    }
}

pub(super) fn stale(at: i64, now: i64) -> bool {
    now - at > STALE_MS
}

pub(super) fn reset_soon(at: i64, now: i64) -> bool {
    at > now && at - now < SOON_MS
}

fn names_an_age(words: &str) -> bool {
    words == "just now"
        || words.strip_suffix(" ago").is_some_and(|span| {
            span.split(' ').all(|part| {
                part.strip_suffix(['d', 'h', 'm'])
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
        })
}

fn retold(line: &str, at: Option<i64>, now: i64) -> String {
    let Some(at) = at else {
        return line.to_owned();
    };
    line.split(" · ")
        .map(|part| {
            ["", "sampled ", "cached, sampled "]
                .into_iter()
                .find_map(|lead| {
                    let age = part.strip_prefix(lead)?;
                    names_an_age(age).then(|| format!("{lead}{}", ago(at, now)))
                })
                .unwrap_or_else(|| part.to_owned())
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn instant(value: &Value, name: &str) -> Option<i64> {
    valid_date(value.get(name)).ok().flatten()
}

fn account<'a>(dashboard: &'a Value, id: &str) -> Option<&'a Value> {
    dashboard["accounts"]
        .as_array()?
        .iter()
        .find(|account| account["id"] == id)
}

fn sampled_at(account: &Value) -> Option<i64> {
    instant(account, "sampledAt").or_else(|| instant(account, "fetchedAt"))
}

fn window<'a>(account: &'a Value, key: &str) -> Option<&'a Value> {
    let (_, key) = key.rsplit_once('|')?;
    account["windows"]
        .as_array()?
        .iter()
        .find(|window| window["key"] == key)
}

fn window_sampled_at(account: &Value, window: Option<&Value>) -> Option<i64> {
    window
        .and_then(|window| instant(window, "sampledAt"))
        .or_else(|| instant(account, "sampledAt"))
}

fn oldest_cached_amount(account: &Value) -> Option<i64> {
    account["windows"]
        .as_array()?
        .iter()
        .filter(|window| window["status"] == "cached")
        .filter_map(|window| window_sampled_at(account, Some(window)))
        .min()
}

fn retell_meter(meter: &mut MeterView, account: &Value, now: i64) {
    let window = window(account, &meter.key);
    let sampled = window_sampled_at(account, window);
    meter.sampled = retold(&meter.sampled, sampled, now);
    meter.source = retold(&meter.source, sampled, now);
    if let Some(at) = window.and_then(|window| instant(window, "resetAt"))
        && meter.reset.starts_with("resets in ")
    {
        meter.reset = reset_in(at, now);
        meter.reset_soon = reset_soon(at, now);
    }
}

/// `view` as it was served with `dashboard`, with its ages and times left counted to `now`.
pub fn at(mut view: HomeView, dashboard: &Value, now: i64) -> HomeView {
    for row in view
        .sections
        .iter_mut()
        .flat_map(|section| &mut section.rows)
    {
        let Some(account) = account(dashboard, &row.id) else {
            continue;
        };
        row.meta = retold(&row.meta, sampled_at(account), now);
        for meter in &mut row.cells {
            retell_meter(meter, account, now);
        }
        let cached = oldest_cached_amount(account);
        for run in &mut row.amounts_runs {
            run.text = retold(&run.text, cached, now);
        }
        row.amounts_line = runs_text(&row.amounts_runs);
        row.amounts_words = words_of(&row.amounts_runs);
    }
    for card in &mut view.cards {
        let Some(account) = account(dashboard, &card.id) else {
            continue;
        };
        let sampled = sampled_at(account);
        card.sampled = retold(&card.sampled, sampled, now);
        card.source = retold(&card.source, sampled, now);
        if card.flag.is_empty() && sampled.is_some_and(|at| stale(at, now)) {
            card.flag = "Stale".into();
        }
        for meter in &mut card.meters {
            retell_meter(meter, account, now);
        }
        for amount in &mut card.amounts {
            let sampled = window_sampled_at(account, window(account, &amount.key));
            amount.sub = retold(&amount.sub, sampled, now);
        }
    }
    view
}
