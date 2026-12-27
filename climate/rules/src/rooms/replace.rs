//! The end of a job: its volumes take the place of the rooms it was about, all at once, and every
//! source finds a new home.

use super::past::{Memory, extend, left_alone};
use super::sources::HELD_BACK;
use super::store::{Body, Numbers};
use super::work::{Job, Party, Volume, reaches};
use super::{
    Chunk, NOTICEABLE, Notice, Outside, Pending, Place, RECHECK, Room, Rooms, Wait, Who, chunk_of,
};
use crate::away::Away;
use crate::search::{Blocks, Found, FxMap, FxSet, Pos};

/// An old room as a job ends.
struct Old {
    id: u32,
    temp: f32,
    told: f32,
    out: f32,
    memory: Memory,
}

/// A room of the save, brought to the present.
struct Returned {
    from: i64,
    cells: u32,
    away: Away,
}

/// A new room in the making.
struct Part {
    volume: Volume,
    sources: Vec<(Pos, f32)>,
    temp: f32,
    /// The temperature outside.
    out: f32,
    /// The id it inherits and the temperature last told of it.
    known: Option<(u32, f32)>,
    memory: Memory,
}

impl Rooms {
    /// Its volumes take the place of its rooms.
    ///
    /// This is one unit, so that nobody sees half of it. It does not depend on the number of
    /// cells, but it grows with the sources, the new rooms and the blocks changed during the
    /// search: 0.25 to 0.6 ms with 2000 burners and 200 changes.
    pub(super) fn replace(&mut self, now: i64, b: &impl Blocks, outside: &dyn Outside, job: Job) {
        // The temperatures to mix, all of them as of now.
        let mut old: FxMap<u32, Old> = FxMap::default();
        let mut returned: FxMap<u32, Returned> = FxMap::default();
        for party in &job.parties {
            if let Who::Saved(key) = party.who
                && let Some(Pending { room, .. }) = self.pending.get(&key)
            {
                let mut away = left_alone(now, room, &room.fed, outside);
                let (fed, ticks) = (room.fed.clone(), now - room.tick);
                let from = room.past.first().map_or(room.tick, |piece| piece.from);
                let cells = room.cells;
                let mut pieces = room.past.clone();
                extend(&mut pieces, std::mem::take(&mut away.pieces));
                away.pieces = pieces;
                self.charge(&fed, &away.spent, ticks);
                returned.insert(key, Returned { from, cells, away });
            }
            if let Who::Room(key) = party.who {
                self.bring_back(now, key, outside);
            }
            if let Who::Room(key) = party.who
                && let Some((numbers, body)) = self.store.get(key)
            {
                numbers.advance(now, outside);
                let room = &numbers.room;
                old.insert(
                    key,
                    Old {
                        id: room.id,
                        temp: room.temp,
                        told: numbers.told,
                        out: numbers.out,
                        memory: std::mem::take(&mut body.memory),
                    },
                );
            }
        }

        let (capped, whole): (Vec<_>, Vec<_>) = job.done.into_iter().partition(|v| v.found.capped);
        let mut parts: Vec<Part> = Vec::new();
        let mut claimed: FxSet<Pos> = FxSet::default();
        for mut volume in whole {
            volume.shared.retain(|(key, _)| old.contains_key(key));
            // In the world one that is held back is no source.
            let held_back = job.parties.iter().filter_map(|party| match party.who {
                Who::Source(p) if self.supplies.is_held_back(p) => Some((p, HELD_BACK)),
                _ => None,
            });
            let held_back = held_back.filter(|&(p, _)| reaches(b, &volume.found, p));
            let held_back: Vec<_> = held_back.collect();
            let sources: Vec<(Pos, f32)> = std::mem::take(&mut volume.found.sources)
                .into_iter()
                .chain(held_back)
                .filter(|&(p, _)| {
                    let place = self.sources.get(p).map(|s| s.place());
                    // A source between two rooms stays with the one that has it.
                    let taken = matches!(place, Some(Place::Room(key)) if !old.contains_key(&key));
                    let elsewhere =
                        |key| !job.parties.iter().any(|party| party.who == Who::Saved(key));
                    !taken && !claimed.contains(&p) && !self.is_anchor(p, elsewhere)
                })
                .filter({
                    let mut twice = FxSet::default();
                    move |(p, _)| twice.insert(*p)
                })
                // The flood may have seen it before its last change.
                .map(|(p, heat)| (p, self.sources.get(p).map_or(heat, |s| s.heat)))
                .collect();
            let lit = sources.iter().any(|(_, heat)| *heat > 0.0);
            if lit || !volume.shared.is_empty() || !volume.saved.is_empty() {
                claimed.extend(sources.iter().map(|(p, _)| *p));
                let (center, depth_k) = (volume.found.center, depth_k(b, &volume.found));
                let before = volume.shared.first().map(|(key, _)| old[key].out);
                let out = outside.known(center, depth_k).or(before);
                let out = out.unwrap_or_else(|| outside.guess(center, depth_k));
                let temp = mix(&volume, &old, &returned, out);
                let memory = inherit(now, &volume, &old, &returned);
                parts.push(Part {
                    volume,
                    sources,
                    temp,
                    out,
                    known: None,
                    memory,
                });
            } else {
                self.retire(volume);
            }
        }

        let heirs = heirs(&parts);
        for (key, &part) in &heirs {
            parts[part].known = Some((old[key].id, old[key].told));
        }

        let mut orphans = Vec::new();
        for Party { who, .. } in &job.parties {
            match *who {
                Who::Room(key) => {
                    let wait = self.wait_of(*who).copied().flatten();
                    let Some((numbers, mut body)) = self.remove_room(key) else {
                        continue;
                    };
                    if !heirs.contains_key(&key) {
                        self.notices.push(Notice::Gone(numbers.room.id));
                    }
                    let wait = wait.unwrap_or(Wait::at(now));
                    self.late.extend(body.dirt.drain().map(|p| (p, wait)));
                    orphans.append(&mut body.sources);
                }
                Who::Saved(key) => orphans.extend(self.drop_pending(key)),
                Who::Source(_) => {}
            }
        }
        for part in parts {
            self.settle_room(now, b, part, &job.loaded);
        }
        for volume in &capped {
            // Heat unknown here is told later, and must not start the same search again.
            for &(p, _) in &volume.found.sources {
                if self.sources.get(p).is_none() {
                    self.sources.insert(p, 0.0);
                    self.fail(now, p, job.started);
                }
            }
        }
        for p in orphans {
            self.rehome(now, b, p, &capped, job.started);
        }
        if let Some(&Party {
            who: Who::Source(p),
            ..
        }) = job.parties.first()
        {
            if job.torn {
                self.rehome(now, b, p, &capped, job.started);
            } else {
                self.conclude(now, b, p, &capped, job.started);
            }
        }
        self.late.extend(job.changed);
        for volume in capped {
            self.retire(volume);
        }
    }

    /// Puts a new room in place.
    fn settle_room(&mut self, now: i64, b: &impl Blocks, part: Part, loaded: &FxSet<Chunk>) {
        let Part {
            volume:
                Volume {
                    key,
                    found,
                    patched,
                    ..
                },
            sources,
            temp,
            out,
            known,
            mut memory,
        } = part;
        let (id, mut told) = known.unwrap_or_else(|| {
            self.ids += 1;
            self.notices.push(Notice::Appeared(self.ids));
            (self.ids, temp)
        });
        if (temp - told).abs() >= NOTICEABLE {
            self.notices.push(Notice::Changed {
                id,
                from: told,
                to: temp,
            });
            told = temp;
        }
        let room = Room {
            id,
            temp,
            cells: found.cells,
            openings: found.openings,
            loss: found.loss,
            depth_k: depth_k(b, &found),
            heat: 0.0,
            center: found.center,
        };
        let mut body = Body::new(key, found.members);
        memory.push(now, temp);
        body.memory = memory;
        self.store
            .insert(Numbers::new(key, room, now, told, out), body);
        let who = Who::Room(key);
        self.set_recheck(who, Some(now + RECHECK));
        for (p, heat) in sources {
            if self.sources.get(p).is_none() {
                self.sources.insert(p, heat);
            }
            self.give(p, key);
        }
        if patched || found.unloaded.iter().any(|c| loaded.contains(c)) {
            self.ask(who, Wait::at(now));
        }
        self.wait_for(who, &found.unloaded);
    }

    /// Takes a saved room off the list; returns the places of sources that waited for it.
    fn drop_pending(&mut self, key: u32) -> Vec<Pos> {
        self.refused.remove(&Who::Saved(key));
        self.set_wait(Who::Saved(key), None);
        let Some(Pending { room, .. }) = self.pending.remove(&key) else {
            return Vec::new();
        };
        let mut places = room.sources;
        places.extend(room.fed.iter().map(|fed| fed.p));
        places.push(room.center);
        for &p in &places {
            let chunk = chunk_of(p);
            if let Some(list) = self.anchors.get_mut(&chunk) {
                list.retain(|(_, k)| *k != key);
                if list.is_empty() {
                    self.anchors.remove(&chunk);
                }
            }
        }
        places
    }

    /// The source that a finished job was for is in a room or has failed, or the world does not
    /// know it: then it must not be searched for again.
    fn conclude(&mut self, now: i64, b: &impl Blocks, p: Pos, capped: &[Volume], started: i64) {
        let Some(source) = self.sources.get(p).filter(|s| s.is_free()) else {
            return;
        };
        let waits = source.wait.is_some();
        if capped.iter().any(|v| reaches(b, &v.found, p)) {
            self.fail(now, p, started);
        } else if !waits && !self.is_anchor(p, |_| true) {
            self.forget(p);
        }
    }

    /// Finds a new place for a source of a finished job that none of the new rooms has taken.
    fn rehome(&mut self, now: i64, b: &impl Blocks, p: Pos, capped: &[Volume], started: i64) {
        let Some(source) = self.sources.get(p) else {
            return;
        };
        if let Place::Room(key) = source.place() {
            if self.store.has(key) {
                return;
            }
            self.sources.set_place(p, Place::New);
        }
        let Some(source) = self.sources.get(p) else {
            return;
        };
        if capped.iter().any(|v| reaches(b, &v.found, p)) {
            self.fail(now, p, started);
        } else if source.heat <= 0.0 {
            self.forget(p);
        } else if source.wait.is_none() && !self.is_anchor(p, |_| true) {
            self.ask(Who::Source(p), Wait::at(now));
            self.looks.push_back(p);
        }
    }
}

/// The temperature of a new room: that of its parts by volume, new cells come in as outside.
fn mix(volume: &Volume, old: &FxMap<u32, Old>, returned: &FxMap<u32, Returned>, out: f32) -> f32 {
    let found = &volume.found;
    let mut rest = found.cells;
    let mut sum = 0.0;
    let mut add = |cells: u32, temp: f32| {
        // Only a saved room can be bigger than what is left of it.
        let cells = cells.min(rest);
        rest -= cells;
        sum += f64::from(cells) * f64::from(temp);
    };
    for (key, cells) in &volume.shared {
        add(*cells, old[key].temp);
    }
    for room in volume.saved.iter().filter_map(|key| returned.get(key)) {
        add(room.cells, room.away.temp);
    }
    if rest > 0 {
        sum += f64::from(rest) * f64::from(out);
    }
    (sum / f64::from(found.cells.max(1))) as f32
}

/// A new room remembers what the biggest of its parts does.
fn inherit(
    now: i64,
    volume: &Volume,
    old: &FxMap<u32, Old>,
    returned: &FxMap<u32, Returned>,
) -> Memory {
    let shared = volume.shared.iter().max_by_key(|(_, cells)| *cells);
    let saved = volume.saved.iter().filter_map(|key| returned.get(key));
    let saved = saved.max_by_key(|room| room.cells);
    match (shared, saved) {
        (Some((key, cells)), saved) if saved.is_none_or(|room| room.cells <= *cells) => {
            old[key].memory.clone()
        }
        (_, Some(room)) => {
            let mut memory = Memory::default();
            memory.come_back(room.away.pieces.iter().copied(), room.from, now);
            memory
        }
        _ => Memory::default(),
    }
}

/// For every old room the new one that keeps its id: of those that got most of their cells from it
/// the one that got the most.
fn heirs(parts: &[Part]) -> FxMap<u32, usize> {
    let mut best: FxMap<u32, (u32, usize)> = FxMap::default();
    for (i, part) in parts.iter().enumerate() {
        let most = part
            .volume
            .shared
            .iter()
            .max_by_key(|(key, cells)| (*cells, std::cmp::Reverse(*key)));
        if let Some(&(key, cells)) = most {
            let heir = best.entry(key).or_insert((cells, i));
            if cells > heir.0 {
                *heir = (cells, i);
            }
        }
    }
    best.into_iter().map(|(key, (_, i))| (key, i)).collect()
}

/// The share of surface weather over all faces, by their loss.
fn depth_k(b: &impl Blocks, found: &Found) -> f32 {
    if found.loss > 0.0 {
        found.loss_k / found.loss
    } else {
        b.depth_k(found.center)
    }
}
