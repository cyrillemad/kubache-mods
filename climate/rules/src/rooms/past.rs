//! What the rooms remember: how warm they were, and what their sources had to burn when some of
//! their chunks went away.

use std::collections::BTreeMap;

use super::sources::HELD_BACK;
use super::store::{State, held_loss};
use super::{
    Chunk, NOTICEABLE, Notice, Outside, Pending, Place, Rooms, SavedRoom, WEATHER_WAIT, Who,
    around, chunk_of,
};
use crate::away::{Away, AwayRoom, Supply, away};
use crate::crops::Piece;
use crate::search::{FxMap, FxSet, Pos};

/// Ticks for which a room that is there remembers its temperature. Its plants are looked at far
/// more often.
const MEMORY: i64 = 24_000;
/// Ticks within which every plant of a room that is there has been looked at.
const CAUGHT_UP: i64 = 6000;
/// Ticks of fuel that what is told of a source may be off by without being news.
const ROUGHLY: f64 = 20.0;
/// Blocks on every axis from the middle of a saved room within which a place may be in it.
const NEAR_CENTER: i32 = 48;

/// A heat source of a room that is not all there, with what it had at the start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fed {
    pub p: Pos,
    pub supply: Supply,
    /// Since when its chunk is not there; `None` while it is.
    pub since: Option<i64>,
    /// Ticks for which its chunk was not there, before `since`.
    pub gone: i64,
}

impl Fed {
    fn here(p: Pos, supply: Supply) -> Self {
        Fed {
            p,
            supply,
            since: None,
            gone: 0,
        }
    }

    fn leaves(&mut self, now: i64) {
        self.since.get_or_insert(now);
    }

    /// Whether it is to be charged now for the time it was away.
    fn returns(&mut self, now: i64) -> bool {
        self.gone += self.since.take().map_or(0, |since| (now - since).max(0));
        self.gone > 0
    }

    /// Whether it is not known yet what it has burned.
    fn is_uncharged(&self) -> bool {
        self.since.is_some() || self.gone > 0
    }
}

/// What was told of a source: the supply it had at `at`.
#[derive(Clone, Copy, Debug)]
struct Told {
    p: Pos,
    at: i64,
    supply: Supply,
}

impl Told {
    /// The fuel at `now` if it gave `heat` since.
    fn left(&self, now: i64, heat: f32) -> f64 {
        let burned = f64::from(heat) * (now - self.at).max(0) as f64;
        (self.supply.fuel - burned).max(0.0)
    }
}

/// The supplies that are known, by chunk.
#[derive(Default)]
pub(super) struct Supplies(FxMap<Chunk, Vec<Told>>);

impl Supplies {
    fn set(&mut self, p: Pos, told: Option<Told>) {
        let list = self.0.entry(chunk_of(p)).or_default();
        list.retain(|told| told.p != p);
        list.extend(told);
        if list.is_empty() {
            self.0.remove(&chunk_of(p));
        }
    }

    /// Whether the source at `p`, if it is off, is so only because it is warm enough.
    pub fn is_held_back(&self, p: Pos) -> bool {
        self.told(p).is_some_and(|Told { supply, .. }| {
            supply.limit.is_some() && supply.heat > 0.0 && supply.fuel > 0.0
        })
    }

    fn told(&self, p: Pos) -> Option<&Told> {
        self.0.get(&chunk_of(p))?.iter().find(|told| told.p == p)
    }

    pub fn drop_chunk(&mut self, chunk: Chunk) {
        self.0.remove(&chunk);
    }
}

/// The temperatures of a room, the last one until now.
#[derive(Clone, Debug, Default)]
pub(super) struct Memory {
    pieces: Vec<Piece>,
    /// Counts the changes, for those who work something out from them.
    version: u32,
    /// When it last went away and came back. Its plants still have to live through that time, so it
    /// is not forgotten at once.
    away: Option<(i64, i64)>,
}

impl Memory {
    pub fn push(&mut self, now: i64, temp: f32) {
        self.extend([Piece { from: now, temp }], now);
    }

    /// Adds the time from `from` to `now`, when nobody was there.
    pub fn come_back(&mut self, pieces: impl IntoIterator<Item = Piece>, from: i64, now: i64) {
        let from = match self.away {
            // Not all plants may have caught up with the time before that.
            Some((before, back)) if from - back < CAUGHT_UP => before.min(from),
            _ => from,
        };
        self.away = Some((from, now));
        self.extend(pieces, now);
    }

    fn extend(&mut self, pieces: impl IntoIterator<Item = Piece>, now: i64) {
        let old = match self.away {
            Some((from, back)) if now - back < MEMORY => (from - CAUGHT_UP).min(now - MEMORY),
            _ => now - MEMORY,
        };
        // The end of each is the start of the next one.
        let over = self.pieces.iter().skip(1).take_while(|p| p.from <= old);
        let over = over.count();
        self.pieces.drain(..over);
        extend(&mut self.pieces, pieces);
        self.version += 1;
    }

    /// What a room that is away went through until `tick`, as far as it was worked out since it
    /// went.
    pub fn worked_out(&self, tick: i64) -> Vec<Piece> {
        match self.away {
            Some((from, back)) if back == tick => {
                let before = self.pieces.partition_point(|piece| piece.from <= from);
                self.pieces[before.saturating_sub(1)..].to_vec()
            }
            _ => Vec::new(),
        }
    }
}

/// Puts later pieces behind the others.
pub(super) fn extend(pieces: &mut Vec<Piece>, more: impl IntoIterator<Item = Piece>) {
    for piece in more {
        while pieces.last().is_some_and(|p| p.from >= piece.from) {
            pieces.pop();
        }
        if pieces.last().is_none_or(|last| last.temp != piece.temp) {
            pieces.push(piece);
        }
    }
}

/// How warm it was in a place, as far as rooms know.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Past<'a> {
    /// In a room. Before the first piece the room was not there. The stamp is another one whenever
    /// the pieces are.
    Room {
        pieces: &'a [Piece],
        stamp: (u32, u32),
    },
    /// In a room that is not all there. `saved_past` has it as far as it can be worked out.
    Away,
    /// Perhaps in a room of the save that has not been found yet.
    Unknown,
    None,
}

impl Rooms {
    /// Tells what a source has to burn from now on, or that nothing is known of it any more. One
    /// that nobody told of burns for ever. `heat` is the power it has when nothing holds it back:
    /// a source that is off because its room is warm enough has a supply all the same.
    pub fn supply(&mut self, now: i64, p: Pos, supply: Option<Supply>) {
        let told = supply.map(|supply| Told { p, at: now, supply });
        let heat = self.heat_of(p);
        let is_expected = match (self.supplies.told(p), supply) {
            (Some(old), Some(new)) => {
                let is_same = (old.supply.heat, old.supply.limit) == (new.heat, new.limit);
                let left = old.left(now, heat);
                // Infinite is what it was.
                let more = if new.fuel == left {
                    0.0
                } else {
                    (new.fuel - left).abs()
                };
                is_same && more <= ROUGHLY * f64::from(new.heat)
            }
            (None, None) => true,
            _ => false,
        };
        if !is_expected {
            self.stir(now, p);
        }
        self.supplies.set(p, told);
        if heat <= HELD_BACK && (heat > 0.0) != self.supplies.is_held_back(p) {
            self.source(now, p, 0.0);
        }
    }

    /// The sources of the rooms, also of those that are not all there.
    pub fn heated_by(&self) -> impl Iterator<Item = Pos> {
        let here = |fed: &&Fed| fed.since.is_none();
        let saved = self.pending.values().flat_map(|pending| &pending.room.fed);
        let known = self
            .store
            .iter()
            .flat_map(|(_, body)| body.sources.iter().copied());
        known.chain(saved.filter(here).map(|fed| fed.p))
    }

    fn heat_of(&self, p: Pos) -> f32 {
        self.sources.get(p).map_or(0.0, |source| source.heat)
    }

    /// Something else than burning happened to a source. If its room is not all there, the room is
    /// to be worked out until now: from here on it goes by the new numbers.
    pub(super) fn stir(&mut self, now: i64, p: Pos) {
        let is_away = |(numbers, _): (&super::store::Numbers, &super::store::Body)| {
            numbers.state == State::Frozen
        };
        if !self.pending.is_empty() || self.store.iter().any(is_away) {
            self.stirred.entry(p).or_insert(now);
        }
    }

    /// Works out the rooms with sources that something happened to.
    pub(super) fn catch_up(
        &mut self,
        now: i64,
        outside: &dyn Outside,
        go_on: &mut dyn FnMut() -> bool,
    ) {
        if self.stirred.is_empty() {
            return;
        }
        let mut all: Vec<(Pos, i64)> = std::mem::take(&mut self.stirred).into_iter().collect();
        all.sort_unstable();
        let mut rooms: BTreeMap<Who, (i64, Vec<Pos>)> = BTreeMap::new();
        for (p, since) in all {
            for who in self.away_with(p) {
                let (first, places) = rooms.entry(who).or_insert((since, Vec::new()));
                *first = since.min(*first);
                places.push(p);
            }
        }
        for (who, (since, places)) in rooms {
            let at = match who {
                Who::Room(key) => self
                    .store
                    .numbers(key)
                    .map(|n| (n.room.center, n.room.depth_k)),
                Who::Saved(key) => self
                    .pending
                    .get(&key)
                    .map(|pending| (pending.room.center, pending.room.depth_k)),
                Who::Source(_) => None,
            };
            let Some((center, depth_k)) = at else {
                continue;
            };
            let is_ready = now - since >= WEATHER_WAIT || outside.known(center, depth_k).is_some();
            if is_ready && (now - since >= WEATHER_WAIT || go_on()) {
                self.catch_up_with(now, who, &places, outside);
            } else {
                self.stirred.extend(places.into_iter().map(|p| (p, since)));
            }
        }
    }

    /// The rooms not all there that a source belongs to.
    fn away_with(&self, p: Pos) -> Vec<Who> {
        let is_it = |fed: &[Fed]| fed.iter().any(|fed| fed.p == p);
        let saved = self.pending.iter();
        let saved = saved.filter(|(_, pending)| is_it(&pending.room.fed));
        let mut all: Vec<Who> = saved.map(|(&key, _)| Who::Saved(key)).collect();
        let place = std::iter::once(p).chain(around(p));
        let known = match self.sources.get(p).map(|source| source.place()) {
            Some(Place::Room(key)) => Some(key),
            _ => place.into_iter().find_map(|q| self.store.find(q)),
        };
        // One that is all there again is about to be worked out as a whole.
        let is_away = |key: &u32| self.store.state(*key) == Some(State::Frozen);
        all.extend(known.filter(is_away).map(Who::Room));
        all
    }

    fn catch_up_with(&mut self, now: i64, who: Who, places: &[Pos], outside: &dyn Outside) {
        let (mut fed, result, ticks) = match who {
            Who::Room(key) => {
                let Some((numbers, body)) = self.store.get(key) else {
                    return;
                };
                let room = &mut numbers.room;
                let days = outside.days(room.center, room.depth_k, numbers.tick, now);
                let result = simulate(room.temp, room.cells, room.loss, &body.away, &days, now);
                room.temp = result.temp;
                let from = std::mem::replace(&mut numbers.tick, now);
                body.memory
                    .come_back(result.pieces.iter().copied(), from, now);
                (std::mem::take(&mut body.away), result, now - from)
            }
            Who::Saved(key) => {
                let Some(Pending { room, .. }) = self.pending.get_mut(&key) else {
                    return;
                };
                let result = left_alone(now, room, &room.fed, outside);
                room.temp = result.temp;
                let from = std::mem::replace(&mut room.tick, now);
                extend(&mut room.past, result.pieces.iter().copied());
                (std::mem::take(&mut room.fed), result, now - from)
            }
            Who::Source(_) => return,
        };
        self.charge(&fed, &result.spent, ticks);
        for (fed, spent) in fed.iter_mut().zip(&result.spent) {
            fed.supply.fuel = (fed.supply.fuel - spent).max(0.0);
        }
        for &p in places {
            let old = fed.iter_mut().find(|fed| fed.p == p);
            // Its own books are right only after it has heard what it burned.
            if old.as_ref().is_some_and(|fed| fed.is_uncharged()) {
                continue;
            }
            let heat = self.heat_of(p);
            let supply = match self.supplies.told(p) {
                Some(told) => Supply {
                    fuel: told.left(now, heat),
                    ..told.supply
                },
                None if heat > 0.0 => match &old {
                    // It has not been told yet, and is lit as it was.
                    Some(old) if old.supply.heat == heat && old.supply.fuel > 0.0 => old.supply,
                    _ => endless(heat),
                },
                None => Supply {
                    fuel: 0.0,
                    ..endless(0.0)
                },
            };
            match old {
                Some(old) => old.supply = supply,
                None => fed.push(Fed::here(p, supply)),
            }
        }
        for fed in fed.iter_mut().filter(|fed| fed.since.is_none()) {
            fed.gone = 0;
        }
        match who {
            Who::Room(key) => {
                if let Some((_, body)) = self.store.get(key) {
                    body.away = fed;
                }
            }
            Who::Saved(key) => {
                if let Some(pending) = self.pending.get_mut(&key) {
                    pending.room.fed = fed;
                }
            }
            Who::Source(_) => {}
        }
    }

    pub fn past(&self, p: Pos) -> Past<'_> {
        if let Some(key) = self.store.find(p) {
            return match (self.store.state(key), self.store.body(key)) {
                (Some(State::Live), Some(body)) => Past::Room {
                    pieces: &body.memory.pieces,
                    stamp: (key, body.memory.version),
                },
                _ => Past::Away,
            };
        }
        match self.saved_near(p) {
            Some(_) => Past::Unknown,
            None => Past::None,
        }
    }

    /// What a place was like that is in a room not all there, or may be in one of the save: then
    /// it is taken to be in the nearest one.
    pub fn saved_past(&self, now: i64, p: Pos, outside: &dyn Outside) -> Option<Vec<Piece>> {
        if let Some(key) = self.store.find(p) {
            let (numbers, body) = (self.store.numbers(key)?, self.store.body(key)?);
            let mut memory = body.memory.clone();
            if numbers.state != State::Live {
                let (room, from) = (&numbers.room, numbers.tick);
                let days = outside.days(room.center, room.depth_k, from, now);
                let away = simulate(room.temp, room.cells, room.loss, &body.away, &days, now);
                memory.come_back(away.pieces, from, now);
            }
            return Some(memory.pieces);
        }
        let room = self.saved_near(p)?;
        let mut pieces = room.past.clone();
        extend(
            &mut pieces,
            left_alone(now, room, &room.fed, outside).pieces,
        );
        Some(pieces)
    }

    fn saved_near(&self, p: Pos) -> Option<&SavedRoom> {
        let distance = |center: Pos| (0..3).map(|i| (center[i] - p[i]).abs()).max();
        let near = self.pending.values().filter_map(|pending| {
            let distance = distance(pending.room.center)?;
            (distance <= NEAR_CENTER).then_some((distance, pending))
        });
        let (_, pending) =
            near.min_by_key(|(distance, pending)| (*distance, pending.room.center))?;
        Some(&pending.room)
    }

    /// Whether a source of a room burned while its chunk was away, and `Spent` is still to tell how
    /// much.
    pub fn is_away_source(&self, p: Pos) -> bool {
        let is_it = |fed: &[Fed]| fed.iter().any(|fed| fed.p == p && fed.is_uncharged());
        self.pending
            .values()
            .any(|pending| is_it(&pending.room.fed))
            || self.store.iter().any(|(_, body)| is_it(&body.away))
    }

    /// The sources of a room with what they have to burn now.
    pub(super) fn feed(&self, now: i64, key: u32) -> Vec<Fed> {
        let Some(body) = self.store.body(key) else {
            return Vec::new();
        };
        let mut feed = Vec::new();
        let chunks: FxSet<Chunk> = body.chunks().collect();
        for told in chunks
            .iter()
            .filter_map(|c| self.supplies.0.get(c))
            .flatten()
        {
            let is_here = match self.sources.get(told.p).map(|source| source.place()) {
                Some(Place::Room(room)) => room == key,
                // It is off: then it is a mere block in the room or in its wall.
                _ => std::iter::once(told.p)
                    .chain(around(told.p))
                    .find_map(|q| self.store.find(q))
                    .is_some_and(|room| room == key),
            };
            if is_here {
                let fuel = told.left(now, self.heat_of(told.p));
                feed.push(Fed::here(
                    told.p,
                    Supply {
                        fuel,
                        ..told.supply
                    },
                ));
            }
        }
        let known: FxSet<Pos> = feed.iter().map(|fed| fed.p).collect();
        for &p in body.sources.iter().filter(|p| !known.contains(*p)) {
            let heat = self.heat_of(p);
            if heat > 0.0 {
                feed.push(Fed::here(p, endless(heat)));
            }
        }
        feed
    }

    /// The first chunk of a room goes, or another one.
    pub(super) fn leaves(&mut self, now: i64, key: u32, chunk: Chunk) {
        if self.store.state(key) == Some(State::Live) {
            let feed = self.feed(now, key);
            if let Some((_, body)) = self.store.get(key) {
                body.away = feed;
            }
        }
        if let Some((_, body)) = self.store.get(key) {
            for fed in body.away.iter_mut().filter(|fed| chunk_of(fed.p) == chunk) {
                fed.leaves(now);
            }
        }
    }

    pub(super) fn returns(&mut self, now: i64, key: u32, chunk: Chunk) {
        let mut back = Vec::new();
        if let Some((_, body)) = self.store.get(key) {
            for fed in body.away.iter_mut().filter(|fed| chunk_of(fed.p) == chunk) {
                if fed.returns(now) {
                    back.push(fed.p);
                }
            }
        }
        back.into_iter()
            .for_each(|p| _ = self.stirred.entry(p).or_insert(now));
    }

    /// The same for the rooms of the save.
    pub(super) fn saved_chunk(&mut self, now: i64, chunk: Chunk, is_there: bool) {
        let mut keys: Vec<u32> = self
            .anchors
            .get(&chunk)
            .into_iter()
            .flatten()
            .map(|a| a.1)
            .collect();
        keys.dedup();
        let mut back = Vec::new();
        for key in keys {
            let Some(pending) = self.pending.get_mut(&key) else {
                continue;
            };
            let fed = pending.room.fed.iter_mut();
            for fed in fed.filter(|fed| chunk_of(fed.p) == chunk) {
                if !is_there {
                    fed.leaves(now);
                } else if fed.returns(now) {
                    back.push(fed.p);
                }
            }
        }
        back.into_iter()
            .for_each(|p| _ = self.stirred.entry(p).or_insert(now));
    }

    /// All chunks of a room are there again: what happened meanwhile.
    pub(super) fn bring_back(&mut self, now: i64, key: u32, outside: &dyn Outside) {
        if self.store.state(key) != Some(State::Back) {
            return;
        }
        let Some((numbers, body)) = self.store.get(key) else {
            return;
        };
        let fed = std::mem::take(&mut body.away);
        let room = &mut numbers.room;
        let days = outside.days(room.center, room.depth_k, numbers.tick, now);
        let result = simulate(room.temp, room.cells, room.loss, &fed, &days, now);
        room.temp = result.temp;
        room.heat = body.heat as f32;
        numbers.out = days.last().map_or(numbers.out, |day| day.temp);
        let from = std::mem::replace(&mut numbers.tick, now);
        numbers.state = State::Live;
        if (room.temp - numbers.told).abs() >= NOTICEABLE {
            self.notices.push(Notice::Changed {
                id: room.id,
                from: numbers.told,
                to: room.temp,
            });
            numbers.told = room.temp;
        }
        let temp = room.temp;
        body.memory
            .come_back(result.pieces.iter().copied(), from, now);
        body.memory.push(now, temp);
        self.charge(&fed, &result.spent, now - from);
    }

    /// Tells what the sources burned while their chunks were away; the others have burned it
    /// themselves.
    pub(super) fn charge(&mut self, fed: &[Fed], spent: &[f64], ticks: i64) {
        for (fed, &heat) in fed.iter().zip(spent) {
            if fed.gone > 0 {
                let part = (fed.gone as f64 / ticks.max(1) as f64).min(1.0);
                self.notices.push(Notice::Spent {
                    p: fed.p,
                    heat: heat * part,
                    away: fed.gone,
                });
            }
        }
    }
}

fn endless(heat: f32) -> Supply {
    Supply {
        heat,
        fuel: f64::INFINITY,
        limit: None,
    }
}

/// A room of the save from then until now.
pub(super) fn left_alone(now: i64, room: &SavedRoom, fed: &[Fed], outside: &dyn Outside) -> Away {
    let days = outside.days(room.center, room.depth_k, room.tick, now.max(room.tick));
    if fed.is_empty() && room.heat > 0.0 {
        // Saved before supplies were known.
        let old = [Fed {
            p: room.center,
            supply: endless(room.heat),
            since: None,
            gone: 0,
        }];
        return simulate(room.temp, room.cells, room.loss, &old, &days, now);
    }
    simulate(room.temp, room.cells, room.loss, fed, &days, now)
}

fn simulate(temp: f32, cells: u32, loss: f32, fed: &[Fed], days: &[Piece], now: i64) -> Away {
    let supplies: Vec<Supply> = fed.iter().map(|fed| fed.supply).collect();
    let loss = held_loss(loss);
    away(&AwayRoom { temp, cells, loss }, &supplies, days, now)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{
        BURNER, GLASS, Game, border_greenhouse, close, heated_greenhouse, restart,
    };
    use super::*;
    use crate::test_world::air;

    /// A burner's supply that lasts for `ticks`.
    fn lasting(ticks: i64) -> Option<Supply> {
        Some(Supply {
            heat: BURNER,
            fuel: f64::from(BURNER) * ticks as f64,
            limit: None,
        })
    }

    fn pieces(game: &Game, p: Pos) -> Vec<Piece> {
        match game.rooms.past(p) {
            Past::Room { pieces, .. } => pieces.to_vec(),
            other => panic!("{other:?}"),
        }
    }

    fn at(pieces: &[Piece], tick: i64) -> f32 {
        pieces.iter().rfind(|p| p.from <= tick).unwrap().temp
    }

    fn spent(game: &mut Game) -> Vec<(Pos, f64, i64)> {
        game.notices.extend(game.rooms.notices());
        let spent = game.notices.drain(..).filter_map(|notice| match notice {
            Notice::Spent { p, heat, away } => Some((p, heat, away)),
            _ => None,
        });
        spent.collect()
    }

    #[test]
    fn a_room_remembers_every_degree() {
        let mut game = heated_greenhouse();
        let born = game.now;
        game.ticks(6000);
        let pieces = pieces(&game, [0, 0, 0]);
        assert!(pieces[0].from <= born && pieces[0].temp == -8.0);
        assert!(pieces.len() > 20 && pieces.len() < 40, "{}", pieces.len());
        for pair in pieces.windows(2) {
            assert!(pair[0].from < pair[1].from);
            assert!((1.0..3.0).contains(&(pair[1].temp - pair[0].temp)));
        }
        close(pieces.last().unwrap().temp, game.room([0, 0, 0]).temp, 1.0);
    }

    #[test]
    fn what_is_long_over_is_forgotten() {
        let mut game = heated_greenhouse();
        game.ticks(40_000);
        game.light([4, 0, 4], 0.0);
        game.ticks(1000);
        let pieces = pieces(&game, [0, 0, 0]);
        // One of the old ones is left: it says what it was like until the burner went out.
        close(at(&pieces, game.now - 5000), 20.0, 1.2);
        assert!(pieces[1].from > game.now - MEMORY, "{pieces:?}");
    }

    #[test]
    fn the_time_away_is_remembered_for_a_day_after_the_return() {
        let mut game = border_greenhouse();
        game.ticks(100);
        let left = game.now;
        game.unload([0, 0]);
        game.now += 200_000;
        game.load([0, 0]);
        game.balance();
        // A change of a degree or two: that is when old times are forgotten.
        game.light([1, 0, 4], 0.0);
        game.ticks(3000);
        assert!(pieces(&game, [4, 0, 0])[0].from <= left);
        game.ticks(22_000);
        game.light([1, 0, 4], BURNER);
        game.ticks(3000);
        assert!(pieces(&game, [4, 0, 0])[1].from > game.now - MEMORY);
    }

    #[test]
    fn a_rebuilt_room_goes_on_remembering() {
        let mut game = heated_greenhouse();
        game.ticks(6000);
        let before = pieces(&game, [0, 0, 0]);
        game.set([4, 5, 4], air());
        game.searches(20);
        let after = pieces(&game, [0, 0, 0]);
        assert_eq!(after[..before.len()], before);
        assert_eq!(game.room([0, 0, 0]).openings, 1);
    }

    #[test]
    fn a_room_away_burns_its_fuel_and_cools() {
        let mut game = border_greenhouse();
        game.ticks(12_000);
        let left = game.now;
        // The burner stands in chunk [0, 0].
        game.rooms.supply(left, [1, 0, 4], lasting(60_000));
        game.unload([0, 0]);
        game.now += 120_000;
        assert_eq!(game.rooms.past([4, 0, 0]), Past::Away);
        let guess = game
            .rooms
            .saved_past(game.now, [4, 0, 0], &|_: Pos, _: f32| -8.0);
        assert!(game.rooms.is_away_source([1, 0, 4]));
        spent(&mut game);
        game.load([0, 0]);
        game.balance();
        let pieces = pieces(&game, [4, 0, 0]);
        let guess = guess.expect("a room");
        for tick in [left - 5000, left + 50_000, left + 61_000] {
            close(at(&guess, tick), at(&pieces, tick), 0.05);
        }
        close(at(&pieces, left + 50_000), -8.0 + BURNER / GLASS, 1.0);
        close(at(&pieces, left + 61_000), -8.0, 0.1);
        close(game.room([4, 0, 0]).temp, -8.0, 0.1);
        let spent = spent(&mut game);
        assert_eq!(spent.len(), 1);
        let (p, heat, away) = spent[0];
        assert_eq!((p, away), ([1, 0, 4], 120_000));
        close((heat / f64::from(BURNER)) as f32, 60_000.0, 30.0);
        assert!(!game.rooms.is_away_source([1, 0, 4]));
    }

    #[test]
    fn only_sources_of_unloaded_chunks_are_charged() {
        let mut game = border_greenhouse();
        game.set([-4, 0, 4], air());
        game.light([-4, 0, 4], 1000.0);
        game.ticks(2000);
        spent(&mut game);
        game.unload([-1, 0]);
        game.now += 5000;
        game.unload([0, 0]);
        game.now += 1000;
        game.load([-1, 0]);
        game.now += 4000;
        game.load([0, 0]);
        // Found out later: that time they burned by themselves.
        game.now += 300;
        game.balance();
        let mut spent: Vec<_> = spent(&mut game)
            .into_iter()
            .map(|(p, _, away)| (p, away))
            .collect();
        spent.sort();
        assert_eq!(spent, [([-4, 0, 4], 6000), ([1, 0, 4], 5000)]);
    }

    #[test]
    fn a_source_in_a_chunk_that_stayed_is_not_charged() {
        let mut game = border_greenhouse();
        game.ticks(100);
        spent(&mut game);
        game.unload([-1, 0]);
        game.now += 5000;
        game.load([-1, 0]);
        game.balance();
        assert_eq!(spent(&mut game), []);
    }

    #[test]
    fn the_same_holds_after_a_restart() {
        let mut game = heated_greenhouse();
        game.ticks(12_000);
        let left = game.now;
        game.rooms.supply(left, [4, 0, 4], lasting(60_000));
        let mut game = restart(game, 120_000);
        assert_eq!(game.rooms.past([0, 0, 0]), Past::Unknown);
        assert_eq!(game.rooms.past([0, 200, 0]), Past::None);
        assert!(game.rooms.is_away_source([4, 0, 4]));
        let now = game.now;
        let guess = game
            .rooms
            .saved_past(now, [0, 0, 0], &|_: Pos, _: f32| -8.0);
        let guess = guess.expect("a saved room");
        close(at(&guess, left + 50_000), 20.0, 0.2);
        close(at(&guess, left + 61_000), -8.0, 0.1);
        game.load([0, 0]);
        game.searches(5);
        let pieces = pieces(&game, [0, 0, 0]);
        close(at(&pieces, left + 50_000), 20.0, 0.2);
        close(at(&pieces, left + 61_000), -8.0, 0.1);
        let spent = spent(&mut game);
        assert_eq!(spent.len(), 1);
        assert_eq!((spent[0].0, spent[0].2), ([4, 0, 4], 120_000));
        assert!(!game.rooms.is_away_source([4, 0, 4]));
    }

    #[test]
    fn a_restart_without_time_charges_nothing() {
        let mut game = heated_greenhouse();
        game.ticks(100);
        game.rooms.supply(game.now, [4, 0, 4], lasting(60_000));
        let mut game = restart(game, 0);
        game.load([0, 0]);
        game.searches(5);
        game.room([0, 0, 0]);
        assert_eq!(spent(&mut game), []);
    }

    #[test]
    fn what_was_burned_before_the_save_is_not_charged_again() {
        // The room is away already when the world is saved, its burner is not.
        let mut game = border_greenhouse();
        game.ticks(100);
        game.unload([-1, 0]);
        game.now += 5000;
        let mut game = restart(game, 700);
        game.load([-1, 0]);
        game.load([0, 0]);
        game.searches(5);
        game.room([4, 0, 0]);
        assert_eq!(
            spent(&mut game)
                .iter()
                .map(|s| (s.0, s.2))
                .collect::<Vec<_>>(),
            [([1, 0, 4], 700)]
        );
    }

    #[test]
    fn a_heater_that_is_off_since_it_is_warm_enough_heats_an_empty_room() {
        let mut game = heated_greenhouse();
        game.ticks(12_000);
        // It holds 10 °C and is off now; the burner next to it goes out.
        let heater = Supply {
            heat: BURNER,
            fuel: 1e12,
            limit: Some(10.0),
        };
        game.set([2, 0, 2], air());
        game.rooms.supply(game.now, [2, 0, 2], Some(heater));
        game.rooms.supply(game.now, [4, 0, 4], lasting(1000));
        let left = game.now;
        let mut game = restart(game, 100_000);
        game.load([0, 0]);
        game.searches(5);
        let pieces = pieces(&game, [0, 0, 0]);
        close(at(&pieces, left + 50_000), 10.0, 0.05);
        let spent = spent(&mut game);
        let heat = spent
            .iter()
            .find(|s| s.0 == [2, 0, 2])
            .expect("the heater")
            .1;
        close(
            (heat / (18.0 * f64::from(GLASS) * 99_000.0)) as f32,
            1.0,
            0.01,
        );
    }

    #[test]
    fn a_sensor_holds_an_empty_room_for_days() {
        const DAYS: i64 = 3 * 24 * 60 * 60 * 20;
        let mut game = heated_greenhouse();
        game.ticks(12_000);
        let heater = Supply {
            heat: BURNER,
            fuel: 1e12,
            limit: Some(15.0),
        };
        game.rooms.supply(game.now, [4, 0, 4], Some(heater));
        let left = game.now;
        let mut game = restart(game, DAYS);
        game.load([0, 0]);
        game.searches(5);
        let pieces = pieces(&game, [0, 0, 0]);
        for day in 1..=3 {
            close(at(&pieces, left + day * DAYS / 3), 15.0, 0.5);
        }
        // From the −8 °C outside to the 15 °C inside.
        let heat = spent(&mut game)[0].1;
        let need = 23.0 * f64::from(GLASS) * DAYS as f64;
        close((heat / need) as f32, 1.0, 0.01);
    }

    /// A heater that a sensor holds to 15 °C.
    fn held(fuel: f64) -> Option<Supply> {
        Some(Supply {
            heat: BURNER,
            fuel,
            limit: Some(15.0),
        })
    }

    /// How warm it was at the end of a long time away.
    fn after_a_day_away(game: Game) -> Option<f32> {
        let mut game = restart(game, 100_000);
        game.load([0, 0]);
        game.searches(5);
        match game.rooms.past([0, 0, 0]) {
            Past::Room { pieces, .. } => Some(at(pieces, game.now - 10)),
            _ => None,
        }
    }

    #[test]
    fn a_room_stays_while_its_heater_is_only_held_back() {
        let mut game = heated_greenhouse();
        game.ticks(1000);
        game.rooms.supply(game.now, [4, 0, 4], held(1e12));
        game.light([4, 0, 4], 0.0);
        game.ticks(100_000);
        let room = game.room([0, 0, 0]);
        close(room.temp, -8.0, 0.1);
        close(room.heat, 0.0, 0.1);
        // A wall is built anew: the room is searched for again.
        game.set([2, 0, 2], air());
        game.set([-1, 2, 4], air());
        game.ticks(100);
        assert_eq!(game.room([0, 0, 0]).openings, 1);
        game.ticks(100_000);
        game.room([0, 0, 0]);
        close(after_a_day_away(game).unwrap(), 15.0, 0.5);
    }

    #[test]
    fn a_heater_held_back_from_the_start_has_a_room() {
        let mut game = heated_greenhouse();
        game.light([4, 0, 4], 0.0);
        game.ticks(100_000);
        assert!(matches!(
            game.rooms.at([0, 0, 0]),
            super::super::Heated::None
        ));
        game.rooms.supply(game.now, [4, 0, 4], held(1e12));
        game.ticks(100);
        game.room([0, 0, 0]);
        close(after_a_day_away(game).unwrap(), 15.0, 0.5);
    }

    #[test]
    fn a_heater_without_fuel_or_sensor_keeps_no_room() {
        for idle in [held(0.0), lasting(0), None] {
            let mut game = heated_greenhouse();
            game.rooms.supply(game.now, [4, 0, 4], held(1e12));
            game.light([4, 0, 4], 0.0);
            game.ticks(1000);
            game.rooms.supply(game.now, [4, 0, 4], idle);
            game.ticks(100_000);
            assert!(matches!(
                game.rooms.at([0, 0, 0]),
                super::super::Heated::None
            ));
            assert_eq!(game.rooms.counts().1, 0, "a source is left");
        }
    }

    fn cold(_: Pos, _: f32) -> f32 {
        -8.0
    }

    /// The room of `border_greenhouse` with its burner there and the other half away.
    fn half_away(fuel: i64) -> Game {
        let mut game = border_greenhouse();
        game.ticks(12_000);
        game.rooms.supply(game.now, [1, 0, 4], lasting(fuel));
        game.unload([-1, 0]);
        game
    }

    fn saved(game: &Game) -> Vec<Piece> {
        let past = game.rooms.saved_past(game.now, [4, 0, 0], &cold);
        past.expect("a room")
    }

    #[test]
    fn a_burner_that_is_fed_warms_a_room_that_is_half_away() {
        for is_restarted in [false, true] {
            let mut game = half_away(10_000);
            if is_restarted {
                game.world.world.unload([0, 0]);
                game = restart(game, 0);
                game.load([0, 0]);
                game.rooms.source(game.now, [1, 0, 4], BURNER);
                game.balance();
            }
            let left = game.now;
            for _ in 0..20 {
                game.now += 5000;
                game.balance();
                game.rooms.supply(game.now, [1, 0, 4], lasting(10_000));
                game.balance();
            }
            let warm = -8.0 + BURNER / GLASS;
            for past in [saved(&game), {
                game.load([-1, 0]);
                game.balance();
                game.searches(10);
                pieces(&game, [4, 0, 0])
            }] {
                for after in [20_000, 60_000, 99_000] {
                    close(at(&past, left + after), warm, 1.0);
                }
            }
            assert_eq!(spent(&mut game), []);
        }
    }

    #[test]
    fn a_burner_that_went_out_and_is_lit_again() {
        let mut game = half_away(10_000);
        let left = game.now;
        let burner = |game: &mut Game, p, supply: Option<Supply>| {
            game.light(p, supply.map_or(0.0, |supply| supply.heat));
            game.rooms.supply(game.now, p, supply);
            game.balance();
        };
        game.now += 10_000;
        burner(&mut game, [1, 0, 4], None);
        game.now += 40_000;
        burner(&mut game, [1, 0, 4], lasting(30_000));
        game.now += 10_000;
        let warm = -8.0 + BURNER / GLASS;
        close(at(&saved(&game), left + 8000), warm, 1.0);
        close(at(&saved(&game), left + 30_000), -8.0, 1.0);
        close(at(&saved(&game), game.now - 1000), warm, 1.0);
        // Somebody takes it away.
        burner(&mut game, [1, 0, 4], None);
        game.now += 5000;
        close(at(&saved(&game), game.now - 1000), -8.0, 1.0);
        // And puts another one there.
        game.set([2, 0, 4], air());
        burner(&mut game, [2, 0, 4], lasting(30_000));
        game.now += 5000;
        close(at(&saved(&game), game.now - 1000), warm, 1.0);
    }

    #[test]
    fn a_source_that_is_back_is_charged_before_its_room_is_whole() {
        for is_restarted in [false, true] {
            let mut game = border_greenhouse();
            game.ticks(12_000);
            game.rooms.supply(game.now, [1, 0, 4], held(1e12));
            game.unload([0, 0]);
            game.unload([-1, 0]);
            if is_restarted {
                game = restart(game, 0);
            }
            spent(&mut game);
            game.now += 100_000;
            game.load([0, 0]);
            assert!(game.rooms.is_away_source([1, 0, 4]));
            game.balance();
            let all = spent(&mut game);
            assert_eq!(all.len(), 1);
            let need = 23.0 * f64::from(GLASS) * 100_000.0;
            close((all[0].1 / need) as f32, 1.0, 0.03);
            assert_eq!(all[0].2, 100_000);
            assert!(!game.rooms.is_away_source([1, 0, 4]));
            // Once more, and then it is whole.
            game.unload([0, 0]);
            game.now += 50_000;
            game.load([0, 0]);
            game.load([-1, 0]);
            game.balance();
            game.searches(10);
            let all = spent(&mut game);
            assert_eq!(all.iter().map(|s| s.2).collect::<Vec<_>>(), [50_000]);
            close((all[0].1 / need) as f32, 0.5, 0.02);
        }
    }

    #[test]
    fn what_a_room_away_went_through_is_saved_with_it() {
        let mut game = half_away(10_000);
        let left = game.now;
        game.now += 60_000;
        game.rooms.supply(game.now, [1, 0, 4], lasting(1000));
        game.balance();
        for _ in 0..200 {
            game.now += 500;
            game.rooms.supply(game.now, [1, 0, 4], lasting(1000));
            game.balance();
        }
        let rooms = game.rooms.save(game.now);
        assert_eq!(rooms[0].fed.len(), 1);
        assert!(rooms[0].past.len() < 5, "{:?}", rooms[0].past);
        for chunk in [[0, 0], [-1, 0]] {
            game.world.world.unload(chunk);
        }
        let mut game = restart(game, 0);
        let check = |past: &[Piece], now| {
            let warm = -8.0 + BURNER / GLASS;
            close(at(past, left + 5000), warm, 1.0);
            close(at(past, left + 40_000), -8.0, 1.0);
            close(at(past, now - 50_000), warm, 1.0);
        };
        check(&saved(&game), game.now);
        game.load([0, 0]);
        game.load([-1, 0]);
        game.balance();
        game.searches(10);
        check(&pieces(&game, [4, 0, 0]), game.now);
    }

    #[test]
    fn without_the_weather_a_source_is_charged_by_a_guess() {
        let mut game = half_away(1_000_000);
        game.unload([0, 0]);
        spent(&mut game);
        game.now += 1000;
        game.is_known = false;
        game.load([0, 0]);
        game.balance();
        assert!(game.rooms.is_away_source([1, 0, 4]));
        assert_eq!(spent(&mut game), []);
        game.now += WEATHER_WAIT;
        game.balance();
        assert!(!game.rooms.is_away_source([1, 0, 4]));
        assert_eq!(spent(&mut game).len(), 1);
    }
}
