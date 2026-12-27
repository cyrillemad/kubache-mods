//! A made-up world for the room tests: hollow boxes under the sky (or in endless rock-free dark),
//! single cells set by hand and unloaded chunks.

use std::collections::{HashMap, HashSet};

use crate::search::{Blocks, Cell, Kind, Pos};

pub fn cell(kind: Kind, loss: f32) -> Cell {
    Cell {
        kind,
        loss,
        heat: 0.0,
    }
}

pub fn air() -> Cell {
    cell(Kind::Open, 0.0)
}

pub fn wall(loss: f32) -> Cell {
    cell(Kind::Wall, loss)
}

/// Interior cells are `min..min + size`; the shell is one block thick, edges and corners included.
struct Shell {
    min: Pos,
    size: Pos,
    wall: f32,
    floor: f32,
}

#[derive(Default)]
pub struct TestWorld {
    boxes: Vec<Shell>,
    set: HashMap<Pos, Cell>,
    unloaded: HashSet<[i32; 2]>,
    underground: bool,
    depth_k: f32,
    depth_slope: f32,
    depth_asked: std::cell::Cell<u32>,
}

impl TestWorld {
    /// Nothing but sky.
    pub fn empty() -> Self {
        TestWorld {
            depth_k: 1.0,
            ..Default::default()
        }
    }

    pub fn boxed(size: Pos, wall: f32, floor: f32) -> Self {
        let mut world = Self::empty();
        world.add_box([0, 0, 0], size, wall, floor);
        world
    }

    /// Where boxes touch, an interior wins over a shell and the earlier shell over the later.
    pub fn add_box(&mut self, min: Pos, size: Pos, wall: f32, floor: f32) {
        self.boxes.push(Shell {
            min,
            size,
            wall,
            floor,
        });
    }

    pub fn set(&mut self, p: Pos, c: Cell) {
        self.set.insert(p, c);
    }

    pub fn unload(&mut self, chunk: [i32; 2]) {
        self.unloaded.insert(chunk);
    }

    pub fn load(&mut self, chunk: [i32; 2]) {
        self.unloaded.remove(&chunk);
    }

    /// Without a sky everything outside the boxes is open.
    pub fn sky_above(&mut self, sky: bool) {
        self.underground = !sky;
    }

    pub fn set_depth_k(&mut self, k: f32) {
        self.depth_k = k;
    }

    /// Makes `depth_k` grow by `slope` with every block of height above 0.
    pub fn set_depth_slope(&mut self, slope: f32) {
        self.depth_slope = slope;
    }

    /// How many times `depth_k` was called.
    pub fn depth_asked(&self) -> u32 {
        self.depth_asked.get()
    }
}

impl Blocks for TestWorld {
    fn cell(&self, p: Pos) -> Cell {
        if self.unloaded.contains(&[p[0] >> 4, p[2] >> 4]) {
            return cell(Kind::Unloaded, 0.0);
        }
        if let Some(&c) = self.set.get(&p) {
            return c;
        }
        let mut shell = None;
        for b in &self.boxes {
            let inside =
                |a: usize, grow: i32| p[a] >= b.min[a] - grow && p[a] < b.min[a] + b.size[a] + grow;
            if (0..3).all(|a| inside(a, 0)) {
                return air();
            }
            if shell.is_none() && (0..3).all(|a| inside(a, 1)) {
                shell = Some(wall(if p[1] < b.min[1] { b.floor } else { b.wall }));
            }
        }
        shell.unwrap_or_else(|| {
            cell(
                if self.underground {
                    Kind::Open
                } else {
                    Kind::Sky
                },
                0.0,
            )
        })
    }

    fn depth_k(&self, p: Pos) -> f32 {
        self.depth_asked.set(self.depth_asked.get() + 1);
        self.depth_k + self.depth_slope * p[1] as f32
    }
}
