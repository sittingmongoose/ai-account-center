use super::*;
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use std::sync::Arc;

pub(crate) struct OwnershipMove {
    pub(crate) fresh: Vec<String>,
    pub(crate) retired: Vec<String>,
}

type Signature = [u8; 4];

fn signature(id: &str) -> Signature {
    let hash = Sha256::digest(id.as_bytes());
    [hash[0], hash[1], hash[2], hash[3]]
}

fn exclusion_stamp(excluded: &HashSet<&str>) -> String {
    if excluded.is_empty() {
        return String::from("-");
    }
    let mut sorted: Vec<_> = excluded.iter().copied().collect();
    sorted.sort_unstable();
    let mut hash = Sha256::new();
    for id in sorted {
        hash.update((id.len() as u32).to_le_bytes());
        hash.update(id);
    }
    STANDARD_NO_PAD.encode(hash.finalize())
}

#[derive(Clone)]
struct Saved {
    record: Arc<str>,
}

impl Saved {
    fn read(record: &Arc<str>) -> Option<Self> {
        let (stamp, rest) = record.split_once(':')?;
        let (topology, _) = rest.split_once(':')?;
        ((stamp == "-" || stamp.len() == 43) && topology.len() == 11).then(|| Self {
            record: Arc::clone(record),
        })
    }

    fn stamp(&self) -> &str {
        self.record.split_once(':').expect("saved ownership stamp").0
    }

    fn topology(&self) -> &str {
        self.record.split(':').nth(1).expect("saved fork topology")
    }

    fn signatures(&self, scratch: &mut Vec<u8>) -> Option<()> {
        let bytes = self.record.splitn(3, ':').nth(2)?;
        scratch.clear();
        STANDARD_NO_PAD.decode_vec(bytes, scratch).ok()?;
        scratch.len().is_multiple_of(4).then_some(())
    }

    fn new(signatures: &[Signature], stamp: &str, topology: &str) -> Self {
        let mut record = String::with_capacity(stamp.len() + topology.len() + 2 + signatures.len() * 6);
        record.push_str(stamp);
        record.push(':');
        record.push_str(topology);
        record.push(':');
        STANDARD_NO_PAD.encode_string(signatures.as_flattened(), &mut record);
        Self { record: record.into() }
    }
}

fn topology_stamp(sessions: &[Session], group: &Group) -> String {
    let mut hash = Sha256::new();
    hash.update([u8::from(group.orphan)]);
    for &index in &group.members {
        let session = &sessions[index];
        for name in [session.id.as_str(), session.fork_of.as_deref().unwrap_or("")] {
            hash.update((name.len() as u32).to_le_bytes());
            hash.update(name);
        }
    }
    STANDARD_NO_PAD.encode(&hash.finalize()[..8])
}

fn effective_tail(base: &str, stamp: &str) -> String {
    if stamp == "-" {
        return base.to_owned();
    }
    digest_hex(format!("{base}\n{stamp}").as_bytes())
}

fn content_phase(proof: &util::WriteTimeProof) -> Option<(bool, &str)> {
    let (phase, digest) = proof.fingerprint().split_once(':')?;
    match phase {
        "grok-recent" => Some((false, digest)),
        "grok-settled" => Some((true, digest)),
        _ => None,
    }
}

#[cfg(test)]
fn group_print(
    collector: &mut Collector,
    pass: &mut Pass,
    sessions: &[Session],
    group: &Group,
    key: &str,
) -> (Option<util::Print>, Option<ReadGroup>) {
    let deps = group_deps(collector, sessions, &group.members);
    group_print_with_deps(collector, pass, sessions, group, key, deps, false)
}
fn group_print_with_deps(
    collector: &mut Collector,
    pass: &mut Pass,
    sessions: &[Session],
    group: &Group,
    key: &str,
    deps: Option<String>,
    capture_raw_edges: bool,
) -> (Option<util::Print>, Option<ReadGroup>) {
    let Some(revision) = sessions[group.members[0]].revision else {
        return (None, None);
    };
    let Some(deps) = deps else {
        return (None, None);
    };
    let prior = collector.prior_print(KIND, key).filter(|print| print.head_eq(&deps));
    let mut clock = util::WriteTimeProof::from_grok_prior(prior, pass.observed);
    let settled = proved_by_revision(sessions, &group.members, pass.observed);
    let phase = clock.as_ref().and_then(content_phase);
    let check_content = !settled || phase.is_some_and(|(settled, _)| !settled);
    let mut read = None;
    let tail = if check_content {
        if pass.cut {
            return (None, None);
        }
        let unit = ReadGroup::read(collector, pass, sessions, group, true, capture_raw_edges);
        let Some(content) = &unit.content else {
            return (None, Some(unit));
        };
        let tail = digest_hex(format!("{deps}\n{content}").as_bytes());
        let phase = if settled { "grok-settled" } else { "grok-recent" };
        clock = Some(util::WriteTimeProof::observe(
            format!("{phase}:{tail}"),
            pass.observed,
            clock,
        ));
        read = Some(unit);
        tail
    } else {
        phase.map_or_else(|| deps.clone(), |(_, digest)| digest.to_owned())
    };
    let mut print = util::Print::plain(revision.size, revision.mtime_ms(), deps, tail);
    print.write_time_proof = clock;
    (Some(print), read)
}

struct ReadMember {
    index: usize,
    turns: Vec<Turn>,
    unread: bool,
    workspace: Option<Option<String>>,
    raw_edges: Option<([u8; 32], [u8; 32])>,
}

struct ReadGroup {
    members: Vec<ReadMember>,
    signatures: Vec<Signature>,
    missing: bool,
    failed: bool,
    content: Option<String>,
}

impl ReadGroup {
    fn read(
        collector: &mut Collector,
        pass: &mut Pass,
        sessions: &[Session],
        group: &Group,
        prove_contents: bool,
        capture_raw_edges: bool,
    ) -> Self {
        let mut read = Self {
            members: Vec::with_capacity(group.members.len()),
            signatures: Vec::new(),
            missing: false,
            failed: false,
            content: None,
        };
        let mut hash = prove_contents.then(Sha256::new);
        for &index in &group.members {
            let session = &sessions[index];
            if pass.halt(collector) {
                pass.note_limit(collector);
                read.missing = true;
                break;
            }
            let mut raw_edges = None;
            match load(
                pass,
                session,
                hash.as_mut(),
                capture_raw_edges.then_some(&mut raw_edges),
            ) {
                Loaded::Turns(turns, unread) => {
                    if unread {
                        pass.doubt();
                    }
                    read.signatures.extend(turns.iter().map(|turn| signature(&turn.id)));
                    let workspace = if let Some(hash) = &mut hash
                        && collector.capture_cwd
                    {
                        match workspace_bytes(pass, session) {
                            Ok(bytes) => {
                                hash_contents(hash, bytes.as_deref().unwrap_or_default());
                                Some(bytes.as_deref().and_then(workspace_of))
                            }
                            Err(()) => {
                                pass.doubt();
                                read.missing = true;
                                read.failed = true;
                                None
                            }
                        }
                    } else {
                        None
                    };
                    read.members.push(ReadMember {
                        index,
                        turns,
                        unread,
                        workspace,
                        raw_edges,
                    });
                }
                Loaded::Failed | Loaded::Unread => {
                    if !pass.cut {
                        if session.listed {
                            collector.read_failure(KIND, filekey(&session.usage));
                        }
                        read.failed = true;
                    }
                    pass.doubt();
                    read.missing = true;
                }
            }
        }
        read.signatures.sort_unstable();
        read.signatures.dedup();
        if !read.missing {
            read.content = hash.map(|hash| CompactHash::Sha256(hash.finalize().into()).to_hex_string());
        }
        read
    }

    fn has_unread(&self) -> bool {
        self.members.iter().any(|member| member.unread)
    }

    fn incomplete(&self) -> bool {
        self.missing || self.has_unread()
    }

    fn turn_ids(&self) -> impl Iterator<Item = &str> {
        self.members
            .iter()
            .flat_map(|member| member.turns.iter().map(|turn| turn.id.as_str()))
    }

    fn members<'a>(&'a self, sessions: &'a [Session]) -> Vec<Member<'a>> {
        self.members
            .iter()
            .map(|member| {
                let session = &sessions[member.index];
                Member {
                    session,
                    turns: &member.turns,
                    key: util::session_key(KIND, Some(&session.id)),
                    unread: member.unread,
                    verified_workspace: member.workspace.as_ref().map(|cwd| cwd.as_deref()),
                }
            })
            .collect()
    }
}

enum Location {
    Present {
        group: usize,
        tail: Option<String>,
        deps: Option<String>,
    },
    Retired {
        legacy_peer: Option<usize>,
    },
    Loose(usize),
}

struct Entry {
    key: String,
    place: Location,
    saved: Option<Saved>,
    had_prior: bool,
    prior_unread: bool,
    unchanged_saved: bool,
    likely_unchanged_legacy: bool,
    dirty: bool,
    blocked: bool,
    read_failed: bool,
    read: Option<ReadGroup>,
}

impl Entry {
    fn has_complete_saved(&self) -> bool {
        self.saved.is_some() && !self.prior_unread
    }

    fn read(&mut self, collector: &mut Collector, pass: &mut Pass, sessions: &[Session], groups: &[Group]) {
        if self.blocked || self.read.is_some() || pass.cut {
            return;
        }
        let capture_raw_edges = self.saved.is_none();
        let complete_saved = self.has_complete_saved();
        match &mut self.place {
            Location::Present {
                group, tail: Some(_), ..
            } => {
                self.read = Some(ReadGroup::read(
                    collector,
                    pass,
                    sessions,
                    &groups[*group],
                    false,
                    capture_raw_edges,
                ));
            }
            Location::Present { group, tail, deps } => {
                let group = *group;
                let deps = deps.take();
                let (print, read) = group_print_with_deps(
                    collector,
                    pass,
                    sessions,
                    &groups[group],
                    &self.key,
                    deps,
                    capture_raw_edges,
                );
                let next_tail = print.and_then(|mut print| {
                    let raw_tail = std::mem::take(&mut print.tail);
                    print.tail = effective_tail(&raw_tail, self.saved.as_ref().map_or("-", Saved::stamp));
                    let first = &sessions[groups[group].members[0]];
                    self.dirty = collector
                        .note_grok_file(&first.usage, self.key.clone(), print)
                        .is_some()
                        || !complete_saved;
                    collector.is_pending(KIND, &self.key).then_some(raw_tail)
                });
                if next_tail.is_none() {
                    self.blocked = true;
                    if !pass.cut {
                        self.read_failed = true;
                        collector.read_failure(KIND, self.key.clone());
                    }
                }
                *tail = next_tail;
                self.read = read;
            }
            _ => {}
        }
    }
    fn signatures(&self, scratch: &mut Vec<u8>, mut visit: impl FnMut(Signature)) -> bool {
        if let Some(saved) = &self.saved {
            if saved.signatures(scratch).is_none() {
                return false;
            }
            for &id in scratch.as_chunks::<4>().0 {
                visit(id);
            }
        }
        if let Some(read) = &self.read {
            for &id in &read.signatures {
                visit(id);
            }
        }
        true
    }

    fn confirm(&self, collector: &mut Collector) {
        if let Some(saved) = &self.saved {
            collector.set_pending(KIND, &self.key, |print| {
                print.grok_turns = Some(Arc::clone(&saved.record))
            });
        }
        collector.confirm_file(KIND, &self.key);
    }
}

fn roots(entries: &[Entry]) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..entries.len()).collect();
    let mut ranks = vec![0_u8; parent.len()];
    let mut active: Vec<_> = entries.iter().map(|entry| entry.dirty).collect();
    for (index, entry) in entries.iter().enumerate() {
        if let Location::Retired {
            legacy_peer: Some(peer),
        } = entry.place
        {
            join(&mut parent, &mut ranks, index, peer);
            active[peer] = true;
        }
    }
    let mut claims: HashMap<Signature, usize> = HashMap::new();
    let mut scratch = Vec::new();
    for (index, entry) in entries.iter().enumerate().filter(|(index, _)| active[*index]) {
        if !entry.signatures(&mut scratch, |id| {
            if let Some(other) = claims.insert(id, index) {
                join(&mut parent, &mut ranks, index, other);
            }
        }) {
            return vec![0; entries.len()];
        }
    }
    loop {
        let mut added = false;
        for (index, entry) in entries.iter().enumerate().filter(|(_, item)| !item.dirty) {
            if active[index] {
                continue;
            }
            let mut intersects = false;
            if !entry.signatures(&mut scratch, |id| intersects |= claims.contains_key(&id)) {
                return vec![0; entries.len()];
            }
            if intersects {
                active[index] = true;
                added = true;
                entry.signatures(&mut scratch, |id| {
                    if let Some(other) = claims.insert(id, index) {
                        join(&mut parent, &mut ranks, index, other);
                    }
                });
            }
        }
        if !added {
            break;
        }
    }
    (0..parent.len()).map(|index| root(&mut parent, index)).collect()
}

fn legacy_prior_eligible(prior: &crate::prior::PriorPrint) -> bool {
    prior.has_newest_usage_key() && prior.read_through().is_none() && !prior.unread_usage() && !prior.grok_recheck()
}

fn legacy_prior_hours(prior: &crate::prior::PriorPrint) -> Option<&CompactHash> {
    legacy_prior_eligible(prior)
        .then(|| prior.grok_legacy_hours())
        .flatten()
}

fn legacy_mtime_matches(prior: &crate::prior::PriorPrint, revision: FileRevision) -> bool {
    let legacy_ms = (((revision.modified_ns / 1_000_000_000) as f64
        + (revision.modified_ns % 1_000_000_000) as f64 * 1e-9)
        * 1000.0) as i64;
    prior.mtime_ms() == Some(revision.mtime_ms()) || prior.mtime_ms() == Some(legacy_ms)
}

fn raw_r78_member_unchanged(prior: &crate::prior::PriorPrint, session: &Session, member: &ReadMember) -> bool {
    if !legacy_prior_eligible(prior) || prior.grok_legacy_hours().is_some() || prior.extra("writeTimeProof").is_some() {
        return false;
    }
    let Some(revision) = session.revision else {
        return false;
    };
    let Some((head, tail)) = member.raw_edges else {
        return false;
    };
    prior.size() == Some(revision.size)
        && legacy_mtime_matches(prior, revision)
        && prior.head_eq_hash(&CompactHash::Sha256(head))
        && prior.tail_eq_hash(&CompactHash::Sha256(tail))
}

fn turns_legacy_hours<'a>(turns: &'a [Turn], seen: &mut HashSet<&'a str>, collector: &Collector) -> LegacyHours {
    let mut hours = LegacyHours::default();
    for turn in turns {
        if !seen.insert(turn.id.as_str()) || turn.at < collector.min_date_ms {
            continue;
        }
        if let Some(hour) = util::hour_label(turn.at, collector.now_ms) {
            for part in &turn.parts {
                hours.push(
                    &hour,
                    &part.model,
                    part.tokens,
                    1,
                    part.cost,
                    part.stamped || part.cost > 0.0,
                );
            }
        }
    }
    hours
}

fn legacy_group_hours_unchanged(
    entry_index: usize,
    entries: &[Entry],
    sessions: &[Session],
    groups: &[Group],
    collector: &Collector,
) -> bool {
    let entry = &entries[entry_index];
    let Location::Present { group, .. } = entry.place else {
        return false;
    };
    let family = &groups[group];
    if entry.saved.is_some() || entry.unsound() {
        return false;
    }
    let Some(read) = &entry.read else { return false };
    if read.incomplete() || read.members.len() != family.members.len() {
        return false;
    }
    let legacy_peers: Vec<&str> = entries
        .iter()
        .filter_map(|other| match other.place {
            Location::Retired {
                legacy_peer: Some(peer),
            } if peer == entry_index => Some(other.key.as_str()),
            _ => None,
        })
        .collect();
    if legacy_peers.is_empty() {
        let Some(prior) = collector.prior_print(KIND, &entry.key) else {
            return false;
        };
        if let Some(expected) = legacy_prior_hours(prior) {
            let mut seen = HashSet::new();
            let mut hours = LegacyHours::default();
            for member in &read.members {
                for turn in &member.turns {
                    if !seen.insert(turn.id.as_str()) || turn.at < collector.min_date_ms {
                        continue;
                    }
                    if let Some(hour) = util::hour_label(turn.at, collector.now_ms) {
                        for part in &turn.parts {
                            hours.push(
                                &hour,
                                &part.model,
                                part.tokens,
                                1,
                                part.cost,
                                part.stamped || part.cost > 0.0,
                            );
                        }
                    }
                }
            }
            return expected.eq_str(&hours.digest());
        }
        return family.members.len() == 1
            && raw_r78_member_unchanged(prior, &sessions[read.members[0].index], &read.members[0]);
    }
    let orphan_peers = family.orphan && collector.prior_print(KIND, &entry.key).is_none();
    let expected_peers = if orphan_peers {
        family.members.len()
    } else {
        family.members.len().saturating_sub(1)
    };
    if expected_peers == 0 || legacy_peers.len() != expected_peers {
        return false;
    }
    let peer_keys: HashSet<&str> = legacy_peers.into_iter().collect();
    let mut seen = HashSet::new();
    for (position, member) in read.members.iter().enumerate() {
        let key = if position == 0 && !orphan_peers {
            entry.key.clone()
        } else {
            let key = filekey(&sessions[member.index].usage);
            if !peer_keys.contains(key.as_str()) {
                return false;
            }
            key
        };
        let Some(prior) = collector.prior_print(KIND, &key) else {
            return false;
        };
        if let Some(expected) = legacy_prior_hours(prior) {
            let hours = turns_legacy_hours(&member.turns, &mut seen, collector);
            if expected.eq_str(&hours.digest()) {
                continue;
            }
            if position > 0 {
                let mut own_seen = HashSet::new();
                let own_hours = turns_legacy_hours(&member.turns, &mut own_seen, collector);
                if expected.eq_str(&own_hours.digest()) {
                    continue;
                }
            }
            return false;
        }
        if !raw_r78_member_unchanged(prior, &sessions[member.index], member) {
            return false;
        }
    }
    true
}

fn scope_opaque_retirement(
    roots: &mut [usize],
    entries: &[Entry],
    sessions: &[Session],
    groups: &[Group],
    collector: &Collector,
) -> (HashSet<usize>, Option<usize>) {
    let Some(offset) = entries[groups.len()..]
        .iter()
        .position(|entry| matches!(entry.place, Location::Retired { legacy_peer: None }) && entry.saved.is_none())
    else {
        return (HashSet::new(), None);
    };
    let retired = roots[groups.len() + offset];
    let mut components: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, &root) in roots.iter().enumerate() {
        components.entry(root).or_default().push(index);
    }
    let mut preserved = HashSet::new();
    for indices in components.into_values() {
        if indices.iter().all(|&index| !entries[index].dirty) {
            continue;
        }
        let index_set: HashSet<usize> = indices.iter().copied().collect();
        if indices.iter().all(|&index| match entries[index].place {
            Location::Retired {
                legacy_peer: Some(peer),
            } => index_set.contains(&peer),
            _ => legacy_group_hours_unchanged(index, entries, sessions, groups, collector),
        }) && distinct_file_turns(entries, &indices)
        {
            preserved.extend(indices);
            continue;
        }
        for index in indices {
            roots[index] = retired;
        }
    }
    (preserved, Some(retired))
}

fn distinct_file_turns(entries: &[Entry], indices: &[usize]) -> bool {
    let present: Vec<usize> = indices
        .iter()
        .copied()
        .filter(|&index| matches!(entries[index].place, Location::Present { .. }))
        .collect();
    if present.len() <= 1 {
        return true;
    }
    let mut seen = HashSet::new();
    present.iter().all(|&index| {
        entries[index]
            .read
            .as_ref()
            .is_some_and(|read| read.turn_ids().all(|id| seen.insert(id)))
    })
}
fn root(parent: &mut [usize], mut index: usize) -> usize {
    while parent[index] != index {
        parent[index] = parent[parent[index]];
        index = parent[index];
    }
    index
}

fn join(parent: &mut [usize], ranks: &mut [u8], left: usize, right: usize) {
    let (mut left, mut right) = (root(parent, left), root(parent, right));
    if left == right {
        return;
    }
    if ranks[left] < ranks[right] {
        std::mem::swap(&mut left, &mut right);
    }
    parent[right] = left;
    if ranks[left] == ranks[right] {
        ranks[left] += 1;
    }
}

fn ar40_read_tier(had_prior: bool, settled: bool, unchanged_saved: bool) -> u8 {
    if !had_prior {
        0
    } else if unchanged_saved {
        3
    } else if !settled {
        1
    } else {
        2
    }
}

fn gap_read_tier(
    group: &Group,
    had_prior: bool,
    complete_saved: bool,
    likely_unchanged_legacy: bool,
    file_limit: usize,
) -> u8 {
    if group.members.len() > file_limit {
        return 6;
    }
    let legacy = had_prior && !complete_saved;
    if !group.orphan {
        if legacy && group.members.len() > 1 {
            0
        } else if likely_unchanged_legacy {
            1
        } else {
            3
        }
    } else if likely_unchanged_legacy {
        2
    } else if legacy {
        4
    } else {
        5
    }
}

fn present(collector: &mut Collector, pass: &mut Pass, sessions: &[Session], groups: &[Group]) -> Vec<Entry> {
    groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let key = filekey(&group.usage);
            let prior = collector.prior_print(KIND, &key);
            let had_prior = prior.is_some();
            let saved = prior.and_then(|prior| Saved::read(prior.grok_turns()?));
            let prior_unread = prior.is_some_and(crate::prior::PriorPrint::unread_usage);
            let deps = group_deps(collector, sessions, &group.members);
            let Some(revision) = sessions[group.members[0]].revision else {
                collector.read_failure(KIND, key.clone());
                return Entry {
                    key,
                    place: Location::Present {
                        group: index,
                        tail: None,
                        deps: None,
                    },
                    saved,
                    had_prior,
                    prior_unread,
                    unchanged_saved: false,
                    likely_unchanged_legacy: false,
                    dirty: true,
                    blocked: true,
                    read_failed: true,
                    read: None,
                };
            };
            let Some(deps) = deps else {
                collector.read_failure(KIND, key.clone());
                return Entry {
                    key,
                    place: Location::Present {
                        group: index,
                        tail: None,
                        deps: None,
                    },
                    saved,
                    had_prior,
                    prior_unread,
                    unchanged_saved: false,
                    likely_unchanged_legacy: false,
                    dirty: true,
                    blocked: true,
                    read_failed: true,
                    read: None,
                };
            };
            let matching_prior = prior.filter(|prior| prior.head_eq(&deps));
            let likely_unchanged_legacy = saved.is_none()
                && prior.is_some_and(|prior| {
                    legacy_prior_eligible(prior)
                        && (prior.head_eq(&deps)
                            || (prior.extra("writeTimeProof").is_none()
                                && prior.size() == Some(revision.size)
                                && legacy_mtime_matches(prior, revision)))
                });
            let clock = util::WriteTimeProof::from_grok_prior(matching_prior, pass.observed);
            let settled = proved_by_revision(sessions, &group.members, pass.observed);
            let phase = clock.as_ref().and_then(content_phase);
            let check_content = !settled || phase.is_some_and(|(settled, _)| !settled);
            if check_content {
                let unchanged_saved = saved.is_some()
                    && !prior_unread
                    && matching_prior.is_some_and(|prior| {
                        prior.has_newest_usage_key() && !prior.grok_recheck() && prior.read_through().is_none()
                    });
                return Entry {
                    key,
                    place: Location::Present {
                        group: index,
                        tail: None,
                        deps: Some(deps),
                    },
                    saved,
                    had_prior,
                    prior_unread,
                    unchanged_saved,
                    likely_unchanged_legacy,
                    dirty: true,
                    blocked: false,
                    read_failed: false,
                    read: None,
                };
            }
            let raw_tail = phase.map_or_else(|| deps.clone(), |(_, digest)| digest.to_owned());
            let mut print = util::Print::plain(
                revision.size,
                revision.mtime_ms(),
                deps,
                effective_tail(&raw_tail, saved.as_ref().map_or("-", Saved::stamp)),
            );
            print.write_time_proof = clock;
            let first = &sessions[group.members[0]];
            let dirty = collector.note_grok_file(&first.usage, key.clone(), print).is_some()
                || saved.is_none()
                || prior_unread
                || collector.evidence_backfill(KIND, &key);
            let tail = collector.is_pending(KIND, &key).then_some(raw_tail);
            let read_failed = tail.is_none();
            if read_failed {
                collector.read_failure(KIND, key.clone());
            }
            Entry {
                key,
                place: Location::Present {
                    group: index,
                    tail,
                    deps: None,
                },
                saved,
                had_prior,
                prior_unread,
                unchanged_saved: false,
                likely_unchanged_legacy,
                dirty,
                blocked: read_failed,
                read_failed,
                read: None,
            }
        })
        .collect()
}
fn include_retired(collector: &Collector, entries: &mut Vec<Entry>, blocked: bool) {
    let Some(prior) = collector.prior_kind(KIND) else {
        return;
    };
    if entries.iter().filter(|entry| entry.had_prior).count() == prior.len() {
        return;
    }
    let keys: HashSet<_> = entries.iter().map(|entry| entry.key.as_str()).collect();
    let retired: Vec<_> = prior
        .iter()
        .filter(|(_, prior)| !crate::evidence::is_tombstone(prior))
        .filter_map(|(key, prior)| {
            let key = key.to_hex_string();
            (!keys.contains(key.as_str())).then(|| Entry {
                key,
                place: Location::Retired { legacy_peer: None },
                saved: prior.grok_turns().and_then(Saved::read),
                had_prior: true,
                prior_unread: prior.unread_usage(),
                unchanged_saved: false,
                likely_unchanged_legacy: false,
                dirty: true,
                blocked,
                read_failed: false,
                read: None,
            })
        })
        .collect();
    entries.extend(retired);
}

fn scope_legacy_retirements(collector: &Collector, entries: &mut [Entry], sessions: &[Session], groups: &[Group]) {
    let needs_scope = |entry: &Entry| matches!(entry.place, Location::Retired { .. }) && entry.saved.is_none();
    if !entries[groups.len()..].iter().any(needs_scope) {
        return;
    }
    let mut peers = HashMap::new();
    for (index, group) in groups.iter().enumerate() {
        for &member in &group.members {
            let path = &sessions[member].usage;
            if *path != group.usage {
                peers.insert(filekey(path), (index, true));
            }
        }
    }
    for (index, entry) in entries.iter().enumerate() {
        if let Location::Loose(session) = entry.place {
            peers.insert(filekey(&sessions[session].usage), (index, false));
        }
    }
    let mut touched_peers = Vec::new();
    for index in 0..entries.len() {
        if needs_scope(&entries[index])
            && let Some(&(peer, member)) = peers.get(&entries[index].key)
        {
            entries[index].place = Location::Retired {
                legacy_peer: Some(peer),
            };
            entries[index].blocked = !member;
            if member {
                entries[peer].had_prior = true;
                entries[peer].dirty = true;
                touched_peers.push(peer);
            }
        }
    }
    for peer in touched_peers {
        if entries[peer].saved.is_some()
            || !groups[peer].orphan
            || collector.prior_print(KIND, &entries[peer].key).is_some()
        {
            continue;
        }
        entries[peer].likely_unchanged_legacy = groups[peer].members.iter().all(|&member| {
            let session = &sessions[member];
            let Some(revision) = session.revision else {
                return false;
            };
            let key = filekey(&session.usage);
            collector.prior_print(KIND, &key).is_some_and(|prior| {
                legacy_prior_eligible(prior)
                    && prior.extra("writeTimeProof").is_none()
                    && prior.size() == Some(revision.size)
                    && legacy_mtime_matches(prior, revision)
            })
        });
    }
}

fn inventory(collector: &mut Collector, pass: &mut Pass, root: &Path) -> Vec<Session> {
    let mut sessions = host_sessions(collector, pass, &root.join("agent-host/sessions"));
    sessions.extend(shell_sessions(collector, pass, &root.join("sessions")));
    sessions.sort_by(|a, b| a.usage.cmp(&b.usage));
    unmark_fork_cycles(&mut sessions);
    let counts = sessions
        .iter()
        .filter_map(|session| session.revision)
        .fold((0, 0), |(files, newest), revision| {
            (files + 1, newest.max(revision.mtime_ms()))
        });
    collector
        .root_counts
        .insert((KIND.to_owned(), util::realpath(root)), counts);
    sessions
}

fn include_loose(collector: &mut Collector, pass: &mut Pass, entries: &mut Vec<Entry>, sessions: &[Session]) {
    for (index, session) in sessions.iter().enumerate().filter(|(_, session)| !session.mark_known) {
        pass.doubt();
        let key = filekey(&session.usage);
        collector.read_failure(KIND, key.clone());
        let read = if pass.halt(collector) {
            pass.note_limit(collector);
            None
        } else if let Loaded::Turns(turns, unread) = load(pass, session, None, None) {
            Some(ReadGroup {
                signatures: turns.iter().map(|turn| signature(&turn.id)).collect(),
                members: Vec::new(),
                missing: unread,
                failed: unread,
                content: None,
            })
        } else {
            None
        };
        let prior = collector.prior_print(KIND, &key);
        entries.push(Entry {
            key,
            place: Location::Loose(index),
            saved: prior.and_then(|prior| Saved::read(prior.grok_turns()?)),
            had_prior: prior.is_some(),
            prior_unread: prior.is_some_and(crate::prior::PriorPrint::unread_usage),
            unchanged_saved: false,
            likely_unchanged_legacy: false,
            dirty: true,
            blocked: true,
            read_failed: true,
            read,
        });
    }
}

struct Snapshot<'a> {
    sessions: &'a [Session],
    groups: &'a [Group],
    entries: &'a mut [Entry],
}

struct Replacement<'a> {
    entry: &'a Entry,
    excluded: HashSet<&'a str>,
    stamp: String,
    topology: String,
    tail: String,
    changes_fork_owner: bool,
    changes_rows: bool,
}

impl Snapshot<'_> {
    fn write_unit(&mut self, collector: &mut Collector, pass: &mut Pass, entries: &[usize]) {
        self.apply_unit(collector, pass, entries);
        for &at in entries {
            self.entries[at].read = None;
        }
    }

    fn apply_unit(&mut self, collector: &mut Collector, pass: &mut Pass, entries: &[usize]) {
        if entries.iter().all(|&at| !self.entries[at].dirty) {
            for &at in entries {
                self.entries[at].confirm(collector);
            }
            return;
        }
        for &at in entries {
            self.entries[at].read(collector, pass, self.sessions, self.groups);
        }
        if entries.iter().any(|&at| {
            let entry = &self.entries[at];
            entry.unsound() || matches!(entry.place, Location::Present { .. }) && entry.read.is_none()
        }) {
            self.defer(collector, pass, entries);
            return;
        }
        let retired: Vec<_> = entries
            .iter()
            .map(|&at| &self.entries[at])
            .filter(|entry| matches!(entry.place, Location::Retired { .. }))
            .map(|entry| entry.key.clone())
            .collect();
        let mut groups: Vec<_> = entries
            .iter()
            .map(|&at| &self.entries[at])
            .filter_map(|entry| {
                let Location::Present { group, .. } = entry.place else {
                    return None;
                };
                Some((self.groups[group].orphan, group, entry))
            })
            .collect();
        groups.sort_unstable_by_key(|&(orphan, group, _)| (orphan, group));
        let mut owned = HashSet::new();
        let mut replacements = Vec::new();
        for (_, group, entry) in groups {
            let read = entry.read.as_ref().expect("group read");
            let excluded = read.turn_ids().filter(|id| owned.contains(id)).collect();
            owned.extend(read.turn_ids());
            let stamp = exclusion_stamp(&excluded);
            if entry.dirty || entry.prior_unread || entry.saved.as_ref().is_none_or(|saved| saved.stamp() != stamp) {
                let Location::Present { tail: Some(base), .. } = &entry.place else {
                    unreachable!()
                };
                let tail = effective_tail(base, &stamp);
                let group = &self.groups[group];
                let topology = topology_stamp(self.sessions, group);
                let prior = collector.prior_print(KIND, &entry.key);
                let changes_fork_owner = prior.is_some_and(|prior| {
                    !prior.tail_eq(&tail)
                        && (group.members.len() > 1
                            || entry.saved.as_ref().is_none_or(|saved| saved.topology() != topology))
                });
                let changes_rows = prior.is_none_or(|prior| {
                    !prior.tail_eq(&tail)
                        || !prior.has_newest_usage_key()
                        || prior.grok_recheck()
                        || prior.read_through().is_some()
                });
                replacements.push(Replacement {
                    entry,
                    excluded,
                    stamp,
                    topology,
                    tail,
                    changes_fork_owner,
                    changes_rows,
                });
            } else {
                entry.confirm(collector);
            }
        }
        let atomic = !retired.is_empty()
            || replacements.iter().any(|replacement| replacement.changes_fork_owner)
            || replacements
                .iter()
                .filter(|replacement| replacement.changes_rows)
                .nth(1)
                .is_some()
                && entries.iter().any(|&at| self.entries[at].had_prior);
        self.land(collector, pass, replacements, retired, atomic);
    }

    fn defer(&self, collector: &mut Collector, pass: &mut Pass, entries: &[usize]) {
        pass.doubt();
        for &at in entries {
            collector.reopen_file(KIND, &self.entries[at].key);
        }
    }

    fn land(
        &self,
        collector: &mut Collector,
        pass: &mut Pass,
        replacements: Vec<Replacement<'_>>,
        retired: Vec<String>,
        atomic: bool,
    ) {
        collector.grok_atomic_rows = atomic;
        let mut fresh = Vec::new();
        let mut delivered = true;
        for Replacement {
            entry,
            excluded,
            stamp,
            topology,
            tail,
            ..
        } in replacements
        {
            let read = entry.read.as_ref().expect("group read");
            let saved = Saved::new(&read.signatures, &stamp, &topology);
            collector.set_pending(KIND, &entry.key, |print| {
                print.tail = tail;
                print.grok_turns = Some(saved.record);
            });
            deliver(
                collector,
                pass,
                entry.key.clone(),
                &read.members(self.sessions),
                &excluded,
            );
            delivered &= collector
                .fresh
                .get(KIND)
                .is_some_and(|prints| prints.contains_key(&entry.key));
            fresh.push(entry.key.clone());
        }
        collector.grok_atomic_rows = false;
        if atomic {
            if !delivered {
                collector.drop_file_rows(&fresh.iter().cloned().collect());
                for key in fresh {
                    collector.reopen_file(KIND, &key);
                }
                pass.doubt();
                return;
            }
            collector.record_grok_ownership_move(fresh, retired);
        }
    }
}

impl Entry {
    fn unsound(&self) -> bool {
        self.blocked
            || self
                .read
                .as_ref()
                .is_some_and(|read| read.missing || self.had_prior && read.incomplete())
    }
}

fn protect_unverified_topology(
    entries: &mut [Entry],
    sessions: &[Session],
    groups: &[Group],
    pass: &Pass,
    collector: &Collector,
) -> bool {
    let mut blind_non_orphan_folders = HashSet::new();
    let mut blind_legacy_orphan_folders = HashSet::new();
    let mut first_blind_orphan: HashMap<&Path, usize> = HashMap::new();
    let mut loose_folders = HashSet::new();
    let mut loose_failure_folders = HashSet::new();
    let mut failed_opaque_folders = HashSet::new();
    let mut legacy_fork_folders = HashSet::new();
    for entry in entries.iter() {
        match entry.place {
            Location::Loose(index) => {
                if let Some(folder) = sessions[index].dir.parent() {
                    loose_folders.insert(folder);
                    loose_failure_folders.insert(folder);
                    if !entry.has_complete_saved() && entry.read.as_ref().is_none_or(ReadGroup::incomplete) {
                        blind_non_orphan_folders.insert(folder);
                    }
                }
            }
            Location::Present { group, .. }
                if entry.blocked || entry.read.as_ref().map_or(entry.dirty, ReadGroup::incomplete) =>
            {
                let family = &groups[group];
                let folder = family.folder.as_path();
                let complete_saved = entry.has_complete_saved();
                let failed =
                    entry.read_failed || entry.read.as_ref().is_some_and(|read| read.failed || read.has_unread());
                if entry.had_prior && entry.saved.is_none() && failed {
                    failed_opaque_folders.insert(folder);
                }
                let loose = !entry.had_prior
                    || entry.prior_unread
                    || entry
                        .saved
                        .as_ref()
                        .is_some_and(|saved| saved.topology() != topology_stamp(sessions, family))
                    || (!complete_saved && (family.orphan || family.members.len() > 1));
                if loose {
                    loose_folders.insert(folder);
                    if failed {
                        loose_failure_folders.insert(folder);
                    }
                }
                if !complete_saved {
                    if family.orphan {
                        first_blind_orphan
                            .entry(folder)
                            .and_modify(|first| *first = (*first).min(group))
                            .or_insert(group);
                        if entry.had_prior {
                            blind_legacy_orphan_folders.insert(folder);
                        }
                    } else {
                        blind_non_orphan_folders.insert(folder);
                    }
                    if entry.had_prior && (family.orphan || family.members.len() > 1) {
                        legacy_fork_folders.insert(folder);
                    }
                }
            }
            _ => {}
        }
    }
    if pass.inventory_complete
        && blind_non_orphan_folders.is_empty()
        && first_blind_orphan.is_empty()
        && loose_folders.is_empty()
        && failed_opaque_folders.is_empty()
    {
        return false;
    }
    let has_retired = entries
        .iter()
        .any(|entry| matches!(entry.place, Location::Retired { .. }));
    let unchanged_legacy: HashSet<usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            (entry.dirty
                && entry.saved.is_none()
                && legacy_group_hours_unchanged(index, entries, sessions, groups, collector))
            .then_some(index)
        })
        .collect();
    let affected_groups: HashSet<_> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let Location::Present { group, .. } = entry.place else {
                return None;
            };
            let family = &groups[group];
            let folder = family.folder.as_path();
            if !entry.had_prior {
                return None;
            }
            let affected = if entry.prior_unread {
                !pass.inventory_complete || loose_folders.contains(folder)
            } else {
                match &entry.saved {
                    Some(saved) => {
                        (!pass.inventory_complete || loose_folders.contains(folder))
                            && saved.topology() != topology_stamp(sessions, family)
                    }
                    None => {
                        !unchanged_legacy.contains(&index)
                            && (!pass.inventory_complete || loose_failure_folders.contains(folder))
                    }
                }
            };
            affected.then_some(group)
        })
        .collect();
    let affected_folders: HashSet<_> = affected_groups
        .iter()
        .map(|&group| groups[group].folder.as_path())
        .collect();
    for (index, entry) in entries.iter_mut().enumerate() {
        let Location::Present { group, .. } = entry.place else {
            let block_retired = match entry.place {
                Location::Retired {
                    legacy_peer: Some(peer),
                } => !unchanged_legacy.contains(&peer),
                Location::Retired { legacy_peer: None } => true,
                _ => false,
            };
            if block_retired && !loose_folders.is_empty() {
                entry.blocked = true;
            }
            continue;
        };
        let family = &groups[group];
        let folder = family.folder.as_path();
        let orphan_waits = family.orphan
            && !unchanged_legacy.contains(&index)
            && (blind_non_orphan_folders.contains(folder)
                || blind_legacy_orphan_folders.contains(folder)
                || first_blind_orphan.get(folder).is_some_and(|&first| first < group));
        if orphan_waits && !entry.has_complete_saved() {
            entry.read = None;
        }
        let separated_unverified = !entry.had_prior
            && (failed_opaque_folders.contains(folder)
                || (has_retired || affected_folders.contains(folder))
                    && entry.read.as_ref().is_none_or(ReadGroup::incomplete));
        let legacy_fork_waits =
            entry.dirty && legacy_fork_folders.contains(folder) && !unchanged_legacy.contains(&index);
        if affected_groups.contains(&group) || separated_unverified || orphan_waits || legacy_fork_waits {
            entry.blocked = true;
            entry.dirty = true;
        }
    }
    !pass.inventory_complete || !loose_folders.is_empty()
}

pub(super) fn read_all(collector: &mut Collector, pass: &mut Pass, home: &Path, env: &Env) -> &'static str {
    let (root, origin) = grok_home(home, env);
    collector.note_root(KIND, &root, origin);
    let Some(root) = collector
        .reachable_dirs(KIND, std::slice::from_ref(&root))
        .into_iter()
        .next()
    else {
        return "not_installed";
    };
    let sessions = inventory(collector, pass, &root);
    let groups = groups(&sessions);
    let mut entries = present(collector, pass, &sessions, &groups);
    include_retired(
        collector,
        &mut entries,
        !pass.inventory_complete || sessions.iter().any(|session| !session.mark_known),
    );
    include_loose(collector, pass, &mut entries, &sessions);
    scope_legacy_retirements(collector, &mut entries, &sessions, &groups);
    let dirty = entries.iter().any(|entry| entry.dirty);
    if !dirty {
        for entry in &entries {
            entry.confirm(collector);
        }
        return "ok";
    }
    let has_opaque_retired = entries[groups.len()..]
        .iter()
        .any(|entry| matches!(entry.place, Location::Retired { legacy_peer: None }) && entry.saved.is_none());
    let gap_folders: HashSet<&Path> = entries
        .iter()
        .filter_map(|entry| {
            let Location::Present { group, .. } = entry.place else {
                return None;
            };
            let family = &groups[group];
            let gap_group = family.orphan && (entry.dirty || !entry.has_complete_saved())
                || entry.had_prior && !entry.has_complete_saved() && family.members.len() > 1;
            gap_group.then_some(family.folder.as_path())
        })
        .collect();
    let limit = pass.file_limit();
    let mut deferred_unchanged_saved = Vec::new();
    let mut dirty_order: Vec<(u8, usize, usize)> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let Location::Present { group, ref tail, .. } = entry.place else {
            continue;
        };
        if !entry.dirty || entry.blocked || entry.read.is_some() {
            continue;
        }
        let family = &groups[group];
        let gap_mode = has_opaque_retired || gap_folders.contains(family.folder.as_path());
        if gap_mode && entry.unchanged_saved {
            deferred_unchanged_saved.push((group, index));
            continue;
        }
        let tier = if gap_mode {
            gap_read_tier(
                family,
                entry.had_prior,
                entry.has_complete_saved(),
                entry.likely_unchanged_legacy,
                limit,
            )
        } else {
            ar40_read_tier(entry.had_prior, tail.is_some(), entry.unchanged_saved)
        };
        dirty_order.push((tier, group, index));
    }
    dirty_order.sort_unstable_by_key(|&(tier, group, _)| (tier, group));
    for (_, _, index) in dirty_order {
        entries[index].read(collector, pass, &sessions, &groups);
        if pass.cut {
            break;
        }
    }
    if !deferred_unchanged_saved.is_empty() && !pass.cut {
        let mut active_sigs = HashSet::new();
        for entry in &entries {
            if let Some(read) = &entry.read {
                active_sigs.extend(read.signatures.iter().copied());
            }
        }
        let mut scratch = Vec::new();
        deferred_unchanged_saved.sort_unstable_by_key(|&(group, index)| {
            let mut matches = false;
            if !active_sigs.is_empty() {
                let _ = entries[index].signatures(&mut scratch, |sig| {
                    matches |= active_sigs.contains(&sig);
                });
            }
            (!matches, groups[group].members.len() > limit, group)
        });
        for (_, index) in deferred_unchanged_saved {
            entries[index].read(collector, pass, &sessions, &groups);
            if pass.cut {
                break;
            }
        }
    }
    for entry in &mut entries {
        if matches!(entry.place, Location::Present { tail: None, .. }) && !entry.blocked {
            entry.blocked = true;
            pass.doubt();
        }
    }
    collector.grok_uncertain_inventory = protect_unverified_topology(&mut entries, &sessions, &groups, pass, collector);
    let mut parent = roots(&entries);
    let (preserved, opaque_retired) = scope_opaque_retirement(&mut parent, &entries, &sessions, &groups, collector);
    if let Some(retired_root) = opaque_retired {
        let can_prepare = parent
            .iter()
            .enumerate()
            .filter(|&(index, &root)| root == retired_root && !preserved.contains(&index))
            .all(|(index, _)| {
                let entry = &entries[index];
                !entry.unsound()
                    && (!matches!(entry.place, Location::Present { .. }) || entry.read.is_some() || !entry.dirty)
            });
        if can_prepare {
            let to_read: Vec<usize> = parent
                .iter()
                .enumerate()
                .filter_map(|(index, &root)| {
                    (root == retired_root
                        && !preserved.contains(&index)
                        && matches!(entries[index].place, Location::Present { .. })
                        && entries[index].read.is_none())
                    .then_some(index)
                })
                .collect();
            for index in to_read {
                entries[index].read(collector, pass, &sessions, &groups);
                if pass.cut {
                    break;
                }
            }
        }
    }
    let retired_ready = opaque_retired.is_some_and(|retired_root| {
        parent
            .iter()
            .enumerate()
            .filter(|&(index, &root)| root == retired_root && !preserved.contains(&index))
            .all(|(index, _)| {
                let entry = &entries[index];
                !entry.unsound() && (!matches!(entry.place, Location::Present { .. }) || entry.read.is_some())
            })
    });
    let mut units: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (entry, root) in parent.into_iter().enumerate() {
        if retired_ready && preserved.contains(&entry) {
            pass.doubt();
            collector.reopen_file(KIND, &entries[entry].key);
            entries[entry].read = None;
            continue;
        }
        units.entry(root).or_default().push(entry);
    }
    let mut snapshot = Snapshot {
        sessions: &sessions,
        groups: &groups,
        entries: &mut entries,
    };
    for unit in units.values() {
        snapshot.write_unit(collector, pass, unit);
    }
    "ok"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group_fixture() -> (tempfile::TempDir, PathBuf, Collector, Pass, Vec<Session>, Vec<Group>) {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("agent-host/sessions/session-a");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("usage.json"), br#"{"sessionId":"session-a","turns":[]}"#).unwrap();
        let mut collector = Collector::new(0, 60.0, Map::new());
        let mut pass = Pass::new(MAX_PASS_FILES, MAX_PASS_BYTES);
        let sessions = inventory(&mut collector, &mut pass, home.path());
        let groups = groups(&sessions);
        (home, dir, collector, pass, sessions, groups)
    }

    #[test]
    fn review_neon_h3_an_unsettled_revision_cannot_hide_same_size_content() {
        use std::time::{Duration, SystemTime};

        for future in [false, true] {
            let (home, dir, mut collector, mut pass, mut sessions, mut groups) = group_fixture();
            let path = dir.join("usage.json");
            if future {
                let until = SystemTime::now() + Duration::from_secs(3600);
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_times(std::fs::FileTimes::new().set_modified(until))
                    .unwrap();
                sessions = inventory(&mut collector, &mut pass, home.path());
                groups = super::groups(&sessions);
            }
            let key = filekey(&groups[0].usage);
            let initial = group_print(&mut collector, &mut pass, &sessions, &groups[0], &key)
                .0
                .unwrap();
            std::fs::write(path, br#"{"sessionId":"session-b","turns":[]}"#).unwrap();
            assert!(
                group_print(&mut collector, &mut pass, &sessions, &groups[0], &key)
                    .0
                    .is_none_or(|current| current.tail != initial.tail),
                "an identical observed revision must not mask unsettled contents (future: {future})"
            );
        }
    }

    #[test]
    fn review_neon_h3_a_restamped_workspace_edit_changes_the_group_print() {
        let (home, dir, mut collector, mut pass, _, _) = group_fixture();
        collector.capture_cwd = true;
        let meta = dir.join("meta.json");
        std::fs::write(&meta, br#"{"workspacePaths":["/fixture/one"]}"#).unwrap();
        let original = std::fs::metadata(&meta).unwrap().modified().unwrap();
        let sessions = inventory(&mut collector, &mut pass, home.path());
        let family = groups(&sessions);
        let key = filekey(&family[0].usage);
        let initial = group_print(&mut collector, &mut pass, &sessions, &family[0], &key)
            .0
            .unwrap();
        std::fs::write(&meta, br#"{"workspacePaths":["/fixture/two"]}"#).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&meta)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(original))
            .unwrap();
        let sessions = inventory(&mut collector, &mut pass, home.path());
        let family = groups(&sessions);
        let new = group_print(&mut collector, &mut pass, &sessions, &family[0], &key)
            .0
            .unwrap();
        assert_ne!(
            initial.tail, new.tail,
            "workspace identity must not rely on mtime and length alone"
        );
    }

    #[test]
    fn review_neon_l1_a_written_component_releases_its_read_turns() {
        let (_home, _dir, mut collector, mut pass, sessions, groups) = group_fixture();
        let mut entries = present(&mut collector, &mut pass, &sessions, &groups);
        entries[0].read(&mut collector, &mut pass, &sessions, &groups);
        assert!(entries[0].read.is_some());
        let mut snapshot = Snapshot {
            sessions: &sessions,
            groups: &groups,
            entries: &mut entries,
        };
        snapshot.write_unit(&mut collector, &mut pass, &[0]);
        assert_eq!(collector.fresh[KIND].len(), 1);
        assert!(
            entries[0].read.is_none(),
            "a written unit must drop its parsed data before the next one"
        );
    }
}
