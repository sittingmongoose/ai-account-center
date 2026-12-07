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

fn group_print(
    collector: &mut Collector,
    pass: &mut Pass,
    sessions: &[Session],
    group: &Group,
    key: &str,
) -> (Option<util::Print>, Option<ReadGroup>) {
    let Some(revision) = sessions[group.members[0]].revision else {
        return (None, None);
    };
    let Some(deps) = group_deps(collector, sessions, &group.members) else {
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
        let unit = ReadGroup::read(collector, pass, sessions, group, true);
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
}

struct ReadGroup {
    members: Vec<ReadMember>,
    signatures: Vec<Signature>,
    missing: bool,
    content: Option<String>,
}

impl ReadGroup {
    fn read(
        collector: &mut Collector,
        pass: &mut Pass,
        sessions: &[Session],
        group: &Group,
        prove_contents: bool,
    ) -> Self {
        let mut read = Self {
            members: Vec::with_capacity(group.members.len()),
            signatures: Vec::new(),
            missing: false,
            content: None,
        };
        let mut hash = prove_contents.then(Sha256::new);
        for &index in &group.members {
            let session = &sessions[index];
            if pass.halt(collector) {
                read.missing = true;
                break;
            }
            match load(pass, session, hash.as_mut()) {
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
                    });
                }
                Loaded::Failed | Loaded::Unread => {
                    if session.listed && !pass.cut {
                        collector.read_failure(KIND, filekey(&session.usage));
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

    fn incomplete(&self) -> bool {
        self.missing || self.members.iter().any(|member| member.unread)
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
    Present { group: usize, tail: Option<String> },
    Retired { legacy_peer: Option<usize> },
    Loose(usize),
}

struct Entry {
    key: String,
    place: Location,
    saved: Option<Saved>,
    had_prior: bool,
    dirty: bool,
    blocked: bool,
    read: Option<ReadGroup>,
}

impl Entry {
    fn read(&mut self, collector: &mut Collector, pass: &mut Pass, sessions: &[Session], groups: &[Group]) {
        if let Location::Present { group, tail: Some(_) } = self.place
            && !self.blocked
            && self.read.is_none()
            && !pass.cut
        {
            self.read = Some(ReadGroup::read(collector, pass, sessions, &groups[group], false));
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
        collector.confirm_grok_file(&self.key);
    }
}

fn roots(entries: &[Entry]) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..entries.len()).collect();
    let mut ranks = vec![0_u8; parent.len()];
    let mut active: Vec<_> = entries.iter().map(|entry| entry.dirty).collect();
    for (index, entry) in entries.iter().enumerate() {
        match entry.place {
            Location::Retired {
                legacy_peer: Some(peer),
            } => {
                join(&mut parent, &mut ranks, index, peer);
                active[peer] = true;
            }
            _ => {}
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

fn legacy_hours_unchanged(entry: &Entry, groups: &[Group], collector: &Collector) -> bool {
    let Location::Present { group, .. } = entry.place else {
        return false;
    };
    let family = &groups[group];
    if family.orphan || family.members.len() != 1 || entry.saved.is_some() || entry.unsound() {
        return false;
    }
    let Some(prior) = collector.prior_print(KIND, &entry.key) else {
        return false;
    };
    let Some(expected) = prior.grok_legacy_hours() else {
        return false;
    };
    if !prior.has_newest_usage_key() || prior.read_through().is_some() || prior.unread_usage() || prior.grok_recheck() {
        return false;
    }
    let Some(read) = &entry.read else { return false };
    if read.incomplete() {
        return false;
    }
    let mut hours = LegacyHours::default();
    for turn in read.members.iter().flat_map(|member| &member.turns) {
        if turn.at < collector.min_date_ms {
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
    expected.eq_str(&hours.digest())
}

fn scope_opaque_retirement(
    roots: &mut [usize],
    entries: &[Entry],
    groups: &[Group],
    collector: &Collector,
) -> HashSet<usize> {
    let Some(offset) = entries[groups.len()..]
        .iter()
        .position(|entry| matches!(entry.place, Location::Retired { legacy_peer: None }) && entry.saved.is_none())
    else {
        return HashSet::new();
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
        if indices
            .iter()
            .all(|&index| legacy_hours_unchanged(&entries[index], groups, collector))
            && distinct_file_turns(entries, &indices)
        {
            preserved.extend(indices);
            continue;
        }
        for index in indices {
            roots[index] = retired;
        }
    }
    preserved
}

fn distinct_file_turns(entries: &[Entry], indices: &[usize]) -> bool {
    if indices.len() <= 1 {
        return true;
    }
    let mut seen = HashSet::new();
    indices.iter().all(|&index| {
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

fn present(collector: &mut Collector, pass: &mut Pass, sessions: &[Session], groups: &[Group]) -> Vec<Entry> {
    let mut ordered: Vec<_> = groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let key = filekey(&group.usage);
            let had_prior = collector.prior_print(KIND, &key).is_some();
            (had_prior, index, group, key)
        })
        .collect();
    ordered.sort_unstable_by_key(|&(had_prior, index, _, _)| (had_prior, index));
    let mut entries: Vec<_> = ordered
        .into_iter()
        .map(|(had_prior, index, group, key)| {
            let prior = collector.prior_print(KIND, &key);
            let saved = prior.and_then(|prior| Saved::read(prior.grok_turns()?));
            let mut dirty = true;
            let (print, mut read) = group_print(collector, pass, sessions, group, &key);
            let tail = print.and_then(|mut print| {
                let tail = std::mem::take(&mut print.tail);
                print.tail = effective_tail(&tail, saved.as_ref().map_or("-", Saved::stamp));
                let first = &sessions[group.members[0]];
                dirty = collector.note_grok_file(&first.usage, key.clone(), print).is_some() || saved.is_none();
                collector.is_pending(KIND, &key).then_some(tail)
            });
            if tail.is_none() {
                if !pass.cut {
                    collector.read_failure(KIND, key.clone());
                }
            } else if !had_prior && read.is_none() && !pass.cut {
                read = Some(ReadGroup::read(collector, pass, sessions, group, false));
            }
            (
                index,
                Entry {
                    key,
                    blocked: tail.is_none(),
                    place: Location::Present { group: index, tail },
                    saved,
                    had_prior,
                    dirty,
                    read,
                },
            )
        })
        .collect();
    entries.sort_unstable_by_key(|(index, _)| *index);
    entries.into_iter().map(|(_, entry)| entry).collect()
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
        .filter_map(|(key, prior)| {
            let key = key.to_hex_string();
            (!keys.contains(key.as_str())).then(|| Entry {
                key,
                place: Location::Retired { legacy_peer: None },
                saved: prior.grok_turns().and_then(Saved::read),
                had_prior: true,
                dirty: true,
                blocked,
                read: None,
            })
        })
        .collect();
    entries.extend(retired);
}

fn scope_legacy_retirements(entries: &mut [Entry], sessions: &[Session], groups: &[Group]) {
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
            }
        }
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
            None
        } else if let Loaded::Turns(turns, unread) = load(pass, session, None) {
            Some(ReadGroup {
                signatures: turns.iter().map(|turn| signature(&turn.id)).collect(),
                members: Vec::new(),
                missing: unread,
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
            dirty: true,
            blocked: true,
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
            if entry.dirty || entry.saved.as_ref().is_none_or(|saved| saved.stamp() != stamp) {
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
            collector.grok_replaced_files.extend(retired.iter().cloned());
            collector.grok_moves.push(OwnershipMove { fresh, retired });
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

fn protect_unverified_topology(entries: &mut [Entry], sessions: &[Session], groups: &[Group], pass: &Pass) -> bool {
    let mut blind_folders = HashSet::new();
    let mut loose_folders = HashSet::new();
    let mut legacy_fork_folders = HashSet::new();
    for entry in entries.iter() {
        match entry.place {
            Location::Loose(index) => {
                if let Some(folder) = sessions[index].dir.parent() {
                    loose_folders.insert(folder);
                    if entry.saved.is_none() && entry.read.as_ref().is_none_or(ReadGroup::incomplete) {
                        blind_folders.insert(folder);
                    }
                }
            }
            Location::Present { group, .. }
                if entry.blocked || entry.read.as_ref().map_or(entry.dirty, ReadGroup::incomplete) =>
            {
                let group = &groups[group];
                let folder = group.folder.as_path();
                if !entry.had_prior
                    || entry
                        .saved
                        .as_ref()
                        .is_some_and(|saved| saved.topology() != topology_stamp(sessions, group))
                {
                    loose_folders.insert(folder);
                }
                if entry.saved.is_none() {
                    blind_folders.insert(folder);
                    if entry.had_prior && (group.orphan || group.members.len() > 1) {
                        legacy_fork_folders.insert(folder);
                    }
                }
            }
            _ => {}
        }
    }
    if pass.inventory_complete && blind_folders.is_empty() && loose_folders.is_empty() {
        return false;
    }
    let affected_groups: HashSet<_> = entries
        .iter()
        .filter_map(|entry| {
            let Location::Present { group, .. } = entry.place else {
                return None;
            };
            let family = &groups[group];
            (entry.had_prior
                && (!pass.inventory_complete || loose_folders.contains(family.folder.as_path()))
                && entry
                    .saved
                    .as_ref()
                    .is_none_or(|saved| saved.topology() != topology_stamp(sessions, family)))
            .then_some(group)
        })
        .collect();
    let affected_folders: HashSet<_> = affected_groups
        .iter()
        .map(|&group| groups[group].folder.as_path())
        .collect();
    for entry in entries {
        let Location::Present { group, .. } = entry.place else {
            if matches!(entry.place, Location::Retired { .. }) && !loose_folders.is_empty() {
                entry.blocked = true;
            }
            continue;
        };
        let family = &groups[group];
        let folder = family.folder.as_path();
        let orphan_waits = family.orphan && blind_folders.contains(folder);
        if orphan_waits && entry.saved.is_none() {
            entry.read = None;
        }
        let separated_unverified = !entry.had_prior
            && affected_folders.contains(folder)
            && entry.read.as_ref().is_none_or(ReadGroup::incomplete);
        if affected_groups.contains(&group)
            || separated_unverified
            || orphan_waits
            || entry.dirty && legacy_fork_folders.contains(folder)
        {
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
    scope_legacy_retirements(&mut entries, &sessions, &groups);
    let dirty = entries.iter().any(|entry| entry.dirty);
    if !dirty {
        for entry in &entries {
            entry.confirm(collector);
        }
        return "ok";
    }
    for entry in entries.iter_mut().filter(|entry| entry.dirty) {
        entry.read(collector, pass, &sessions, &groups);
        if pass.cut {
            break;
        }
    }
    collector.grok_uncertain_inventory = protect_unverified_topology(&mut entries, &sessions, &groups, pass);
    let mut parent = roots(&entries);
    let preserved = scope_opaque_retirement(&mut parent, &entries, &groups, collector);
    let mut units: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (entry, root) in parent.into_iter().enumerate() {
        if preserved.contains(&entry) {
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
