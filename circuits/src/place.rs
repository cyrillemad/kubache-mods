//! Puts wires and gates into the world and takes them out.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use circuit_rules::geometry::{Place, Pos, Side, Slot, edge};
use circuit_rules::graph::{Part, Surroundings};
use mod_api::{
    BlockChangedEvent, BlockEntityLoadAdditionalEvent, BlockEntityPart, BlockEntityRef,
    BlockEntityShapes, BlockEntityUpdateTagEvent, BlockFace, BlockKey, BlockPart, BlockPos,
    BlockSignalEvent, BlockState, BlockUpdateFlags, ClipBlock, ClipFluid, ClipOutcome,
    CloneItemStackEvent, CollisionContext, Compound, CreativeTabEditError, CreativeTabOutput,
    CreativeTabPlacement, CreativeTabVisibility, Host, HostBlockStates, HostSide,
    InteractionResult, IsSignalSourceEvent, ItemKey, ItemPart, ItemStack, LevelHost,
    LevelRandomHost, LevelRef, LevelWriteHost, NeighborChangedEvent, OnDestroyedByPlayerEvent,
    PlayerRef, PreRemoveSideEffectsEvent, Registrar, ServerHost, SoundSource, SupportType,
    UseOnEvent,
};

use crate::parts::{self, PARTS, Parts};
use crate::state::{self, Around, State};
use crate::world;

pub const ID: &str = "kubache_circuits:wiring";
const WET: &str = "kubache_circuits:wiring[waterlogged=true]";
const WATER: &str = "minecraft:water[level=0]";
/// The creative tab with redstone, and the item the wires go after.
const TAB: &str = "minecraft:redstone_blocks";
const AFTER: &str = "minecraft:redstone";
/// How far a player can reach, with something to spare.
const REACH: f64 = 8.0;

struct Keys {
    block: BlockKey,
    /// In the order of `parts::part`.
    items: [ItemKey; PARTS],
    after: ItemKey,
}

static KEYS: OnceLock<Keys> = OnceLock::new();

/// Why a part was not put.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Taken,
    NoSupport,
    NotLoaded,
    Blocked,
}

pub fn register(registrar: &mut dyn Registrar) {
    let block = registrar.block_key(ID);
    let kind = registrar.block_entity_type(ID).blocks(&[ID]).build();
    registrar.block_part(block, Wiring);
    if let Err(e) = registrar.block_entity_part(&kind, WiringEntity) {
        log::error!("Kubache Circuits: the game refused the wiring: {e:?}");
    }
    let items = std::array::from_fn(|n| registrar.item_key(&parts::item_id(parts::part(n))));
    for item in items {
        registrar.item_part(item, PartItem);
    }
    let after = registrar.item_key(AFTER);
    let _ = KEYS.set(Keys {
        block,
        items,
        after,
    });
}

pub fn creative_tab(tab: &str, output: &mut dyn CreativeTabOutput) {
    let Some(keys) = KEYS.get().filter(|_| tab == TAB) else {
        return;
    };
    let Some(anchor) = ItemStack::new(keys.after, 1) else {
        return;
    };
    // Each goes right after the redstone.
    for stack in keys
        .items
        .iter()
        .rev()
        .filter_map(|i| ItemStack::new(*i, 1))
    {
        for list in [CreativeTabVisibility::Parent, CreativeTabVisibility::Search] {
            let after = CreativeTabPlacement::After(anchor.clone());
            let placed = output.insert(after, stack.clone(), list);
            if let Err(CreativeTabEditError::MissingAnchor(_)) = placed {
                // Any refusal is logged by the game.
                let _ = output.insert(CreativeTabPlacement::Last, stack.clone(), list);
            }
        }
    }
}

pub fn is_wiring(state: BlockState) -> bool {
    KEYS.get().is_some_and(|keys| keys.block == state.block())
}

pub fn item(part: Part) -> Option<ItemStack> {
    ItemStack::new(KEYS.get()?.items[parts::number(part)], 1)
}

fn face(side: Side) -> BlockFace {
    match side {
        Side::Down => BlockFace::Down,
        Side::Up => BlockFace::Up,
        Side::North => BlockFace::North,
        Side::South => BlockFace::South,
        Side::West => BlockFace::West,
        Side::East => BlockFace::East,
    }
}

/// The side whose step this is.
fn side_of(step: Pos) -> Option<Side> {
    Side::ALL.into_iter().find(|side| side.step([0; 3]) == step)
}

/// Whether the block behind `slot` of `pos` can hold a part. `None`: it is not loaded.
fn is_held(host: &dyn Host, level: LevelRef, pos: Pos, slot: Slot) -> Option<bool> {
    let Slot::Face(side) = slot else {
        return Some(true);
    };
    let (behind, face) = (side.step(pos), face(side.opposite()));
    level.block_face_sturdy(host, behind, face, SupportType::Full)
}

/// The wiring at `pos` and what it holds.
pub fn find(host: &dyn Host, level: LevelRef, pos: Pos) -> Option<(BlockEntityRef, Parts)> {
    if !is_wiring(level.block_state(host, pos)?) {
        return None;
    }
    let entity = host.block_entity(level, pos)?;
    Some((entity, Parts::read(&entity.data(host)?)))
}

fn write(host: &mut dyn ServerHost, entity: BlockEntityRef, parts: &Parts) {
    let mut data = entity.data(host).unwrap_or_default();
    parts.write(&mut data);
    let shapes = BlockEntityShapes {
        outline: parts.outline(),
        collision: parts.collision(),
    };
    let written = entity
        .replace_data_quiet(host, data)
        .map_err(|e| format!("{e:?}"));
    let written = written.and_then(|_| entity.set_changed(host).map_err(|e| format!("{e:?}")));
    let written = written.and_then(|_| entity.sync(host).map_err(|e| format!("{e:?}")));
    let shaped = entity.set_shapes(host, Some(shapes));
    if let Err(e) = written.and_then(|()| shaped.map_err(|e| format!("{e:?}"))) {
        log::error!("Kubache Circuits: a wiring was not saved: {e}");
    }
}

/// Puts a part on a side of a block. What is there is looked at now, so the second of two players
/// is refused.
pub fn put(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Pos,
    slot: Slot,
    part: Part,
) -> Result<(), Refused> {
    let old = level.block_state(host, pos).ok_or(Refused::NotLoaded)?;
    let mut parts = match find(host, level, pos) {
        Some((_, parts)) => parts,
        None if host.block_states().replaceable(old) == Some(true) => Parts::default(),
        None => return Err(Refused::Blocked),
    };
    parts.put(slot, part).map_err(|_| Refused::Taken)?;
    if !is_held(host, level, pos, slot).ok_or(Refused::NotLoaded)? {
        return Err(Refused::NoSupport);
    }
    if !is_wiring(old) {
        let in_water = host.block_state_string(old).as_deref() == Some(WATER);
        let state = host.block_state_id(if in_water { WET } else { ID });
        let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
        let set = state.map(|state| level.set_block(host, pos, state, flags));
        if !matches!(set, Some(Ok(true))) {
            return Err(Refused::Blocked);
        }
    }
    let entity = host.block_entity(level, pos).ok_or(Refused::Blocked)?;
    write(host, entity, &parts);
    compare(host, level, pos);
    Ok(())
}

/// Takes a part out of a wiring block, and the block away with the last of them.
pub fn take(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Pos,
    slot: Slot,
    drop: bool,
) -> Option<Part> {
    let (entity, mut parts) = find(host, level, pos)?;
    let part = parts.take(slot)?.part;
    // Before the block goes, which throws out all that is in it.
    write(host, entity, &parts);
    if parts.is_empty() {
        level.remove_block(host, pos, false);
    }
    if drop && let Some(stack) = item(part) {
        // `None` by the rule that blocks drop nothing.
        if let Err(e) = level.pop_resource(host, pos, stack) {
            log::error!("Kubache Circuits: a part was lost at {pos:?}: {e:?}");
        }
    }
    compare(host, level, pos);
    Some(part)
}

/// Turns the gate at `slot` or sets it to another mode; `false` if it is gone.
pub fn replace(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: Pos,
    slot: Slot,
    part: Part,
) -> bool {
    let Some((entity, mut parts)) = find(host, level, pos) else {
        return false;
    };
    let is_there = parts.replace(slot, part);
    if is_there {
        write(host, entity, &parts);
        compare(host, level, pos);
    }
    is_there
}

/// Brings the graph to what the block at `pos` holds. Returns how many parts differed.
pub fn compare(host: &mut dyn ServerHost, level: LevelRef, pos: Pos) -> u32 {
    let Some(block) = level.block_state(host, pos) else {
        return 0;
    };
    let parts = find(host, level, pos).map(|(_, parts)| parts);
    let parts = parts.unwrap_or_default();
    let changed = state::with(|state| {
        let dim = state.dimensions.number(level.dimension_id());
        agree(state, dim, pos, &parts, &Around { host, level })
    });
    let (changed, dark) = changed.unwrap_or_default();
    for pos in dark {
        world::notify(host, level, pos, block);
    }
    changed
}

/// Returns how many parts differed, and the blocks that give no signal any more.
pub fn agree(
    state: &mut State,
    dim: u16,
    pos: Pos,
    parts: &Parts,
    around: &dyn Surroundings,
) -> (u32, BTreeSet<Pos>) {
    let (mut changed, mut dark) = (0, BTreeSet::new());
    for slot in slots() {
        let at = Place { dim, pos, slot };
        let part = parts.part(slot).map(|laid| laid.part);
        if state.graph(dim).part(at) == part.as_ref() {
            continue;
        }
        let old = state.graph(dim).part(at).copied();
        if let Slot::Face(side) = slot {
            // What is gone gives no signal any more, nor does the block it stood on or the one
            // that a gate gave a signal to.
            let is_gate = |part: Option<Part>| matches!(part, Some(Part::Gate(_)));
            let mut given = vec![side.step(pos)];
            if is_gate(old) || is_gate(part) {
                given.extend((0..4).map(|r| edge(side, r).step(pos)));
            }
            for block in &given {
                let beside = world::wirings_beside(state.graph(dim), dim, *block);
                let beside: Vec<_> = beside.map(|pos| (dim, pos)).collect();
                state.heard.extend(&beside);
                // A wire there may have a gate to tell now.
                state.disturbed.extend(beside);
            }
            // A new part may take the signal of a gate in this block from the block behind.
            let takes =
                slots().any(|slot| is_gate(state.graph(dim).part(Place { slot, ..at }).copied()));
            if old.is_some() || takes {
                dark.insert(pos);
                dark.extend(given);
            }
        }
        state.graph(dim).set_part(at, part, around);
        state.joined.remove(&at);
        state.looks.insert(at);
        state.disturbed.insert((dim, pos));
        state.heard.insert((dim, pos));
        changed += 1;
    }
    (changed, dark)
}

/// Notes the wirings of a chunk that has just loaded, to be compared with the graph in the next
/// tick of its level, and those beside it, which could not see it until now.
pub fn chunk_loaded(host: &dyn ServerHost, dimension: &str, chunk: [i32; 2]) {
    let Some(level) = host.level(dimension) else {
        return;
    };
    let [x, z] = chunk.map(|c| c * 16);
    let (min, max) = ([x, i32::MIN, z], [x + 16, i32::MAX, z + 16]);
    let entities = level.block_entities(host, min, max).unwrap_or_default();
    let blocks = entities.into_iter().map(|entity| entity.pos);
    let blocks = blocks.filter(|pos| level.block_state(host, *pos).is_some_and(is_wiring));
    let blocks: Vec<_> = blocks.collect();
    state::with(|state| {
        let dim = state.dimensions.number(dimension);
        arrive(state, dim, chunk, &blocks);
    });
}

pub fn arrive(state: &mut State, dim: u16, chunk: [i32; 2], blocks: &[Pos]) {
    let known = state.graph(dim).places_in(chunk).map(|at| at.pos);
    let here: BTreeSet<Pos> = known.chain(blocks.iter().copied()).collect();
    let [x, z] = chunk.map(|c| c * 16);
    // A wire looks as far as the block behind the one beside it.
    let is_near =
        |pos: &Pos| (x - 2..x + 18).contains(&pos[0]) && (z - 2..z + 18).contains(&pos[2]);
    let mut beside = BTreeSet::new();
    for (dx, dz) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz))) {
        let parts = state.graph(dim).places_in([chunk[0] + dx, chunk[1] + dz]);
        beside.extend(parts.map(|at| at.pos).filter(is_near));
    }
    for pos in here.iter().chain(&beside) {
        state.disturbed.insert((dim, *pos));
        state.heard.insert((dim, *pos));
    }
    // Those beside it have something new to tell too: a lamp here may not know their signal.
    let told = here.into_iter().chain(beside).map(|pos| (dim, pos));
    state.arrived.extend(told);
}

pub fn slots() -> impl Iterator<Item = Slot> {
    let sides = Side::ALL.into_iter().map(Slot::Face);
    sides.chain([Slot::Center])
}

pub fn block_changed(event: &BlockChangedEvent) {
    if event.old.block() == event.new.block() {
        return;
    }
    let BlockPos { x, y, z } = event.pos;
    let (pos, dimension) = ([x, y, z], event.dimension.key().id());
    if is_wiring(event.old) || is_wiring(event.new) {
        state::disturb(dimension, pos);
    }
    state::with(|state| {
        let dim = state.dimensions.number(dimension);
        if state.graph(dim).is_empty() {
            return;
        }
        // A bare wire powers the block it stands on, so it also looks at what is beside that. The
        // game tells it only of what is beside itself.
        for under in Side::ALL.map(|side| side.step(pos)) {
            for side in Side::ALL {
                let (pos, slot) = (side.step(under), Slot::Face(side.opposite()));
                if state.graph(dim).part(Place { dim, pos, slot }).is_some() {
                    state.disturbed.insert((dim, pos));
                }
            }
        }
    });
}

/// Looks at the wirings that something happened to and gives the wires their new shapes.
pub fn level_tick(host: &mut dyn ServerHost, level: LevelRef) {
    if !level.in_place(host) {
        return;
    }
    let disturbed = state::with(|state| {
        let dim = state.dimensions.number(level.dimension_id());
        let mine = state::take_in(&mut state.disturbed, dim);
        (dim, mine)
    });
    let Some((dim, disturbed)) = disturbed else {
        return;
    };
    for pos in &disturbed {
        settle(host, level, *pos);
    }
    let places = disturbed.into_iter().flat_map(|pos| {
        let slots = slots();
        slots.map(move |slot| Place { dim, pos, slot })
    });
    reshape(host, level, dim, places.collect());
}

/// Drops the wires that nothing holds any more and looks again at what the others touch.
fn settle(host: &mut dyn ServerHost, level: LevelRef, pos: Pos) {
    let is_new = compare(host, level, pos) > 0;
    let Some((entity, parts)) = find(host, level, pos) else {
        return;
    };
    if is_new {
        // A command or a structure put it here, which gives a block no outline.
        write(host, entity, &parts);
    }
    if parts.is_empty() {
        level.remove_block(host, pos, false);
        return;
    }
    for (slot, _) in parts.all() {
        if is_held(host, level, pos, slot) == Some(false) {
            take(host, level, pos, slot, true);
        }
    }
    state::with(|state| {
        let dim = state.dimensions.number(level.dimension_id());
        for slot in slots() {
            let around = Around { host, level };
            state.graph(dim).recheck(Place { dim, pos, slot }, &around);
        }
    });
}

/// The edges of the part at `at` that reach to another part, and those that go round a corner.
fn arms(at: Place, touched: [Option<Place>; 4]) -> (u8, u8) {
    let (mut arms, mut round) = (0, 0);
    for (r, other) in touched.into_iter().enumerate() {
        if let Some(other) = other {
            arms |= 1 << r;
            if other.pos != at.pos && other.slot != at.slot {
                round |= 1 << r;
            }
        }
    }
    (arms, round)
}

/// The edges that the wire at `at` reaches to, and those where it goes round a corner.
pub fn reach(state: &mut State, at: Place) -> (u8, u8) {
    if let Some(Part::Gate(_)) = state.graph(at.dim).part(at) {
        return (0, 0);
    }
    let (arms, round) = arms(at, state.graph(at.dim).touched(at));
    (arms | state.joined.get(&at).copied().unwrap_or(0), round)
}

/// Finds out what these wires, and those with new links, are joined to, and shows it.
fn reshape(host: &mut dyn ServerHost, level: LevelRef, dim: u16, mut places: BTreeSet<Place>) {
    let tag = world::joins(host);
    let shapes = state::with(|state| {
        places.extend(state.graph(dim).take_relinked(dim));
        let around = world::Level {
            host,
            level,
            joins: tag,
        };
        let mut blocks: BTreeMap<Pos, Vec<_>> = BTreeMap::new();
        for at in places {
            world::join(state, &around, at);
            if state.graph(dim).part(at).is_none() {
                continue;
            }
            // Another edge may be open to the world now.
            state.heard.insert((dim, at.pos));
            state.looks.insert(at);
            let (arms, round) = reach(state, at);
            let slots = blocks.entry(at.pos).or_default();
            slots.push((at.slot, arms, round));
        }
        blocks
    });
    for (pos, slots) in shapes.into_iter().flatten() {
        // One that is not loaded is looked at when it loads.
        let Some((entity, mut parts)) = find(host, level, pos) else {
            continue;
        };
        let mut is_new = false;
        for (slot, arms, round) in slots {
            is_new |= parts.shape(slot, arms, round);
        }
        if is_new {
            write(host, entity, &parts);
        }
    }
}

/// The part of the wiring at `pos` that a player looks at.
fn looked_at(host: &dyn Host, player: PlayerRef, level: LevelRef, pos: Pos) -> Option<Slot> {
    let eye = player.entity().eye_position(host)?;
    let look = player.entity().view_vector(host)?;
    let to = std::array::from_fn(|i| eye[i] + look[i] * REACH);
    let (outline, context) = (ClipBlock::Outline, CollisionContext::Empty);
    let hit = level.clip(host, eye, to, outline, ClipFluid::None, context);
    let Ok(ClipOutcome::Hit(hit)) = hit else {
        return None;
    };
    let point = std::array::from_fn(|i| hit.location[i] - f64::from(pos[i]));
    let (_, parts) = find(host, level, pos).filter(|_| hit.block == pos)?;
    parts.hit(point)
}

struct Wiring;

#[mod_api::sunrise_part]
impl BlockPart for Wiring {
    /// One blow breaks one part.
    fn on_destroyed_by_player(
        &self,
        host: &mut dyn ServerHost,
        event: &mut OnDestroyedByPlayerEvent<'_>,
    ) -> Option<bool> {
        let player = host.player(event.player)?;
        let level = player.level(host)?;
        let drop = player.has_infinite_materials(host) != Some(true);
        let slot = looked_at(host, player, level, event.pos);
        if let Some(slot) = slot {
            take(host, level, event.pos, slot, drop);
        }
        let state = level.block_state(host, event.pos);
        Some(!state.is_some_and(is_wiring))
    }

    fn block_signal(&self, _: &dyn LevelHost, event: &mut BlockSignalEvent) {
        world::block_signal(event);
    }

    fn is_signal_source(&self, _: &dyn LevelHost, event: &mut IsSignalSourceEvent) {
        event.source = true;
    }

    fn neighbor_changed(&self, _: &mut dyn LevelWriteHost, event: &mut NeighborChangedEvent) {
        // The circuits know of each other already.
        if KEYS.get().is_some_and(|keys| keys.block == event.changed) {
            return;
        }
        let BlockPos { x, y, z } = event.pos;
        state::disturb(event.dimension.key().id(), [x, y, z]);
    }

    fn clone_item_stack(
        &self,
        host: &dyn Host,
        event: &mut CloneItemStackEvent<'_>,
    ) -> Option<ItemStack> {
        let BlockPos { x, y, z } = event.pos;
        let (level, pos) = (event.player.level(host)?, [x, y, z]);
        let slot = looked_at(host, event.player, level, pos)?;
        item(find(host, level, pos)?.1.part(slot)?.part)
    }
}

struct WiringEntity;

#[mod_api::sunrise_part]
impl BlockPart for WiringEntity {}

#[mod_api::sunrise_part]
impl BlockEntityPart for WiringEntity {
    /// An explosion or a command takes the whole block: everything in it drops.
    fn pre_remove_side_effects(
        &self,
        _: &mut dyn LevelRandomHost,
        event: &mut PreRemoveSideEffectsEvent<'_>,
    ) {
        for (_, laid) in Parts::read(event.entity.nbt()).all() {
            if let Err(e) = event.effects.drop_slot(item(laid.part)) {
                log::error!("Kubache Circuits: a part was lost: {e:?}");
            }
        }
    }

    /// A command may change what is in a block that stays the same, which `block_changed` does
    /// not hear of. Our own writes are not told here.
    fn block_entity_load_additional(&self, event: &mut BlockEntityLoadAdditionalEvent<'_>) {
        let place = event
            .subject
            .with_view(|view| (view.level(), view.position()));
        if let Some((level, pos)) = place {
            state::disturb(level.dimension_id(), pos);
        }
    }

    fn block_entity_update_tag(
        &self,
        event: &mut BlockEntityUpdateTagEvent<'_>,
    ) -> Option<Compound> {
        Some(event.entity.nbt().clone())
    }
}

struct PartItem;

#[mod_api::sunrise_part]
impl ItemPart for PartItem {
    fn use_on(&self, host: HostSide<'_>, event: &mut UseOnEvent<'_>) -> Option<InteractionResult> {
        match host {
            HostSide::Server(host) => use_on(host, event),
            // The arm swings when the server has put the part.
            HostSide::Client(_) => None,
        }
    }
}

/// The edge of `face` that is the most in front of a player who looks along `look`: a gate gives
/// its signal there.
pub fn turn_for(face: Side, look: [f64; 3]) -> u8 {
    let ahead = |r: u8| -> f64 {
        let way = edge(face, r).step([0; 3]);
        (0..3).map(|i| f64::from(way[i]) * look[i]).sum()
    };
    (1..4).fold(0, |best, r| if ahead(r) > ahead(best) { r } else { best })
}

fn use_on(host: &mut dyn ServerHost, event: &UseOnEvent<'_>) -> Option<InteractionResult> {
    let items = KEYS.get()?.items;
    let mut part = parts::part(items.iter().position(|i| *i == event.stack.item())?);
    let player = host.player(event.player)?;
    let level = player.level(host)?;
    let clicked = side_of(event.face)?;
    let state = level.block_state(host, event.pos)?;
    let is_replaced = host.block_states().replaceable(state) == Some(true);
    let pos = if is_replaced {
        event.pos
    } else {
        clicked.step(event.pos)
    };
    if player.is_spectator(host)?
        || !player.may_build(host)?
        || !player.may_interact_at(host, pos)?
    {
        return None;
    }
    let face = clicked.opposite();
    let mut sound = "minecraft:block.copper.place";
    if let Part::Gate(gate) = &mut part {
        gate.turn = turn_for(face, player.entity().view_vector(host)?);
        sound = "minecraft:block.stone.place";
    }
    put(host, level, pos, Slot::Face(face), part).ok()?;
    if player.has_infinite_materials(host) != Some(true)
        && let Some(living) = host.living(player.entity())
    {
        let left = event.stack.clone().shrink(1);
        if let Err(e) = living.set_hand_item(host, event.hand, left) {
            log::error!("Kubache Circuits: a part was put for free: {e:?}");
        }
    }
    let middle = pos.map(|c| f64::from(c) + 0.5);
    level.play_sound(host, sound, middle, SoundSource::Blocks, 1.0, 0.8, None);
    Some(InteractionResult::SuccessServer)
}

#[cfg(test)]
mod tests {
    use circuit_rules::gate::{Gate, Kind};
    use circuit_rules::wire::Wire;

    use super::*;

    #[test]
    fn a_click_names_the_side_it_came_from() {
        assert_eq!(side_of([0, 1, 0]), Some(Side::Up));
        assert_eq!(side_of([-1, 0, 0]), Some(Side::West));
        assert_eq!(side_of([0; 3]), None);
    }

    #[test]
    fn arms_tell_a_corner_from_a_straight_line() {
        let at = |pos, side| Place {
            dim: 0,
            pos,
            slot: Slot::Face(side),
        };
        let wire = at([0; 3], Side::Down);
        let touched = [
            Some(at([0; 3], Side::West)),
            None,
            Some(at([1, 0, 0], Side::Down)),
            Some(at([0, -1, 1], Side::North)),
        ];
        assert_eq!(arms(wire, touched), (0b1101, 0b1000));
    }

    struct Open;
    impl Surroundings for Open {
        fn is_open(&self, _: u16, _: Pos) -> Option<bool> {
            Some(true)
        }
    }

    const FLOOR: Slot = Slot::Face(Side::Down);

    fn at(x: i32) -> Place {
        Place {
            dim: 0,
            pos: [x, 0, 0],
            slot: FLOOR,
        }
    }

    fn one(wire: Wire) -> Parts {
        let mut parts = Parts::default();
        parts.put(FLOOR, Part::Wire(wire)).unwrap();
        parts
    }

    /// Three lit wires, as the graph was saved.
    fn saved() -> State {
        let mut state = State::default();
        for x in 0..3 {
            let (_, dark) = agree(&mut state, 0, [x, 0, 0], &one(Wire::RedAlloy), &Open);
            assert!(dark.is_empty());
        }
        let port = circuit_rules::net::Port {
            at: at(0),
            edge: None,
        };
        state.graph(0).set_input(port, 200);
        state.graph(0).run(1);
        state
    }

    #[test]
    fn compare_adds_what_only_the_block_has() {
        let mut state = saved();
        let (changed, dark) = agree(&mut state, 0, [3, 0, 0], &one(Wire::RedAlloy), &Open);
        assert_eq!((changed, dark.len()), (1, 0));
        state.graph(0).run(2);
        assert_eq!(state.graph(0).signal(at(3)), 197);
    }

    #[test]
    fn compare_removes_what_only_the_graph_has() {
        let mut state = saved();
        let (changed, dark) = agree(&mut state, 0, [1, 0, 0], &Parts::default(), &Open);
        assert_eq!(changed, 1);
        // What is beside them has to hear that they are dark.
        assert_eq!(dark, BTreeSet::from([[1, -1, 0], [1, 0, 0]]));
        state.graph(0).run(2);
        assert_eq!(state.graph(0).signal(at(2)), 0);
    }

    #[test]
    fn compare_keeps_signals_of_parts_that_agree() {
        let mut state = saved();
        for x in 0..3 {
            let (changed, _) = agree(&mut state, 0, [x, 0, 0], &one(Wire::RedAlloy), &Open);
            assert_eq!(changed, 0);
        }
        assert!(state.graph(0).run(2).is_empty());
        assert_eq!(state.graph(0).signal(at(2)), 198);
        // Another wire at the same place is another wire.
        let (changed, _) = agree(&mut state, 0, [1, 0, 0], &one(Wire::Insulated(3)), &Open);
        assert_eq!(changed, 1);
    }

    #[test]
    fn a_chunk_wakes_its_wires_and_those_beside_it() {
        let mut state = saved();
        (state.disturbed, state.heard) = Default::default();
        // The saved wires are in the chunk before this one; a block has one the graph lacks.
        arrive(&mut state, 0, [-1, 0], &[[-4, 0, 3]]);
        let near = BTreeSet::from([(0, [-4, 0, 3]), (0, [0; 3]), (0, [1, 0, 0])]);
        assert_eq!(state.arrived, near);
        assert_eq!(state.heard, near);
        assert_eq!(state.disturbed, near);
        arrive(&mut state, 0, [0, 0], &[]);
        assert_eq!(state.arrived.len(), 4);
    }

    #[test]
    fn a_gate_looks_where_the_player_looks() {
        for face in Side::ALL {
            for r in 0..4 {
                let look = edge(face, r).step([0; 3]).map(f64::from);
                assert_eq!(turn_for(face, look), r);
            }
        }
        // Between two edges the one that is more in front.
        let look = [0.3, -0.9, -0.4];
        assert_eq!(edge(Side::Down, turn_for(Side::Down, look)), Side::North);
    }

    #[test]
    fn a_turned_gate_lets_go_of_its_lamp() {
        let of = |turn| {
            let mut parts = Parts::default();
            let gate = Gate {
                kind: Kind::Buffer,
                turn,
                mode: 3,
            };
            parts.put(FLOOR, Part::Gate(gate)).unwrap();
            parts
        };
        let mut state = State::default();
        let (_, dark) = agree(&mut state, 0, [0; 3], &of(0), &Open);
        assert!(dark.is_empty());
        // A wire on the block in front of it: it hears the gate through that.
        let front = edge(Side::Down, 0).step([0; 3]);
        let wire = Side::Up.step(front);
        agree(&mut state, 0, wire, &one(Wire::RedAlloy), &Open);
        for parts in [of(1), Parts::default()] {
            (state.heard, state.disturbed) = Default::default();
            let (changed, dark) = agree(&mut state, 0, [0; 3], &parts, &Open);
            assert_eq!(changed, 1);
            assert!(dark.contains(&front) && dark.contains(&[0; 3]), "{dark:?}");
            assert!(state.heard.contains(&(0, wire)));
            assert!(state.disturbed.contains(&(0, wire)));
        }
    }

    #[test]
    fn a_wire_over_the_output_of_a_gate_darkens_what_is_behind() {
        let gate = Gate {
            kind: Kind::Buffer,
            turn: 0,
            mode: 3,
        };
        let mut parts = Parts::default();
        parts.put(FLOOR, Part::Gate(gate)).unwrap();
        let mut state = State::default();
        agree(&mut state, 0, [0; 3], &parts, &Open);
        let front = edge(Side::Down, 0);
        let wall = Slot::Face(front);
        parts.put(wall, Part::Wire(Wire::Insulated(0))).unwrap();
        let (changed, dark) = agree(&mut state, 0, [0; 3], &parts, &Open);
        assert_eq!(changed, 1);
        assert!(dark.contains(&front.step([0; 3])), "{dark:?}");
    }
}
