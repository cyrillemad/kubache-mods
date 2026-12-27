//! Changed blocks whose cells below are still to be looked at: the sky above them may have opened
//! or closed.
//!
//! There is one walk at most for every start, and one that comes past another start takes it over,
//! so the work is bounded by the blocks of the changed columns, however often they change.

use std::collections::{BTreeMap, VecDeque};

use super::Wait;
use crate::search::{FxMap, Pos};

/// A changed block matters to the light this far below: the height of a world.
const REACH: u32 = 384;

/// A walk down from the block `at`, which has been looked at.
pub(super) struct Column {
    pub at: Pos,
    pub wait: Wait,
    /// Cells still to look at.
    pub left: u32,
}

impl Column {
    pub fn under(p: Pos, wait: Wait) -> Self {
        Column {
            at: p,
            wait,
            left: REACH,
        }
    }
}

/// The walks of one column of the world by the height of their starts.
type Starts = BTreeMap<i32, Column>;

#[derive(Default)]
pub(super) struct Columns {
    waiting: FxMap<[i32; 2], Starts>,
    /// The order of `waiting`, every column once.
    order: VecDeque<[i32; 2]>,
    /// What is left of the column whose turn it is. Later changes wait for its next turn, so that
    /// they cannot keep the others from theirs.
    turn: Starts,
    /// A walk that was interrupted.
    walking: Option<Column>,
    len: usize,
}

impl Columns {
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn push(&mut self, column: Column) {
        let [x, y, z] = column.at;
        let starts = self.waiting.entry([x, z]).or_insert_with(|| {
            self.order.push_back([x, z]);
            Starts::new()
        });
        match starts.get_mut(&y) {
            Some(same) => same.merge(&column),
            None => {
                starts.insert(y, column);
                self.len += 1;
            }
        }
    }

    /// Begins the turn of the next column; `None` if there is none.
    pub fn next_turn(&mut self) -> Option<[i32; 2]> {
        let at = self.order.pop_front()?;
        self.turn = self.waiting.remove(&at).unwrap_or_default();
        Some(at)
    }

    /// Forgets the walks of this turn.
    pub fn skip_turn(&mut self) {
        self.len -= self.turn.len();
        self.turn.clear();
    }

    /// The next walk of this turn, from the top down.
    pub fn take(&mut self) -> Option<Column> {
        let next = self.walking.take();
        let next = next.or_else(|| self.turn.pop_last().map(|(_, column)| column))?;
        self.len -= 1;
        Some(next)
    }

    /// Puts back the walk that `take` gave.
    pub fn interrupt(&mut self, column: Column) {
        self.len += 1;
        self.walking = Some(column);
    }

    /// Takes over the walks that start where this one is now: they would see the same.
    pub fn take_over(&mut self, column: &mut Column) {
        let [x, y, z] = column.at;
        let waiting = self.waiting.get_mut(&[x, z]);
        for starts in waiting.into_iter().chain([&mut self.turn]) {
            if let Some(same) = starts.remove(&y) {
                column.merge(&same);
                self.len -= 1;
            }
        }
    }
}

impl Column {
    fn merge(&mut self, same: &Column) {
        self.wait = self.wait.and(Some(same.wait));
        self.left = self.left.max(same.left);
    }
}
