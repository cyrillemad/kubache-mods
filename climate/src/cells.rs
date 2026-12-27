//! A level as the rooms read it.

use std::cell::{Cell as Slot, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use climate_rules::ambient::{self, Realm};
use climate_rules::search::{Blocks, Cell, Kind, Pos};
use mod_api::{BlockState, ChunkSnapshot, Heightmap, LevelRef, ServerHost};

use crate::changes::{Change, Column};
use crate::data::{CellTable, Tables};
use crate::ground;

const UNLOADED: Cell = cell(Kind::Unloaded, 0.0);
/// Nothing leaves through the bottom of the world.
const BOTTOM: Cell = cell(Kind::Wall, 0.6);
/// Not looked up yet.
const UNKNOWN: i32 = i32::MAX;

const fn cell(kind: Kind, loss: f32) -> Cell {
    let heat = 0.0;
    Cell { kind, loss, heat }
}

/// The level at one moment: every chunk is read once, on first use. It must not be kept over a
/// tick, or every change of a block would copy the section it is in.
pub struct View<'a> {
    pub(crate) host: &'a dyn ServerHost,
    pub(crate) level: LevelRef,
    pub(crate) dimension: &'a str,
    pub(crate) tables: &'a Tables,
    has_depth: bool,
    chunks: RefCell<HashMap<[i32; 2], Rc<Chunk>>>,
    last: RefCell<Rc<Chunk>>,
}

struct Chunk {
    at: [i32; 2],
    /// `None` if the chunk is not loaded.
    blocks: Option<ChunkBlocks>,
}

struct ChunkBlocks {
    snapshot: ChunkSnapshot,
    bottom: i32,
    /// See `ChunkBlocks::cover`.
    covers: [Slot<i32>; 256],
    ground: Option<ground::Heights>,
}

impl ChunkBlocks {
    fn state(&self, x: i32, y: i32, z: i32) -> Option<BlockState> {
        self.snapshot.block_state((x & 15) as u8, y, (z & 15) as u8)
    }

    fn surface(&self, x: i32, z: i32) -> i32 {
        let (x, z) = ((x & 15) as u8, (z & 15) as u8);
        let height = self.snapshot.heightmap(Heightmap::WorldSurface, x, z);
        height.unwrap_or(self.bottom + self.snapshot.height())
    }

    /// The height from which on a column sees the sky: above its highest block that covers it.
    fn cover(&self, cells: &CellTable, x: i32, z: i32) -> i32 {
        let slot = &self.covers[((z & 15) << 4 | (x & 15)) as usize];
        if slot.get() == UNKNOWN {
            let state = |y| self.state(x, y, z);
            slot.set(self.cover_below(cells, self.surface(x, z), state));
        }
        slot.get()
    }

    fn cover_below(
        &self,
        cells: &CellTable,
        top: i32,
        state: impl Fn(i32) -> Option<BlockState>,
    ) -> i32 {
        let covers = |y: &i32| state(*y).is_some_and(|state| cells.covers_sky(state));
        let highest = (self.bottom..top).rev().find(covers);
        highest.map_or(self.bottom, |y| y + 1)
    }
}

/// What a state is to the rooms at a height, in a column that sees the sky from `cover` on.
fn seen(cells: &CellTable, state: BlockState, y: i32, cover: i32) -> Cell {
    lit(cells.cell(state), y >= cover)
}

fn lit(cell: Cell, sky: bool) -> Cell {
    match cell.kind {
        Kind::Open if sky => Cell {
            kind: Kind::Sky,
            ..cell
        },
        _ => cell,
    }
}

impl<'a> View<'a> {
    pub fn new(
        host: &'a dyn ServerHost,
        level: LevelRef,
        dimension: &'a str,
        tables: &'a Tables,
    ) -> Self {
        let nowhere = Chunk {
            at: [i32::MAX; 2],
            blocks: None,
        };
        View {
            host,
            level,
            dimension,
            tables,
            has_depth: tables.realms.realm(dimension) == Realm::Seasonal,
            chunks: RefCell::default(),
            last: RefCell::new(Rc::new(nowhere)),
        }
    }

    /// Calls `f` with the chunk of a column; `None` if it is not loaded.
    fn chunk<R>(&self, x: i32, z: i32, f: impl FnOnce(&ChunkBlocks) -> R) -> Option<R> {
        let at = [x >> 4, z >> 4];
        if self.last.borrow().at != at {
            let mut chunks = self.chunks.borrow_mut();
            let chunk = chunks.entry(at).or_insert_with(|| Rc::new(self.read(at)));
            self.last.replace(Rc::clone(chunk));
        }
        self.last.borrow().blocks.as_ref().map(f)
    }

    fn read(&self, at: [i32; 2]) -> Chunk {
        let chunk = self.level.chunk_ref(self.host, at);
        let snapshot = chunk.and_then(|chunk| chunk.snapshot(self.host));
        let blocks = snapshot.map(|snapshot| ChunkBlocks {
            bottom: snapshot.min_y(),
            covers: [const { Slot::new(UNKNOWN) }; 256],
            ground: ground::known(self.dimension, at),
            snapshot,
        });
        Chunk { at, blocks }
    }

    /// Whether a column sees the sky from a height on. `None` if its chunk is not loaded.
    fn sees_sky(&self, [x, y, z]: Pos) -> Option<bool> {
        self.chunk(x, z, |chunk| y >= chunk.cover(&self.tables.cells, x, z))
    }

    /// Ground level of a column. `None` if its chunk is not loaded.
    pub fn ground(&self, x: i32, z: i32) -> Option<i32> {
        self.chunk(x, z, |chunk| match &chunk.ground {
            Some(heights) => heights[ground::cell_index(x, z)],
            None => ground::measure_cell(&chunk.snapshot, &self.tables.cells, x, z),
        })
    }

    /// The changes of a column as the rooms need them, from the top down: for each block its cell
    /// before the first of them and its cell now.
    pub(crate) fn changes(&self, column: &Column) -> Vec<(Pos, Cell, Cell)> {
        let [x, z] = column.at;
        let cells = &self.tables.cells;
        let mut told = Vec::new();
        let read = self.chunk(x, z, |chunk| {
            let highest = column.blocks.last_key_value().map_or(i32::MIN, |(y, _)| *y);
            let old = |y: i32| match column.blocks.get(&y) {
                Some(change) => Some(change.old),
                None => chunk.state(x, y, z),
            };
            let top = chunk.surface(x, z).max(highest.saturating_add(1));
            let cover_before = chunk.cover_below(cells, top, old);
            let cover = chunk.cover(cells, x, z);
            for (&y, change) in column.blocks.iter().rev() {
                let new = chunk.state(x, y, z).unwrap_or(change.new);
                let after = seen(cells, new, y, cover);
                if !cells.alike(change.old, new) {
                    told.push(([x, y, z], seen(cells, change.old, y, cover_before), after));
                } else if column.was_seen {
                    // It is what it was, but a search has seen something else.
                    let kind = match after.kind {
                        Kind::Wall => Kind::Open,
                        _ => Kind::Wall,
                    };
                    let other = Cell { kind, ..after };
                    told.push(([x, y, z], after, other));
                    told.push(([x, y, z], other, after));
                }
            }
        });
        if read.is_none() {
            let lost = |(&y, &change)| lost_change(cells, [x, y, z], change);
            told.extend(column.blocks.iter().rev().map(lost));
        }
        told
    }
}

/// A change in a chunk that is gone, so that nobody knows what was above the block. As if that
/// was the sky: then the rooms look at the column once the chunk is back.
pub(crate) fn lost_change(
    cells: &CellTable,
    p: Pos,
    Change { old, new }: Change,
) -> (Pos, Cell, Cell) {
    let bare = |state| lit(cells.cell(state), !cells.covers_sky(state));
    (p, bare(old), bare(new))
}

impl Blocks for View<'_> {
    fn cell(&self, [x, y, z]: Pos) -> Cell {
        let cells = &self.tables.cells;
        let read = self.chunk(x, z, |chunk| {
            if y < chunk.bottom {
                return BOTTOM;
            }
            let cell = chunk
                .state(x, y, z)
                .map_or(cell(Kind::Open, 0.0), |state| cells.cell(state));
            lit(
                cell,
                cell.kind == Kind::Open && y >= chunk.cover(cells, x, z),
            )
        });
        read.unwrap_or(UNLOADED)
    }

    /// 0 where it is not known.
    fn depth_k(&self, [x, y, z]: Pos) -> f32 {
        if !self.has_depth {
            return 0.0;
        }
        let Some(below) = self.ground(x, z).map(|ground| ground - y) else {
            return 0.0;
        };
        // The block itself may be the top of the column.
        let open_sky = below <= 0 || self.sees_sky([x, y + 1, z]) == Some(true);
        ambient::depth_factor(&self.tables.constants, below as f32, open_sky)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::Changes;
    use crate::data;
    use crate::state::OVERWORLD;
    use crate::test_host::{
        AIR, BARS, BURNER_LIT, Block, DOOR, GLASS, HEIGHT, LEAVES, MIN_Y, STONE, TestHost,
    };

    fn with_view<R>(host: &TestHost, f: impl FnOnce(&View) -> R) -> R {
        let tables = data::tables();
        f(&View::new(host, host.level_ref(), OVERWORLD, &tables))
    }

    fn kinds<const N: usize>(host: &TestHost, cells: [Pos; N]) -> [Kind; N] {
        with_view(host, |view| cells.map(|p| view.cell(p).kind))
    }

    fn world() -> TestHost {
        let mut host = TestHost::running();
        host.add_chunk([0, 0], 64);
        host
    }

    #[test]
    fn only_what_covers_the_sky_hides_it() {
        let mut host = world();
        host.put([1, 80, 1], LEAVES);
        host.put([2, 80, 2], BARS);
        host.put([2, 82, 2], LEAVES);
        host.put([3, 80, 3], GLASS);
        let [under_leaves, leaves] = kinds(&host, [[1, 70, 1], [1, 80, 1]]);
        assert_eq!([under_leaves, leaves], [Kind::Sky; 2]);
        // Bars cover themselves too.
        let column = [[2, 79, 2], [2, 80, 2], [2, 81, 2], [2, 82, 2]];
        let expected = [Kind::Open, Kind::Open, Kind::Sky, Kind::Sky];
        assert_eq!(kinds(&host, column), expected);
        let column = [[3, 79, 3], [3, 80, 3], [3, 81, 3]];
        assert_eq!(kinds(&host, column), [Kind::Open, Kind::Wall, Kind::Sky]);
    }

    #[test]
    fn the_world_ends_in_walls_below_and_in_sky_above() {
        let host = world();
        let cells = [
            [0, MIN_Y - 1, 0],
            [0, MIN_Y, 0],
            [0, MIN_Y + HEIGHT, 0],
            [16, 64, 0],
        ];
        let expected = [Kind::Wall, Kind::Open, Kind::Sky, Kind::Unloaded];
        assert_eq!(kinds(&host, cells), expected);
    }

    #[test]
    fn a_chunk_is_read_once() {
        let host = world();
        let before = host.snapshots.get();
        with_view(&host, |view| {
            for x in -8..24 {
                view.cell([x, 64, 3]);
                view.depth_k([x, 62, 3]);
            }
        });
        assert_eq!(host.snapshots.get(), before + 1);
    }

    #[test]
    fn depth_counts_from_the_ground_and_not_under_the_sky() {
        let mut host = world();
        host.put([5, 52, 5], AIR);
        let constants = data::tables().constants;
        with_view(&host, |view| {
            assert_eq!(view.depth_k([5, 64, 5]), 0.0);
            let cellar = ambient::depth_factor(&constants, 12.0, false);
            assert_eq!(view.depth_k([5, 52, 5]), cellar);
            assert_eq!(view.depth_k([5, 63, 5]), 0.0);
        });
    }

    /// Changes blocks in the given order, all before the rooms hear of them.
    fn told(host: &mut TestHost, blocks: &[(Pos, Block)]) -> Vec<(Pos, Kind, Kind)> {
        let mut changes = Changes::default();
        for &(p, block) in blocks {
            let old = host.put(p, block);
            changes.add(p, old.state(), block.state());
        }
        let column = changes.next().unwrap();
        assert!(changes.is_empty(), "one column at a time");
        let told = with_view(host, |view| view.changes(&column));
        let kinds = |(p, old, new): (Pos, Cell, Cell)| (p, old.kind, new.kind);
        told.into_iter().map(kinds).collect()
    }

    #[test]
    fn a_change_knows_the_sky_before_and_after() {
        use Kind::{Open, Sky, Wall};
        let mut host = world();
        let (low, high) = ([4, 66, 4], [4, 70, 4]);
        assert_eq!(told(&mut host, &[(high, GLASS)]), [(high, Sky, Wall)]);
        assert_eq!(told(&mut host, &[(low, STONE)]), [(low, Open, Wall)]);
        // The roof goes and what is below it as well.
        let both = [(low, AIR), (high, AIR)];
        assert_eq!(
            told(&mut host, &both),
            [(high, Wall, Sky), (low, Wall, Sky)]
        );
        // A roof over a new wall, whatever comes first.
        for both in [[(low, STONE), (high, BARS)], [(high, BARS), (low, STONE)]] {
            assert_eq!(
                told(&mut host, &both),
                [(high, Sky, Open), (low, Sky, Wall)]
            );
            told(&mut host, &[(low, AIR), (high, AIR)]);
        }
        // Bars in place of glass.
        told(&mut host, &[(high, GLASS)]);
        assert_eq!(told(&mut host, &[(high, BARS)]), [(high, Wall, Open)]);
    }

    #[test]
    fn a_change_taken_back_is_told_only_if_a_search_may_have_seen_it() {
        let mut host = world();
        let p = [4, 70, 4];
        assert_eq!(told(&mut host, &[(p, STONE), (p, AIR)]), []);
        let mut changes = Changes::default();
        changes.add(p, AIR.state(), STONE.state());
        changes.add(p, STONE.state(), AIR.state());
        changes.end_round();
        let column = changes.next().unwrap();
        let told = with_view(&host, |view| view.changes(&column));
        assert_eq!(told.len(), 2);
        assert_eq!((told[0].1, told[0].2), (told[1].2, told[1].1));
        assert_eq!(told[0].1.kind, Kind::Sky);
    }

    #[test]
    fn a_change_in_a_lost_chunk_counts_as_under_the_sky() {
        let mut host = world();
        let mut changes = Changes::default();
        changes.add([4, 70, 4], AIR.state(), DOOR.state());
        changes.add([4, 65, 4], BARS.state(), BURNER_LIT.state());
        host.levels[0].chunks.clear();
        let column = changes.next().unwrap();
        let told = with_view(&host, |view| view.changes(&column));
        let kinds: Vec<_> = told.iter().map(|c| (c.1.kind, c.2.kind)).collect();
        assert_eq!(kinds, [(Kind::Sky, Kind::Door), (Kind::Open, Kind::Sky)]);
        assert_eq!(told[1].2.heat, 8000.0);
    }
}
