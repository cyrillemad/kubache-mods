//! Changed blocks on their way to the rooms.
//!
//! The hook knows the old state of a block, but whether a cell saw the sky depends on the whole
//! column above it, which is too much work for a hook. So the changes wait here by column and are
//! told together, when the world has the last state of all of them.

use std::collections::{BTreeMap, HashMap, VecDeque};

use climate_rules::search::Pos;
use mod_api::BlockState;

/// The state of a block before the first of its waiting changes, and after the last one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Change {
    pub old: BlockState,
    pub new: BlockState,
}

/// The changes of one column by height.
#[derive(Debug, PartialEq)]
pub(crate) struct Column {
    pub at: [i32; 2],
    pub blocks: BTreeMap<i32, Change>,
    round: u32,
    /// Whether rooms were searched since the first change: they may have read a state in between.
    pub was_seen: bool,
}

#[derive(Default)]
pub(crate) struct Changes {
    columns: HashMap<[i32; 2], Column>,
    /// The order of the columns. An entry without its column means nothing.
    order: VecDeque<[i32; 2]>,
    round: u32,
}

impl Changes {
    pub fn add(&mut self, [x, y, z]: Pos, old: BlockState, new: BlockState) {
        let at = [x, z];
        let column = self.columns.entry(at).or_insert_with(|| {
            self.order.push_back(at);
            Column {
                at,
                blocks: BTreeMap::new(),
                round: self.round,
                was_seen: false,
            }
        });
        let change = column.blocks.entry(y).or_insert(Change { old, new });
        change.new = new;
    }

    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    pub fn len(&self) -> usize {
        self.columns.len()
    }

    pub fn next(&mut self) -> Option<Column> {
        while let Some(at) = self.order.pop_front() {
            if let Some(mut column) = self.columns.remove(&at) {
                column.was_seen = column.round != self.round;
                return Some(column);
            }
        }
        None
    }

    /// Takes out what waits in a chunk that goes away.
    pub fn take_chunk(&mut self, [cx, cz]: [i32; 2]) -> Vec<(Pos, Change)> {
        if self.is_empty() {
            return Vec::new();
        }
        let columns = (0..256).filter_map(|i| {
            let at = [cx * 16 + (i & 15), cz * 16 + (i >> 4)];
            self.columns.remove(&at)
        });
        let blocks = |column: Column| {
            let [x, z] = column.at;
            let blocks = column.blocks.into_iter();
            blocks.map(move |(y, change)| ([x, y, z], change))
        };
        columns.flat_map(blocks).collect()
    }

    /// The rooms may be searched from here on.
    pub fn end_round(&mut self) {
        self.round = self.round.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::{AIR, GLASS, STONE};

    #[test]
    fn a_block_keeps_its_first_old_state_and_its_last_new_one() {
        let mut changes = Changes::default();
        changes.add([1, 5, 2], AIR.state(), STONE.state());
        changes.add([1, 7, 2], AIR.state(), STONE.state());
        changes.add([1, 5, 2], STONE.state(), GLASS.state());
        changes.add([9, 5, 2], AIR.state(), STONE.state());
        let column = changes.next().unwrap();
        assert_eq!(column.at, [1, 2]);
        let change = |old: crate::test_host::Block, new: crate::test_host::Block| Change {
            old: old.state(),
            new: new.state(),
        };
        let blocks = [(5, change(AIR, GLASS)), (7, change(AIR, STONE))];
        assert_eq!(column.blocks, blocks.into());
        assert_eq!(changes.next().unwrap().at, [9, 2]);
        assert_eq!(changes.next(), None);
    }

    #[test]
    fn a_column_that_outlasts_a_search_says_so() {
        let mut changes = Changes::default();
        for x in 0..2 {
            changes.add([x, 5, 0], AIR.state(), STONE.state());
        }
        assert!(!changes.next().unwrap().was_seen);
        changes.end_round();
        changes.add([2, 5, 0], AIR.state(), STONE.state());
        assert!(changes.next().unwrap().was_seen);
        assert!(!changes.next().unwrap().was_seen);
    }

    #[test]
    fn a_chunk_takes_its_changes_along() {
        let mut changes = Changes::default();
        for p in [[-1, 5, 3], [-1, 6, 3], [-16, 5, 15], [0, 5, 3]] {
            changes.add(p, AIR.state(), STONE.state());
        }
        let mut gone: Vec<Pos> = changes.take_chunk([-1, 0]).iter().map(|c| c.0).collect();
        gone.sort();
        assert_eq!(gone, [[-16, 5, 15], [-1, 5, 3], [-1, 6, 3]]);
        // The place in the order is taken again without a second turn.
        changes.add([-1, 5, 3], AIR.state(), STONE.state());
        let order: Vec<_> = std::iter::from_fn(|| changes.next())
            .map(|c| c.at)
            .collect();
        assert_eq!(order, [[-1, 3], [0, 3]]);
    }
}
