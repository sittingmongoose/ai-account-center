use crate::api::{AnswerEntry, AnsweredCard, Card};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const STORAGE_KEY: &str = "aac.status.drafts.v1";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub choice: Vec<String>,
    pub note: String,
    pub via: String,
    pub version: String,
    pub note_version: String,
    pub nonce: String,
    pub recorded: Vec<String>,
}

fn fresh_nonce() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        let mut bytes = [0u8; 16];
        let filled = web_sys::window()
            .and_then(|w| w.crypto().ok())
            .and_then(|c| c.get_random_values_with_u8_array(&mut bytes).ok())
            .is_some();
        if !filled {
            for chunk in bytes.chunks_mut(4) {
                let r = (js_sys::Math::random() * f64::from(u32::MAX)) as u32;
                chunk.copy_from_slice(&r.to_le_bytes());
            }
        }
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        format!("{:032x}", NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

fn draft_for<'a>(drafts: &'a mut Drafts, card: &Card) -> &'a mut Draft {
    let d = drafts.entry(card.id.clone()).or_default();
    if d.nonce.is_empty() {
        d.nonce = fresh_nonce();
    }
    d
}

impl Draft {
    pub fn has_answer(&self) -> bool {
        !self.choice.is_empty() || !self.note.trim().is_empty()
    }
}

pub type Drafts = BTreeMap<String, Draft>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Empty,
    Ready,
    Changed,
    NeedsWords,
}

pub fn stale_parts(drafts: &Drafts, card: &Card) -> (bool, bool) {
    drafts.get(&card.id).map_or((false, false), |d| {
        (
            !d.choice.is_empty() && d.version != card.version_key(),
            !d.note.trim().is_empty() && d.note_version != card.version_key(),
        )
    })
}

pub fn standing(drafts: &Drafts, card: &Card) -> Standing {
    match drafts.get(&card.id) {
        Some(d) if !d.choice.is_empty() && d.version != card.version_key() => Standing::Changed,
        Some(d) if !d.note.trim().is_empty() && d.note_version != card.version_key() => {
            Standing::Changed
        }
        Some(d)
            if card.kind == "objection"
                && d.choice.iter().any(|k| k == "object")
                && d.note.trim().is_empty() =>
        {
            Standing::NeedsWords
        }
        Some(d) if d.has_answer() => Standing::Ready,
        _ => Standing::Empty,
    }
}

pub fn entry_kind(card: &Card, draft: &Draft) -> &'static str {
    if draft.choice.is_empty() {
        return "note";
    }
    match card.kind.as_str() {
        "action" => "done",
        "objection" => "object",
        _ => "answer",
    }
}

pub fn closes(kind: &str) -> bool {
    matches!(kind, "answer" | "done" | "note")
}

pub fn toggle(drafts: &mut Drafts, card: &Card, key: &str) {
    let d = draft_for(drafts, card);
    if d.version != card.version_key() {
        d.choice.clear();
    }
    if card.multiple {
        if let Some(i) = d.choice.iter().position(|k| k == key) {
            d.choice.remove(i);
        } else {
            d.choice.push(key.to_string());
        }
    } else if d.choice.first().map(String::as_str) == Some(key) {
        d.choice.clear();
    } else {
        d.choice = vec![key.to_string()];
    }
    d.via = "deck".into();
    d.version = card.version_key();
    refresh_nonce(drafts, card);
}

pub fn set_note(drafts: &mut Drafts, card: &Card, note: String) {
    let d = draft_for(drafts, card);
    d.note = note;
    d.note_version = card.version_key();
    if d.via.is_empty() {
        d.via = "deck".into();
    }
    refresh_nonce(drafts, card);
}

pub fn use_recommendations(drafts: &mut Drafts, cards: &[Card]) -> usize {
    let mut filled = 0;
    for card in cards.iter().filter(|c| c.can_answer() && c.is_question()) {
        let Some(rec) = card.recommendation.as_ref() else {
            continue;
        };
        let d = draft_for(drafts, card);
        if d.choice.is_empty() && card.options.iter().any(|o| o.key == rec.key) {
            d.choice = vec![rec.key.clone()];
            d.via = "recommended".into();
            d.version = card.version_key();
            filled += 1;
        }
    }
    filled
}

pub fn forget_sent(drafts: &mut Drafts, cards: &[Card], sent: &AnswerEntry) {
    let Some(card) = cards.iter().find(|c| c.id == sent.card_id) else {
        return;
    };
    let unchanged = entries(drafts, std::slice::from_ref(card))
        .first()
        .is_some_and(|now| now.entry_id == sent.entry_id);
    let Some(d) = drafts.get_mut(&sent.card_id) else {
        return;
    };
    if unchanged {
        d.choice.clear();
        d.note.clear();
        d.via.clear();
    }
    join_recorded(d, std::slice::from_ref(&sent.entry_id));
}

const RECORDED_KEPT: usize = 8;

fn join_recorded(d: &mut Draft, ids: &[String]) {
    for id in ids {
        if !d.recorded.contains(id) {
            d.recorded.push(id.clone());
        }
    }
    if d.recorded.len() > RECORDED_KEPT {
        d.nonce = fresh_nonce();
        d.recorded.clear();
    }
}

fn refresh_nonce(drafts: &mut Drafts, card: &Card) {
    let Some(d) = drafts.get_mut(&card.id) else {
        return;
    };
    if !d.recorded.is_empty() && d.recorded.contains(&entry_from(card, d).entry_id) {
        d.nonce = fresh_nonce();
        d.recorded.clear();
    }
}

pub fn prune(drafts: &mut Drafts, cards: &[Card], answered: &[AnsweredCard]) {
    drafts.retain(|id, d| {
        cards.iter().any(|c| &c.id == id) || (d.has_answer() && !proven_recorded(id, d, answered))
    });
}

pub fn proven_recorded(id: &str, d: &Draft, answered: &[AnsweredCard]) -> bool {
    answered.iter().any(|a| {
        if a.card.id != id {
            return false;
        }
        let kind = entry_kind(&a.card, d);
        let mut sent = if kind == "answer" {
            d.choice.clone()
        } else {
            Vec::new()
        };
        let mut held = a.answer.choice.clone().unwrap_or_default();
        sent.sort();
        held.sort();
        a.answer.kind == kind
            && sent == held
            && a.answer.note.as_deref().unwrap_or("").trim() == d.note.trim()
    })
}

pub fn unsent_closed<'a>(drafts: &'a Drafts, cards: &[Card]) -> Vec<(&'a String, &'a Draft)> {
    drafts
        .iter()
        .filter(|(id, d)| d.has_answer() && !cards.iter().any(|c| &c.id == *id))
        .collect()
}

pub fn discard(drafts: &mut Drafts, id: &str) {
    drafts.remove(id);
}

pub fn refresh_recorded(drafts: &mut Drafts, cards: &[Card]) {
    for card in cards {
        refresh_nonce(drafts, card);
    }
}

pub fn entries(drafts: &Drafts, cards: &[Card]) -> Vec<AnswerEntry> {
    cards
        .iter()
        .filter(|c| {
            c.can_answer() && matches!(standing(drafts, c), Standing::Ready | Standing::Changed)
        })
        .map(|c| entry_from(c, &drafts[&c.id]))
        .collect()
}

fn drafted_version(c: &Card, d: &Draft) -> (u64, String) {
    let current = c.version_key();
    let stale = if !d.choice.is_empty() && d.version != current {
        Some(&d.version)
    } else if !d.note.trim().is_empty() && d.note_version != current {
        Some(&d.note_version)
    } else {
        None
    };
    let Some(original) = stale else {
        return (c.seq, c.card_sha256.clone());
    };
    let Some((head, sha)) = original.rsplit_once('#') else {
        return (c.seq, c.card_sha256.clone());
    };
    let Some((_, seq)) = head.rsplit_once('#') else {
        return (c.seq, c.card_sha256.clone());
    };
    match seq.parse() {
        Ok(seq) => (seq, sha.to_string()),
        Err(_) => (c.seq, c.card_sha256.clone()),
    }
}

fn entry_from(c: &Card, d: &Draft) -> AnswerEntry {
    let kind = entry_kind(c, d);
    let (card_seq, card_sha256) = drafted_version(c, d);
    let mut entry = AnswerEntry {
        entry_id: String::new(),
        kind: kind.to_string(),
        card_id: c.id.clone(),
        card_seq,
        card_sha256,
        choice: if kind == "answer" {
            d.choice.clone()
        } else {
            Vec::new()
        },
        note: d.note.trim().to_string(),
        via: if d.via == "recommended" {
            "recommended".into()
        } else {
            "deck".into()
        },
    };
    entry.entry_id = crate::api::entry_id(&d.nonce, &entry);
    entry
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

pub fn load() -> Drafts {
    storage()
        .and_then(|s| s.get_item(STORAGE_KEY).ok().flatten())
        .map(|text| parse(&text))
        .unwrap_or_default()
}

fn parse(text: &str) -> Drafts {
    let mut drafts: Drafts = serde_json::from_str(text).unwrap_or_default();
    for d in drafts.values_mut() {
        if d.note_version.is_empty() && !d.note.is_empty() {
            d.note_version = d.version.clone();
        }
        if d.nonce.is_empty() {
            d.nonce = fresh_nonce();
        }
    }
    drafts
}

pub fn merge(stored: &Drafts, base: &Drafts, current: &Drafts) -> Drafts {
    let mut out = stored.clone();
    for id in base.keys().chain(current.keys()) {
        if base.get(id) == current.get(id) {
            continue;
        }
        if let (Some(b), Some(c), Some(theirs)) = (base.get(id), current.get(id), stored.get(id)) {
            let words = |d: &Draft| Draft {
                recorded: Vec::new(),
                ..d.clone()
            };
            let emptied_by_send =
                !c.has_answer() && c.recorded != b.recorded && words(theirs) != words(b);
            let without_nonce = |d: &Draft| Draft {
                nonce: String::new(),
                ..words(d)
            };
            let ids_only = words(b) == words(c)
                || (c.nonce != b.nonce && without_nonce(b) == without_nonce(c));
            if ids_only || emptied_by_send {
                let mut kept = theirs.clone();
                if kept.nonce == c.nonce {
                    join_recorded(&mut kept, &c.recorded);
                } else if c.nonce != b.nonce && kept.nonce == b.nonce {
                    kept.nonce = c.nonce.clone();
                    kept.recorded = c.recorded.clone();
                }
                out.insert(id.clone(), kept);
                continue;
            }
        }
        match current.get(id) {
            Some(d) => {
                let mut mine = d.clone();
                if let Some(theirs) = stored.get(id).filter(|t| t.nonce == mine.nonce) {
                    join_recorded(&mut mine, &theirs.recorded);
                }
                out.insert(id.clone(), mine);
            }
            None => {
                if stored.get(id) == base.get(id) {
                    out.remove(id);
                }
            }
        }
    }
    out
}

pub fn load_checked() -> Option<Drafts> {
    match storage()?.get_item(STORAGE_KEY) {
        Ok(Some(text)) => Some(parse(&text)),
        Ok(None) => Some(Drafts::new()),
        Err(_) => None,
    }
}

pub fn save_merged(base: &Drafts, current: &Drafts) -> Option<Drafts> {
    let s = storage()?;
    let stored = match s.get_item(STORAGE_KEY) {
        Ok(Some(text)) => parse(&text),
        Ok(None) => Drafts::new(),
        Err(_) => return None,
    };
    let merged = merge(&stored, base, current);
    let text = serde_json::to_string(&merged).ok()?;
    s.set_item(STORAGE_KEY, &text).ok()?;
    Some(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{CardOption, Recommendation};

    fn card(id: &str, seq: u64, rec: Option<&str>) -> Card {
        Card {
            id: id.into(),
            seq,
            card_sha256: format!("h{seq}"),
            options: ["A", "B"]
                .iter()
                .map(|k| CardOption {
                    key: (*k).into(),
                    ..Default::default()
                })
                .collect(),
            recommendation: rec.map(|k| Recommendation {
                key: k.into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn samples_and_judgements_take_no_recommendation_and_samples_send_nothing() {
        let mut sample = card("s", 1, Some("A"));
        sample.kind = "sample".into();
        let mut judged = card("j", 1, Some("A"));
        judged.kind = "judgement".into();
        let mut objection = card("o", 1, Some("A"));
        objection.kind = "objection".into();
        let mut action = card("a", 1, Some("A"));
        action.kind = "action".into();
        let mut d = Drafts::new();
        assert_eq!(use_recommendations(&mut d, &[objection, action]), 0);
        assert!(d.is_empty());
        let cards = vec![sample.clone(), judged.clone()];
        assert_eq!(use_recommendations(&mut d, &cards), 0);
        toggle(&mut d, &sample, "A");
        toggle(&mut d, &judged, "B");
        let sent = entries(&d, &cards);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].card_id, "j");
        assert_eq!(sent[0].kind, "answer");
    }

    #[test]
    fn stale_parts_name_what_changed_and_old_saved_notes_keep_their_version() {
        let old = card("x", 1, None);
        let new = card("x", 2, None);
        let mut d = Drafts::new();
        toggle(&mut d, &old, "A");
        assert_eq!(stale_parts(&d, &new), (true, false));
        set_note(&mut d, &old, "why".into());
        assert_eq!(stale_parts(&d, &new), (true, true));
        set_note(&mut d, &new, "why, still".into());
        assert_eq!(stale_parts(&d, &new), (true, false));
        assert_eq!(standing(&d, &new), Standing::Changed);
        let saved = r##"{"x":{"choice":["A"],"note":"why","via":"deck","version":"x#1#h1"}}"##;
        let loaded = parse(saved);
        assert_eq!(loaded["x"].note_version, loaded["x"].version);
        assert_eq!(standing(&loaded, &old), Standing::Ready);
    }

    #[test]
    fn a_changed_choice_is_sent_with_its_drafted_version_so_the_server_can_refuse_it() {
        let before = card("x", 1, None);
        let after = card("x", 2, None);
        let mut d = Drafts::new();
        toggle(&mut d, &before, "A");
        let ready = entries(&d, std::slice::from_ref(&before));
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].card_seq, 1);
        assert_eq!(ready[0].card_sha256, "h1");
        let sent = entries(&d, std::slice::from_ref(&after));
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].card_seq, 1);
        assert_eq!(sent[0].card_sha256, "h1");
        assert_eq!(sent[0].choice, vec!["A".to_string()]);
        let mut notes = Drafts::new();
        set_note(&mut notes, &before, "why".into());
        let noted = entries(&notes, std::slice::from_ref(&after));
        assert_eq!(noted.len(), 1);
        assert_eq!(noted[0].kind, "note");
        assert_eq!(noted[0].card_seq, 1);
        assert_eq!(noted[0].card_sha256, "h1");
    }

    #[test]
    fn changed_unversioned_and_wordless_objection_drafts_are_never_sent() {
        let before = card("x", 1, None);
        let after = card("x", 2, None);
        let mut d = Drafts::new();
        toggle(&mut d, &before, "A");
        assert_eq!(entries(&d, std::slice::from_ref(&before)).len(), 1);
        assert!(entries(&d, std::slice::from_ref(&after)).is_empty());
        let saved = r##"{"x":{"choice":["A"],"note":"","via":"deck","version":""}}"##;
        let loaded = parse(saved);
        assert_eq!(standing(&loaded, &after), Standing::Changed);
        assert!(entries(&loaded, std::slice::from_ref(&after)).is_empty());
        let mut old = card("o", 1, None);
        old.kind = "objection".into();
        let mut new = card("o", 2, None);
        new.kind = "objection".into();
        let mut objection = Drafts::new();
        toggle(&mut objection, &old, "object");
        assert_eq!(standing(&objection, &old), Standing::NeedsWords);
        assert!(entries(&objection, std::slice::from_ref(&old)).is_empty());
        assert!(entries(&objection, std::slice::from_ref(&new)).is_empty());
    }

    #[test]
    fn a_draft_keeps_its_entry_id_until_recorded_and_a_new_draft_gets_a_new_one() {
        let a = card("a", 1, None);
        let n = card("n", 1, None);
        let mut d = Drafts::new();
        toggle(&mut d, &a, "A");
        set_note(&mut d, &n, "check the logs".into());
        let both = entries(&d, &[a.clone(), n.clone()]);
        assert_eq!(both.len(), 2);
        d.remove("a");
        let alone = entries(&d, std::slice::from_ref(&n));
        assert_eq!(alone[0].entry_id, both[1].entry_id);
        d.remove("n");
        set_note(&mut d, &n, "check the logs".into());
        assert_ne!(
            entries(&d, std::slice::from_ref(&n))[0].entry_id,
            both[1].entry_id
        );
        set_note(&mut d, &n, "check the logs again".into());
        assert_ne!(entries(&d, &[n])[0].entry_id, both[1].entry_id);
    }

    #[test]
    fn a_recorded_send_keeps_a_draft_another_tab_changed_meanwhile() {
        let n = card("n", 1, None);
        let mut d = Drafts::new();
        set_note(&mut d, &n, "first words".into());
        let sent = entries(&d, std::slice::from_ref(&n)).remove(0);
        let mut same = d.clone();
        forget_sent(&mut same, std::slice::from_ref(&n), &sent);
        assert!(!same["n"].has_answer(), "the recorded words go");
        assert_eq!(same["n"].recorded, vec![sent.entry_id.clone()]);
        set_note(&mut d, &n, "second thoughts".into());
        forget_sent(&mut d, std::slice::from_ref(&n), &sent);
        assert_eq!(d["n"].note, "second thoughts");
        let mut retyped = d.clone();
        set_note(&mut retyped, &n, "first words".into());
        assert_ne!(
            entries(&retyped, std::slice::from_ref(&n))[0].entry_id,
            sent.entry_id
        );
        let theirs = entries(&d, std::slice::from_ref(&n)).remove(0);
        forget_sent(&mut d, &[n], &theirs);
        assert!(
            !d["n"].has_answer(),
            "the other tab's recorded words go too"
        );
    }

    #[test]
    fn two_tabs_editing_different_cards_both_keep_their_drafts() {
        let a = card("a", 1, None);
        let b = card("b", 1, None);
        let c = card("c", 1, None);
        let base = Drafts::new();
        let mut one = base.clone();
        set_note(&mut one, &a, "from tab one".into());
        let stored = merge(&Drafts::new(), &base, &one);
        let mut two = base.clone();
        set_note(&mut two, &b, "from tab two".into());
        let stored = merge(&stored, &base, &two);
        assert_eq!(stored["a"].note, "from tab one");
        assert_eq!(stored["b"].note, "from tab two");
        let mut later = stored.clone();
        set_note(&mut later, &c, "from tab three".into());
        let base_two = stored.clone();
        let mut sent = base_two.clone();
        sent.remove("b");
        let stored = merge(&later, &base_two, &sent);
        assert_eq!(stored.keys().cloned().collect::<Vec<_>>(), vec!["a", "c"]);
    }

    #[test]
    fn a_drop_keeps_another_tabs_newer_edit_and_recorded_ids_join() {
        let x = card("x", 1, None);
        let mut base = Drafts::new();
        set_note(&mut base, &x, "first".into());
        let mut stored = base.clone();
        set_note(&mut stored, &x, "their newer words".into());
        let mut current = base.clone();
        current.remove("x");
        assert_eq!(
            merge(&stored, &base, &current)["x"].note,
            "their newer words"
        );
        let mut theirs = base.clone();
        theirs.get_mut("x").unwrap().recorded = vec!["r1".into()];
        let mut mine = base.clone();
        mine.get_mut("x").unwrap().note = "mine".into();
        mine.get_mut("x").unwrap().recorded = vec!["r2".into()];
        let joined = merge(&theirs, &base, &mine);
        assert_eq!(joined["x"].recorded, vec!["r2", "r1"]);
    }

    #[test]
    fn a_result_alone_keeps_another_tabs_words_and_a_resend_never_remakes_a_recorded_id() {
        let x = card("x", 1, None);
        let mut base = Drafts::new();
        set_note(&mut base, &x, "W1".into());
        let mut stored = base.clone();
        set_note(&mut stored, &x, "W2".into());
        let mut current = base.clone();
        current.get_mut("x").unwrap().recorded = vec!["r0".into()];
        let merged = merge(&stored, &base, &current);
        assert_eq!(merged["x"].note, "W2");
        assert_eq!(merged["x"].recorded, vec!["r0"]);
        let mut d = Drafts::new();
        set_note(&mut d, &x, "W0".into());
        let made = entries(&d, std::slice::from_ref(&x)).remove(0).entry_id;
        d.get_mut("x").unwrap().recorded = vec![made.clone()];
        refresh_recorded(&mut d, std::slice::from_ref(&x));
        assert_ne!(entries(&d, &[x])[0].entry_id, made);
    }

    #[test]
    fn a_tab_that_wrote_newer_words_learns_the_recorded_id_of_the_send_it_raced() {
        let x = card("x", 1, None);
        let mut base = Drafts::new();
        set_note(&mut base, &x, "W0".into());
        let sent = entries(&base, std::slice::from_ref(&x)).remove(0);
        let mut stored = base.clone();
        set_note(&mut stored, &x, "W1".into());
        let mut a = base.clone();
        forget_sent(&mut a, std::slice::from_ref(&x), &sent);
        let merged = merge(&stored, &base, &a);
        assert_eq!(merged["x"].note, "W1", "B's newer words stay");
        assert!(merged["x"].recorded.contains(&sent.entry_id));
        let mut b = merged.clone();
        set_note(&mut b, &x, "W0".into());
        assert_ne!(entries(&b, &[x])[0].entry_id, sent.entry_id);
    }

    #[test]
    fn a_send_result_never_wipes_another_tabs_words_and_old_ids_never_return() {
        let x = card("x", 1, None);
        let mut base = Drafts::new();
        set_note(&mut base, &x, "W1".into());
        let sent = entries(&base, std::slice::from_ref(&x)).remove(0);
        let mut stored = base.clone();
        set_note(&mut stored, &x, "W0".into());
        stored.get_mut("x").unwrap().nonce = "other".into();
        let mut a = base.clone();
        forget_sent(&mut a, std::slice::from_ref(&x), &sent);
        let merged = merge(&stored, &base, &a);
        assert_eq!(merged["x"].note, "W0", "B's unsent words stay");
        assert!(
            merged["x"].recorded.is_empty(),
            "A's id means nothing to B's nonce"
        );
        let mut cleared = base.clone();
        set_note(&mut cleared, &x, String::new());
        let mut theirs = base.clone();
        theirs.get_mut("x").unwrap().recorded = vec!["r".into()];
        assert_eq!(merge(&theirs, &base, &cleared)["x"].note, "");
        let mut d = Drafts::new();
        set_note(&mut d, &x, "first".into());
        let first = entries(&d, std::slice::from_ref(&x)).remove(0);
        forget_sent(&mut d, std::slice::from_ref(&x), &first);
        for i in 0..RECORDED_KEPT {
            set_note(&mut d, &x, format!("note {i}"));
            let e = entries(&d, std::slice::from_ref(&x)).remove(0);
            forget_sent(&mut d, std::slice::from_ref(&x), &e);
        }
        set_note(&mut d, &x, "first".into());
        assert_ne!(entries(&d, &[x])[0].entry_id, first.entry_id);
    }

    #[test]
    fn a_rotation_or_an_ids_only_change_in_storage_never_brings_sent_words_back() {
        let x = card("x", 1, None);
        let mut base = Drafts::new();
        set_note(&mut base, &x, "W1".into());
        let sent = entries(&base, std::slice::from_ref(&x)).remove(0);
        let mut stored = base.clone();
        stored.get_mut("x").unwrap().recorded = vec!["other".into()];
        let mut a = base.clone();
        forget_sent(&mut a, std::slice::from_ref(&x), &sent);
        assert!(!merge(&stored, &base, &a)["x"].has_answer());
        let mut full = Drafts::new();
        set_note(&mut full, &x, "W".into());
        full.get_mut("x").unwrap().recorded = (0..RECORDED_KEPT).map(|i| format!("r{i}")).collect();
        let ninth = entries(&full, std::slice::from_ref(&x)).remove(0);
        let mut theirs = full.clone();
        set_note(&mut theirs, &x, "newer".into());
        let mut mine = full.clone();
        forget_sent(&mut mine, std::slice::from_ref(&x), &ninth);
        assert_ne!(mine["x"].nonce, full["x"].nonce, "the overflow rotated");
        let merged = merge(&theirs, &full, &mine);
        assert_eq!(merged["x"].note, "newer");
        assert_eq!(
            merged["x"].nonce, mine["x"].nonce,
            "the kept words move to the new nonce"
        );
        let mut again = merged.clone();
        set_note(&mut again, &x, "W".into());
        assert_ne!(entries(&again, &[x])[0].entry_id, ninth.entry_id);
    }

    #[test]
    fn a_send_that_rotates_the_nonce_never_writes_over_another_tabs_words() {
        let x = card("x", 1, None);
        let mut base = Drafts::new();
        set_note(&mut base, &x, "W2".into());
        base.get_mut("x").unwrap().recorded = (0..RECORDED_KEPT).map(|i| format!("r{i}")).collect();
        let older = AnswerEntry {
            entry_id: "w1".into(),
            ..entries(&base, std::slice::from_ref(&x)).remove(0)
        };
        let mut mine = base.clone();
        forget_sent(&mut mine, std::slice::from_ref(&x), &older);
        assert_ne!(mine["x"].nonce, base["x"].nonce);
        let mut theirs = base.clone();
        set_note(&mut theirs, &x, "W3".into());
        let merged = merge(&theirs, &base, &mine);
        assert_eq!(merged["x"].note, "W3");
        assert_eq!(merged["x"].nonce, mine["x"].nonce);
    }

    #[test]
    fn toggling_picks_one_and_clears_on_a_second_tap() {
        let c = card("x", 1, None);
        let mut d = Drafts::new();
        toggle(&mut d, &c, "A");
        assert_eq!(d["x"].choice, vec!["A"]);
        toggle(&mut d, &c, "B");
        assert_eq!(d["x"].choice, vec!["B"]);
        toggle(&mut d, &c, "B");
        assert!(d["x"].choice.is_empty());
        let mut m = card("m", 1, None);
        m.multiple = true;
        toggle(&mut d, &m, "A");
        toggle(&mut d, &m, "B");
        assert_eq!(d["m"].choice, vec!["A", "B"]);
    }

    #[test]
    fn recommendations_fill_only_empty_cards_and_keep_notes() {
        let cards = vec![
            card("a", 1, Some("A")),
            card("b", 1, Some("B")),
            card("c", 1, None),
        ];
        let mut d = Drafts::new();
        toggle(&mut d, &cards[0], "B");
        set_note(&mut d, &cards[1], "why B?".into());
        assert_eq!(use_recommendations(&mut d, &cards), 1);
        assert_eq!(d["a"].choice, vec!["B"]);
        assert_eq!(d["a"].via, "deck");
        assert_eq!(d["b"].choice, vec!["B"]);
        assert_eq!(d["b"].via, "recommended");
        assert_eq!(d["b"].note, "why B?");
        assert!(!d.contains_key("c") || d["c"].choice.is_empty());
    }

    #[test]
    fn a_changed_question_sends_its_drafted_version_for_the_server_to_refuse() {
        let old = card("a", 1, Some("A"));
        let new = card("a", 2, Some("A"));
        let mut d = Drafts::new();
        toggle(&mut d, &old, "A");
        assert_eq!(standing(&d, &new), Standing::Changed);
        let held = entries(&d, std::slice::from_ref(&new));
        assert_eq!(held.len(), 1);
        assert_eq!((held[0].card_seq, held[0].card_sha256.as_str()), (1, "h1"));
        assert_eq!(held[0].choice, vec!["A".to_string()]);
        set_note(&mut d, &new, "why?".into());
        assert_eq!(standing(&d, &new), Standing::Changed);
        let held = entries(&d, std::slice::from_ref(&new));
        assert_eq!(held.len(), 1);
        assert_eq!((held[0].card_seq, held[0].card_sha256.as_str()), (1, "h1"));
        assert_eq!(held[0].note, "why?");
        toggle(&mut d, &new, "B");
        assert_eq!(d["a"].choice, vec!["B"]);
        assert_eq!(standing(&d, &new), Standing::Ready);
        let sent = entries(&d, &[new]);
        assert_eq!(sent.len(), 1);
        assert_eq!((sent[0].card_seq, sent[0].card_sha256.as_str()), (2, "h2"));
        assert_eq!(sent[0].choice, vec!["B"]);
    }

    #[test]
    fn a_note_written_on_an_older_version_sends_its_drafted_version() {
        let old = card("a", 1, None);
        let new = card("a", 2, None);
        let mut d = Drafts::new();
        set_note(&mut d, &old, "keep it small".into());
        assert_eq!(standing(&d, &new), Standing::Changed);
        let held = entries(&d, std::slice::from_ref(&new));
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].kind, "note");
        assert_eq!((held[0].card_seq, held[0].card_sha256.as_str()), (1, "h1"));
        use_recommendations(&mut d, std::slice::from_ref(&new));
        assert_eq!(standing(&d, &new), Standing::Changed);
        set_note(&mut d, &new, "keep it small".into());
        assert_eq!(standing(&d, &new), Standing::Ready);
    }

    #[test]
    fn notes_alone_are_sent_and_empty_drafts_are_not() {
        let cards = vec![card("a", 1, None), card("b", 1, None)];
        let mut d = Drafts::new();
        set_note(&mut d, &cards[0], "  a question  ".into());
        set_note(&mut d, &cards[1], "   ".into());
        let sent = entries(&d, &cards);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].note, "a question");
        assert!(sent[0].choice.is_empty());
    }

    #[test]
    fn objections_need_words_and_actions_send_done() {
        let mut objection = card("o", 1, None);
        objection.kind = "objection".into();
        let mut action = card("t", 1, None);
        action.kind = "action".into();
        let mut d = Drafts::new();
        toggle(&mut d, &objection, "object");
        assert_eq!(standing(&d, &objection), Standing::NeedsWords);
        assert!(entries(&d, &[objection.clone()]).is_empty());
        set_note(&mut d, &objection, "Keep it opt-in".into());
        toggle(&mut d, &action, "done");
        let sent = entries(&d, &[objection.clone(), action.clone()]);
        assert_eq!(
            sent.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
            vec!["object", "done"]
        );
        assert!(sent.iter().all(|e| e.choice.is_empty()));
        let mut d2 = Drafts::new();
        objection.recommendation = Some(Recommendation {
            key: "object".into(),
            ..Default::default()
        });
        assert_eq!(use_recommendations(&mut d2, &[objection, action]), 0);
    }

    #[test]
    fn pruning_drops_only_empty_or_recorded_drafts_of_closed_cards() {
        let cards = vec![card("a", 1, None)];
        let mut d = Drafts::new();
        toggle(&mut d, &card("gone", 1, None), "A");
        toggle(&mut d, &card("empty", 1, None), "A");
        toggle(&mut d, &card("empty", 1, None), "A");
        toggle(&mut d, &cards[0], "A");
        prune(&mut d, &cards, &[]);
        assert_eq!(d.keys().collect::<Vec<_>>(), vec!["a", "gone"]);
        assert_eq!(unsent_closed(&d, &cards).len(), 1);
        let held = AnsweredCard {
            card: card("gone", 1, None),
            answer: crate::api::Answer {
                kind: "answer".into(),
                choice: Some(vec!["A".into()]),
                ..Default::default()
            },
        };
        prune(&mut d, &cards, &[held]);
        assert_eq!(d.keys().collect::<Vec<_>>(), vec!["a"]);
    }

    #[test]
    fn newer_words_survive_an_older_response_closing_the_card() {
        let q1 = card("vm.lead--Q1", 1, None);
        let open = vec![q1.clone()];
        let mut ours = Drafts::new();
        set_note(&mut ours, &q1, "Use the third way.".into());
        let sent = entries(&ours, &open).remove(0);
        assert_eq!(sent.kind, "note");
        let base = ours.clone();
        let mut theirs = ours.clone();
        set_note(&mut theirs, &q1, "Use the fourth way instead.".into());
        ours = merge(&theirs, &base, &ours);
        assert_eq!(ours["vm.lead--Q1"].note, "Use the fourth way instead.");
        forget_sent(&mut ours, &open, &sent);
        assert_eq!(ours["vm.lead--Q1"].note, "Use the fourth way instead.");
        let history = vec![AnsweredCard {
            card: q1.clone(),
            answer: crate::api::Answer {
                kind: "note".into(),
                choice: Some(vec![]),
                note: Some("Use the third way.".into()),
                ..Default::default()
            },
        }];
        prune(&mut ours, &[], &history);
        assert_eq!(ours["vm.lead--Q1"].note, "Use the fourth way instead.");
        assert_eq!(unsent_closed(&ours, &[]).len(), 1);
        let stored = serde_json::to_string(&ours).unwrap();
        let mut restarted: Drafts = serde_json::from_str(&stored).unwrap();
        prune(&mut restarted, &[], &history);
        assert_eq!(restarted["vm.lead--Q1"].note, "Use the fourth way instead.");
        discard(&mut restarted, "vm.lead--Q1");
        assert!(restarted.is_empty());
    }

    #[test]
    fn a_written_response_closes_its_card_and_keeps_the_note_kind() {
        let card = Card {
            id: "c".into(),
            ..Default::default()
        };
        let draft = Draft {
            note: "Use the other approach instead".into(),
            ..Default::default()
        };
        assert_eq!(entry_kind(&card, &draft), "note");
        assert!(closes("note") && closes("answer") && closes("done"));
        assert!(!closes("object"));
    }
}
