//! What a finished flood means for the rooms, sources and volumes that were there before.

use super::store::{State, common};
use super::work::{Job, Merge, Party, Volume, reaches, seat_towards};
use super::{Chunk, Pending, Rooms, Wait, Who};
use crate::search::{Blocks, Kind, Pos};

/// Sections compared or merged per unit.
const COMPARE: usize = 32;

impl Rooms {
    /// Compares some sections of a volume with what is known there; `true` once all are done.
    pub(super) fn compare(
        &mut self,
        now: i64,
        b: &impl Blocks,
        volume: &mut Volume,
        job: &Job,
    ) -> bool {
        let Volume {
            key,
            found,
            compared,
            shared,
            saved,
            crossed,
            ..
        } = volume;
        let Some(start) = *compared else {
            return true;
        };
        let mut beside = Vec::new();
        for (at, map) in found.members.sections().skip(start).take(COMPARE) {
            self.store
                .overlaps(at, map, |key, cells| count(shared, key, cells));
            for other in &job.done {
                if let Some(theirs) = other.found.members.section(at) {
                    count(crossed, other.key, common(map, theirs));
                }
            }
            if let Some(anchors) = self.anchors.get(&[at[0], at[2]]) {
                for &(p, room) in anchors {
                    if p[1] >> 4 == at[1] && !saved.contains(&room) && found.members.contains(p) {
                        saved.push(room);
                    }
                }
            }
            if !found.capped {
                self.store.index(*key, at, map);
                continue;
            }
            // Sources in walls may stand one block outside the section.
            for [dx, dz] in [[0, 0], [1, 0], [-1, 0], [0, 1], [0, -1]] {
                let low = at[1] << 4;
                let list = self.sources.in_chunk([at[0] + dx, at[2] + dz]);
                let level = |p: &&Pos| (low - 1..=low + 16).contains(&p[1]);
                beside.extend(list.iter().filter(level));
            }
        }
        beside.sort_unstable();
        beside.dedup();
        for p in beside {
            if reaches(b, found, p) {
                self.fail(now, p, job.started);
            }
        }
        let end = start + COMPARE;
        *compared = (end < found.members.sections().len()).then_some(end);
        compared.is_none()
    }

    /// Deals with the earlier volumes that a compared one has cells of: cells belong to one room
    /// only, and the later flood is right about them. `false` if there is more to do.
    pub(super) fn absorb(&mut self, job: &mut Job, volume: &mut Volume) -> bool {
        if let Some(merge) = &mut job.merging {
            for (at, map) in merge.sections.by_ref().take(COMPARE) {
                self.store.unindex(merge.key, [at[0], at[2]]);
                let (fresh, new) = volume.found.members.merge(at, map);
                if new {
                    self.store.index(volume.key, at, &fresh);
                } else {
                    self.store.index_more(volume.key, at, &fresh);
                }
                self.store.overlaps(at, &fresh, |key, cells| {
                    count(&mut volume.shared, key, cells)
                });
            }
            if merge.sections.len() > 0 {
                return false;
            }
            if let Some(merge) = job.merging.take() {
                volume.adopt(merge.found, merge.cells);
            }
        }
        while let Some((key, cells)) = volume.crossed.pop() {
            let Some(i) = job.done.iter().position(|v| v.key == key) else {
                continue;
            };
            if job.done[i].found.capped {
                continue;
            }
            let mut other = job.done.swap_remove(i);
            for saved in std::mem::take(&mut other.saved) {
                if !volume.saved.contains(&saved) {
                    volume.saved.push(saved);
                }
            }
            if volume.found.capped {
                job.torn = true;
                self.retire(other);
            } else if cells == other.found.cells {
                self.retire(other);
            } else {
                // A part of it is cut off again. The two stay one room until the next search, which
                // the change behind this asks for: starting over could go on for ever.
                let members = std::mem::take(&mut other.found.members);
                job.merging = Some(Merge {
                    key,
                    cells: other.found.cells,
                    found: other.found,
                    sections: members.into_sections(),
                });
                return false;
            }
        }
        true
    }

    /// A saved room whose centre has been filled is known by its sources in walls.
    pub(super) fn recognize(&self, b: &impl Blocks, job: &Job, volume: &mut Volume) {
        let Some(&Party {
            who: Who::Saved(key),
            ..
        }) = job.parties.first()
        else {
            return;
        };
        let known = |v: &Volume| v.saved.contains(&key);
        if known(volume) || job.done.iter().any(known) || !volume.shared.is_empty() {
            return;
        }
        if let Some(Pending { room, .. }) = self.pending.get(&key)
            && b.cell(room.center).kind != Kind::Open
            && room
                .sources
                .iter()
                .any(|&p| matches!(seat_towards(b, p, room.center), Some(q) if volume.contains(q)))
        {
            volume.saved.push(key);
        }
    }

    /// Brings the rooms that a volume has run into into the job. If one of them is not all there,
    /// or was not during the flood, returns the chunks to wait for.
    pub(super) fn admit(
        &mut self,
        now: i64,
        b: &impl Blocks,
        job: &mut Job,
        volume: &Volume,
    ) -> Option<Vec<Chunk>> {
        for &(key, _) in &volume.shared {
            let who = Who::Room(key);
            if job.has(who) {
                continue;
            }
            match self.store.state(key) {
                None => {}
                Some(State::Frozen) if volume.found.capped => {
                    self.dirty(key, None, Wait::at(now));
                }
                Some(State::Frozen) => {
                    return self.store.body(key).map(|body| body.missing.clone());
                }
                Some(_) => {
                    // It was not all there when the flood passed: its other cells were missed.
                    let body = self.store.body(key);
                    let missed = volume.found.unloaded.iter().find(|c| {
                        job.loaded.contains(*c) && body.is_some_and(|b| b.members.in_chunk(**c))
                    });
                    if let Some(&chunk) = missed {
                        return Some(vec![chunk]);
                    }
                    self.join(now, job, who);
                }
            }
        }
        if volume.found.capped {
            return None;
        }
        for &key in &volume.saved {
            if let Some(chunk) = self.away(b, key) {
                return Some(vec![chunk]);
            }
            let cells = self.pending.get(&key).map_or(0, |p| p.room.cells);
            if volume.found.cells < cells && !volume.found.unloaded.is_empty() {
                return Some(volume.found.unloaded.clone());
            }
            if !job.has(Who::Saved(key)) {
                self.join(now, job, Who::Saved(key));
            }
        }
        None
    }
}

/// Adds to the count of `key` in a short list.
fn count(list: &mut Vec<(u32, u32)>, key: u32, cells: u32) {
    match list.iter_mut().find(|(k, _)| *k == key) {
        Some((_, sum)) => *sum += cells,
        None if cells > 0 => list.push((key, cells)),
        None => {}
    }
}
