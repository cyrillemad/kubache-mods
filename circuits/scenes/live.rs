//! What goes on in a scene by itself: the circuits, and what hears them.

use std::cell::RefCell;
use std::collections::BTreeMap;

use circuit_rules::geometry::{Pos, Side};
use circuits::bench::{Around, Bench, Beside};
use circuits::parts::{height, item_id};
use create_engine::ponder::geom::{self, Aabb, v3};
use create_engine::ponder::live::{Live, LiveFace};
use create_engine::ponder::world::{State, World};
use create_engine::schematic::Nbt;

use crate::wiring;

pub fn at(pos: Pos) -> geom::Pos {
    geom::at(pos[0], pos[1], pos[2])
}

/// What a block of a scene is to the circuits. A scene has no others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Air,
    /// A full block: parts lie on it, and a strong signal goes through.
    Plain,
    /// Gives 15 while it is on.
    Source,
    Dust,
    /// A full block too.
    Lamp,
    Nixie,
    Clutch,
    /// It turns if a motor in its line does.
    Turning,
    Wiring,
}

pub fn known(state: &State) -> Option<Role> {
    Some(match state.name.as_str() {
        "minecraft:air" => Role::Air,
        "minecraft:smooth_stone" | "minecraft:white_concrete" | "minecraft:snow_block" => {
            Role::Plain
        }
        "minecraft:lever" => Role::Source,
        "minecraft:redstone_wire" => Role::Dust,
        "minecraft:redstone_lamp" => Role::Lamp,
        "create:nixie_tube" => Role::Nixie,
        "create:clutch" => Role::Clutch,
        "create:creative_motor" | "create:shaft" | "create:cogwheel" => Role::Turning,
        wiring::ID => Role::Wiring,
        _ => return None,
    })
}

/// The side a lever hangs on.
fn support(state: &State) -> Side {
    let facing = match state.get("facing") {
        Some("south") => Side::South,
        Some("west") => Side::West,
        Some("east") => Side::East,
        _ => Side::North,
    };
    match state.get("face") {
        Some("floor") => Side::Down,
        Some("ceiling") => Side::Up,
        _ => facing.opposite(),
    }
}

/// The blocks of a scene as the circuits see them.
struct Yard<'a>(&'a World);

impl Yard<'_> {
    fn role(&self, pos: Pos) -> Role {
        self.0.state(at(pos)).and_then(known).unwrap_or(Role::Air)
    }

    fn is(&self, pos: Pos, key: &str, value: &str) -> bool {
        let state = self.0.state(at(pos));
        state.is_some_and(|state| state.get(key) == Some(value))
    }
}

impl Yard<'_> {
    fn power(&self, pos: Pos) -> u8 {
        let state = self.0.state(at(pos));
        let power = state.and_then(|state| state.get("power"));
        power.and_then(|power| power.parse().ok()).unwrap_or(0)
    }

    /// Whether the dust at `pos` gives its level to the block on `side` of it.
    fn leads(&self, pos: Pos, side: Side) -> bool {
        let key = match side {
            Side::Down => return true,
            Side::Up => return false,
            Side::North => "north",
            Side::South => "south",
            Side::West => "west",
            Side::East => "east",
        };
        self.is(pos, key, "side")
    }
}

impl Around for Yard<'_> {
    fn block(&self, pos: Pos) -> Option<Beside> {
        Some(match self.role(pos) {
            Role::Air | Role::Wiring => Beside::Nothing,
            Role::Plain => Beside::Solid { joins: false },
            Role::Lamp => Beside::Solid { joins: true },
            Role::Dust => Beside::Dust(self.power(pos)),
            Role::Source | Role::Nixie | Role::Clutch => Beside::Other { joins: true },
            Role::Turning => Beside::Other { joins: false },
        })
    }

    fn signal(&self, pos: Pos, side: Side) -> u8 {
        match self.role(pos) {
            Role::Source if self.is(pos, "powered", "true") => 15,
            Role::Dust if self.leads(pos, side.opposite()) => self.power(pos),
            _ => 0,
        }
    }

    fn direct_signal(&self, pos: Pos, side: Side) -> u8 {
        let hangs = |state| support(state) == side.opposite();
        match self.role(pos) {
            Role::Dust => self.signal(pos, side),
            Role::Source if self.0.state(at(pos)).is_some_and(hangs) => self.signal(pos, side),
            _ => 0,
        }
    }
}

/// What the blocks of a scene get, from each other and from the circuits.
struct Redstone<'a> {
    yard: Yard<'a>,
    bench: &'a mut Bench,
}

impl Redstone<'_> {
    /// The signal that the block at `pos` gets beside it, as the game finds it. Dust does not hear
    /// other dust so.
    fn level(&mut self, pos: Pos, hears_dust: bool) -> u8 {
        let levels = Side::ALL.map(|side| {
            let from = side.step(pos);
            match self.yard.role(from) {
                Role::Plain | Role::Lamp => {
                    let strong = Side::ALL.map(|side| {
                        let from = side.step(from);
                        self.given(from, side, true, hears_dust)
                    });
                    strong.into_iter().max().unwrap_or(0)
                }
                _ => self.given(from, side, false, hears_dust),
            }
        });
        levels.into_iter().max().unwrap_or(0)
    }

    fn given(&mut self, from: Pos, side: Side, direct: bool, hears_dust: bool) -> u8 {
        match self.yard.role(from) {
            Role::Wiring => self.bench.answer(from, side.opposite(), direct),
            Role::Dust if !hears_dust => 0,
            _ if direct => self.yard.direct_signal(from, side),
            _ => self.yard.signal(from, side),
        }
    }
}

/// The levels of all dust: what each gets, or one less than the dust beside it.
fn dust(world: &World, bench: &mut Bench) -> Vec<(Pos, u8)> {
    let mut redstone = Redstone {
        yard: Yard(world),
        bench,
    };
    let dust = positions(world).filter(|pos| Yard(world).role(*pos) == Role::Dust);
    let mut levels: BTreeMap<Pos, u8> = dust.map(|pos| (pos, redstone.level(pos, false))).collect();
    // The strongest first: each settles what is beside it.
    for level in (2..=15).rev() {
        let here: Vec<_> = levels
            .iter()
            .filter(|(_, l)| **l == level)
            .map(|(pos, _)| *pos)
            .collect();
        for pos in here {
            for side in [Side::North, Side::South, Side::West, Side::East] {
                if let Some(beside) = levels.get_mut(&side.step(pos)) {
                    *beside = (*beside).max(level - 1);
                }
            }
        }
    }
    levels.into_iter().collect()
}

/// Changes a property of a block.
fn set(world: &mut World, pos: Pos, key: &str, value: impl std::fmt::Display) {
    if let Some(state) = world.state(at(pos)).cloned() {
        world.put(at(pos), state.with(key, value));
    }
}

/// Each motor turns the line in front of it, up to a clutch with a signal.
fn turn(world: &mut World) {
    let mut speeds = BTreeMap::new();
    let mut motors = Vec::new();
    for pos in positions(world) {
        match Yard(world).role(pos) {
            Role::Clutch => {
                speeds.insert(pos, (0.0, None));
            }
            Role::Turning => {
                let motor = world.state(at(pos)).filter(|s| s.name.ends_with("motor"));
                let front = motor.and_then(|motor| {
                    let facing = |f: &geom::Face| motor.get("facing") == Some(f.name());
                    geom::Face::ALL.into_iter().find(facing)
                });
                match front {
                    Some(front) => motors.push((at(pos), front)),
                    None => {
                        speeds.insert(pos, (0.0, None));
                    }
                }
            }
            _ => {}
        }
    }
    for (motor, front) in motors {
        let speed = world.entity(motor).map_or(0.0, |motor| motor.speed());
        let mut pos = motor.relative(front, 1);
        while let Some(turned) = speeds.get_mut(&pos.array()) {
            *turned = (speed, Some(front.opposite()));
            if Yard(world).is(pos.array(), "powered", "true") {
                break;
            }
            pos = pos.relative(front, 1);
        }
    }
    for (pos, (speed, source)) in speeds {
        let Some(entity) = world.entity_mut(at(pos)) else {
            continue;
        };
        entity.put_float("Speed", speed);
        if let Some(source) = source {
            let [x, y, z] = at(pos).relative(source, 1).array();
            let source = [("X", x), ("Y", y), ("Z", z)].map(|(key, n)| (key, Nbt::Int(n)));
            entity
                .nbt
                .insert("Source".to_owned(), Nbt::compound(source));
        }
    }
}

/// The blocks of a scene begin at 0.
pub fn positions(world: &World) -> impl Iterator<Item = Pos> + use<> {
    let [x, y, z] = world.size();
    (0..y).flat_map(move |y| (0..z).flat_map(move |z| (0..x).map(move |x| [x, y, z])))
}

/// The living part of every scene of the mod.
#[derive(Default)]
pub struct Wired {
    /// It draws too, and then only reads.
    bench: RefCell<Bench>,
    /// The wiring as the bench has it.
    laid: BTreeMap<Pos, State>,
    /// Lamps that got no signal any more, and in how many ticks they go out.
    fading: BTreeMap<Pos, u32>,
}

/// How long a lamp is lit without a signal, in ticks.
const FADING: u32 = 4;

impl Wired {
    pub fn new() -> Self {
        Wired {
            bench: RefCell::new(Bench::new()),
            ..Wired::default()
        }
    }

    /// Gives the bench the wiring that the storyboard has put or changed.
    fn lay(&mut self, world: &World) {
        let now = positions(world).filter_map(|pos| {
            let state = world.state(at(pos))?;
            (known(state) == Some(Role::Wiring)).then(|| (pos, state.clone()))
        });
        let now: BTreeMap<_, _> = now.collect();
        let bench = self.bench.get_mut();
        for pos in self.laid.keys().filter(|pos| !now.contains_key(*pos)) {
            bench.lay(*pos, &BTreeMap::new(), &Yard(world));
        }
        for (pos, state) in &now {
            if self.laid.get(pos) != Some(state) {
                bench.lay(*pos, &wiring::parts(state), &Yard(world));
            }
        }
        self.laid = now;
    }

    /// Takes away the parts whose block to lie on is gone.
    fn drop_loose(world: &mut World) {
        for pos in positions(world) {
            let Some(state) = world.state(at(pos)) else {
                continue;
            };
            let is_loose = |side: &Side| {
                let under = Yard(world).role(side.step(pos));
                !matches!(under, Role::Plain | Role::Lamp)
            };
            let loose: Vec<_> = wiring::parts(state).into_keys().filter(is_loose).collect();
            if loose.is_empty() {
                continue;
            }
            let left = loose
                .into_iter()
                .fold(state.clone(), |left, side| wiring::with(left, side, None));
            let is_empty = wiring::parts(&left).is_empty();
            world.put(at(pos), if is_empty { State::air() } else { left });
        }
    }

    fn light(&mut self, world: &mut World, pos: Pos, level: u8) {
        let is_lit = Yard(world).is(pos, "lit", "true");
        if level > 0 || !is_lit {
            self.fading.remove(&pos);
            if level > 0 && !is_lit {
                set(world, pos, "lit", true);
            }
            return;
        }
        let left = self.fading.entry(pos).or_insert(FADING + 1);
        *left -= 1;
        if *left == 0 {
            self.fading.remove(&pos);
            set(world, pos, "lit", false);
        }
    }

    /// Dust, lamps, tubes and clutches hear the circuits and each other.
    fn hear(&mut self, world: &mut World) {
        for (pos, level) in dust(world, self.bench.get_mut()) {
            if Yard(world).power(pos) != level {
                set(world, pos, "power", level);
            }
        }
        for pos in positions(world) {
            let role = Yard(world).role(pos);
            if !matches!(role, Role::Lamp | Role::Nixie | Role::Clutch) {
                continue;
            }
            let mut redstone = Redstone {
                yard: Yard(world),
                bench: self.bench.get_mut(),
            };
            let level = redstone.level(pos, true);
            match role {
                Role::Lamp => self.light(world, pos, level),
                Role::Clutch => set(world, pos, "powered", level > 0),
                _ => {
                    if let Some(tube) = world.entity_mut(at(pos)) {
                        tube.put_int("RedstoneStrength", level.into());
                    }
                }
            }
        }
        turn(world);
    }
}

impl Live for Wired {
    fn begin(&mut self, _: &mut World) {
        *self = Wired::new();
    }

    fn tick(&mut self, world: &mut World) {
        Self::drop_loose(world);
        self.lay(world);
        self.bench.get_mut().tick(&Yard(world));
        self.hear(world);
    }

    fn draws(&self, state: &State) -> bool {
        state.name == wiring::ID
    }

    fn faces(&self, _: &World, at: geom::Pos) -> Vec<LiveFace> {
        let facets = self.bench.borrow_mut().facets(at.array()).into_iter();
        let corner = at.corner();
        let faces = facets.map(|facet| LiveFace {
            corners: facet
                .corners
                .map(|[x, y, z]| corner + v3(x.into(), y.into(), z.into())),
            rgb: facet.rgb,
            sprite: facet.sprite,
            uv: facet.uv,
        });
        faces.collect()
    }

    fn boxes(&self, world: &World, at: geom::Pos) -> Vec<Aabb> {
        let parts = world.state(at).map(wiring::parts).unwrap_or_default();
        let boxes = parts.into_iter().map(|(side, part)| {
            let (mut low, mut high) = ([0.0; 3], [1.0; 3]);
            let (axis, h) = (side as usize / 2, height(part));
            // Sides go down, up, north, south, west, east.
            let axis = [1, 2, 0][axis];
            if (side as usize).is_multiple_of(2) {
                high[axis] = h;
            } else {
                low[axis] = 1.0 - h;
            }
            Aabb::new(v3(low[0], low[1], low[2]), v3(high[0], high[1], high[2]))
        });
        boxes.collect()
    }

    /// The first of them, a wire before a gate.
    fn item(&self, world: &World, at: geom::Pos) -> Option<String> {
        let parts = wiring::parts(world.state(at)?);
        let is_gate = |part: &&_| matches!(part, circuit_rules::graph::Part::Gate(_));
        parts
            .values()
            .min_by_key(is_gate)
            .map(|part| item_id(*part))
    }
}

#[cfg(test)]
mod tests {
    use circuit_rules::gate::Kind;
    use create_engine::ponder::geom::Face;
    use create_engine::ponder::live::Foreign;
    use create_engine::ponder::scene::Scene;

    use super::*;
    use crate::stage::{
        RED, clutch, dust, floor, gate, lamp, lever, motor, nixie, plate, stone, turning,
    };

    /// A world with its living part, without a storyboard.
    struct Yards {
        world: World,
        wired: Wired,
    }

    impl Yards {
        fn of(build: impl FnOnce(&mut World)) -> Self {
            let mut yards = Yards {
                world: World::built(build),
                wired: Wired::new(),
            };
            yards.run(1);
            yards
        }
        fn run(&mut self, ticks: u32) {
            (0..ticks).for_each(|_| self.wired.tick(&mut self.world));
        }
        fn put(&mut self, pos: Pos, state: State) {
            self.world.put(at(pos), state);
        }
        fn get(&self, pos: Pos, key: &str) -> String {
            let state = self.world.state(at(pos));
            state.and_then(|s| s.get(key)).unwrap_or("-").to_owned()
        }
        fn switch(&mut self, pos: Pos, is_on: bool) {
            let state = self.world.state(at(pos)).cloned().unwrap();
            self.put(pos, state.with("powered", is_on));
        }
        fn lit(&self, pos: Pos) -> bool {
            self.get(pos, "lit") == "true"
        }
    }

    #[test]
    fn a_lamp_goes_out_four_ticks_later() {
        let mut yards = Yards::of(|w| {
            plate(w, [4, 1]);
            w.put(geom::at(0, 1, 0), lever());
            w.put(geom::at(1, 1, 0), floor(RED));
            w.put(geom::at(2, 1, 0), lamp());
        });
        assert!(!yards.lit([2, 1, 0]));
        yards.switch([0, 1, 0], true);
        yards.run(1);
        assert!(yards.lit([2, 1, 0]), "at once");
        yards.switch([0, 1, 0], false);
        let lit = [0; 6].map(|_| {
            yards.run(1);
            yards.lit([2, 1, 0])
        });
        assert_eq!(lit, [true, true, true, true, false, false]);
    }

    #[test]
    fn a_signal_goes_through_stone_to_a_lamp() {
        let mut yards = Yards::of(|w| {
            plate(w, [4, 2]);
            // A wire gives a strong signal to the stone it lies on, and that to the lamp.
            w.put(geom::at(1, 1, 0), stone());
            w.put(geom::at(1, 2, 0), floor(RED));
            w.put(geom::at(2, 1, 0), lamp());
            // A lever on a stone does the same, but not for a lamp further off.
            w.put(geom::at(0, 1, 0), stone());
            w.put(geom::at(0, 2, 0), lever());
            w.put(geom::at(0, 1, 1), lamp());
            w.put(geom::at(3, 1, 1), lamp());
        });
        yards.switch([0, 2, 0], true);
        yards.run(1);
        assert!(yards.lit([2, 1, 0]) && yards.lit([0, 1, 1]));
        assert!(!yards.lit([3, 1, 1]));
    }

    #[test]
    fn dust_loses_one_a_block() {
        let mut yards = Yards::of(|w| {
            plate(w, [19, 1]);
            w.put(geom::at(0, 1, 0), lever());
            (1..18).for_each(|x| w.put(geom::at(x, 1, 0), dust()));
            w.put(geom::at(18, 1, 0), nixie());
        });
        yards.switch([0, 1, 0], true);
        yards.run(1);
        let levels: Vec<_> = (1..18).map(|x| yards.get([x, 1, 0], "power")).collect();
        let expected: Vec<_> = (1..18).map(|x| (16 - x).max(0).to_string()).collect();
        assert_eq!(levels, expected);
        yards.switch([0, 1, 0], false);
        yards.run(1);
        assert_eq!(yards.get([1, 1, 0], "power"), "0");
    }

    fn shown(yards: &Yards, pos: Pos) -> i32 {
        let nbt = &yards.world.entity(at(pos)).unwrap().nbt;
        match nbt.get("RedstoneStrength") {
            Some(Nbt::Int(level)) => *level,
            _ => 0,
        }
    }

    #[test]
    fn a_tube_shows_the_level() {
        let mut yards = Yards::of(|w| {
            // Apart: a wire lights the dust beside it.
            plate(w, [5, 3]);
            for z in [0, 2] {
                w.put(geom::at(0, 1, z), lever());
                w.put(geom::at(4, 1, z), nixie());
            }
            (1..4).for_each(|x| w.put(geom::at(x, 1, 0), dust()));
            (1..4).for_each(|x| w.put(geom::at(x, 1, 2), floor(RED)));
        });
        for z in [0, 2] {
            yards.switch([0, 1, z], true);
        }
        yards.run(1);
        assert_eq!(
            [shown(&yards, [4, 1, 0]), shown(&yards, [4, 1, 2])],
            [13, 15]
        );
    }

    #[test]
    fn dust_and_wires_light_each_other_but_do_not_keep_each_other_on() {
        let mut yards = Yards::of(|w| {
            plate(w, [5, 1]);
            w.put(geom::at(0, 1, 0), lever());
            w.put(geom::at(1, 1, 0), floor(RED));
            w.put(geom::at(2, 1, 0), dust());
            w.put(geom::at(3, 1, 0), floor(RED));
        });
        yards.switch([0, 1, 0], true);
        yards.run(3);
        assert_eq!(yards.get([2, 1, 0], "power"), "15");
        let signal = |yards: &mut Yards| yards.wired.bench.get_mut().signal([3, 1, 0], Side::Down);
        assert_eq!(signal(&mut yards), 14);
        yards.switch([0, 1, 0], false);
        yards.run(20);
        assert_eq!(yards.get([2, 1, 0], "power"), "0");
        assert_eq!(signal(&mut yards), 0);
    }

    #[test]
    fn a_powered_clutch_stops_what_is_behind_it() {
        let mut yards = Yards::of(|w| {
            plate(w, [5, 2]);
            motor(w, geom::at(4, 1, 0), 32.0);
            w.put(geom::at(3, 1, 0), turning("create:shaft"));
            w.put(geom::at(2, 1, 0), clutch());
            w.put(geom::at(1, 1, 0), turning("create:cogwheel"));
            w.put(geom::at(2, 1, 1), lever());
        });
        let speeds = |yards: &Yards| {
            [1, 2, 3].map(|x| yards.world.entity(geom::at(x, 1, 0)).unwrap().speed())
        };
        assert_eq!(speeds(&yards), [32.0; 3]);
        yards.switch([2, 1, 1], true);
        yards.run(1);
        assert_eq!(yards.get([2, 1, 0], "powered"), "true");
        assert_eq!(speeds(&yards), [0.0, 32.0, 32.0]);
        let clutch = yards.world.entity(geom::at(2, 1, 0)).unwrap();
        assert_eq!(clutch.source_facing(geom::at(2, 1, 0)), Some(Face::East));
        yards.switch([2, 1, 1], false);
        yards.run(1);
        assert_eq!(speeds(&yards), [32.0; 3]);
    }

    #[test]
    fn a_wire_falls_with_its_support_and_its_lamp_goes_dark() {
        let mut yards = Yards::of(|w| {
            plate(w, [5, 1]);
            w.put(geom::at(0, 1, 0), lever());
            for x in 1..4 {
                w.put(geom::at(x, 1, 0), floor(RED));
            }
            w.put(geom::at(4, 1, 0), lamp());
        });
        yards.switch([0, 1, 0], true);
        yards.run(1);
        assert!(yards.lit([4, 1, 0]));
        yards.put([2, 0, 0], State::air());
        yards.run(1);
        assert!(yards.world.state(geom::at(2, 1, 0)).is_none());
        yards.run(4);
        assert!(!yards.lit([4, 1, 0]));
        // One of two parts falls, the other stays.
        let both = crate::wiring::block(&[(Side::Down, RED), (Side::North, RED)]);
        yards.put([3, 1, 0], both);
        yards.run(1);
        assert_eq!(yards.get([3, 1, 0], "north"), "-");
        assert_eq!(yards.get([3, 1, 0], "down"), "red_alloy_wire");
    }

    /// A lever, a slow repeater and a lamp; the lever goes on and off while the repeater waits.
    const SLOW: Foreign = Foreign {
        items: &[],
        namespace: "test",
        build: |w| {
            plate(w, [5, 1]);
            w.put(geom::at(0, 1, 0), lever());
            w.put(
                geom::at(1, 1, 0),
                floor(gate(Kind::Repeater, Face::East, 4)),
            );
            w.put(geom::at(2, 1, 0), floor(RED));
            w.put(geom::at(3, 1, 0), lamp());
        },
        board: |scene, util| {
            let all = util.select().everywhere();
            scene.world().show_section(all, Face::Up);
            let lever = util.select().position(geom::at(0, 1, 0));
            for wait in [5, 20, 30, 10] {
                scene.idle(wait);
                scene.world().toggle_redstone_power(lever.clone());
            }
        },
        live: || Box::new(Wired::new()),
    };

    /// All that can be seen of a scene's blocks.
    fn look(scene: &Scene) -> Vec<String> {
        let all = positions(&scene.world).filter_map(|pos| scene.world.state(at(pos)).cloned());
        let live = scene.live.as_ref().unwrap();
        let wires = [1, 2].map(|x| live.faces(&scene.world, geom::at(x, 1, 0)));
        let all = all.map(|state| format!("{state:?}"));
        all.chain(wires.map(|faces| format!("{faces:?}"))).collect()
    }

    #[test]
    fn a_rewind_into_a_delay_is_exact() {
        let mut played = SLOW.scene();
        let mut looks = vec![look(&played)];
        for _ in 0..65 {
            played.tick();
            looks.push(look(&played));
        }
        looks.dedup();
        assert!(looks.len() > 4, "the lamp goes on and off");
        let mut played = SLOW.scene();
        let mut wound = SLOW.scene();
        (0..65).for_each(|_| wound.tick());
        for t in 1..60 {
            played.tick();
            wound.seek_to(t);
            assert_eq!(wound.time(), t);
            assert_eq!(look(&wound), look(&played), "at {t}");
            wound.seek_to(63);
        }
    }

    #[test]
    fn two_scenes_do_not_hear_each_other() {
        let mut on = SLOW.scene();
        let mut off = Yards::of(SLOW.build);
        for _ in 0..24 {
            on.tick();
            off.run(1);
        }
        let lit =
            |world: &World| world.state(geom::at(3, 1, 0)).unwrap().get("lit") == Some("true");
        assert!(lit(&on.world));
        assert!(!lit(&off.world));
    }
}
