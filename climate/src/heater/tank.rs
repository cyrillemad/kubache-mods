//! The tank of a heater for pipes, buckets and dispensers. It keeps its fuel in the block entity,
//! which the game puts back when a transaction is aborted.

use climate_rules::search::Pos;
use mod_api::{
    BlockCapabilityOffer, BlockEntityRef, BlockSide, BlockState, Direction, FluidResource,
    FluidStack, LevelHost, LevelRef, Overanswered, ResourceHandler, ServerHost, TransactionContext,
    TransactionError,
};

use super::burn::{CAPACITY, HeaterData};
use super::{edit, facing, find, now_in};

/// The holes for pipes: in the top and in the back. `side` is `None` for those who do not come
/// through a side.
pub(super) fn offer(
    level: &dyn LevelHost,
    at: BlockSide,
    state: BlockState,
    _: BlockEntityRef,
    offer: &mut BlockCapabilityOffer<'_, dyn ResourceHandler<FluidResource>>,
) {
    let text = level.state_string(state).unwrap_or_default();
    if is_hole(&text, at.side) {
        let (level, p) = (at.level, at.pos);
        offer.offer(move || Box::new(Tank { level, p }));
    }
}

fn is_hole(state: &str, side: Option<Direction>) -> bool {
    let front = match side {
        None | Some(Direction::Up) => return true,
        Some(Direction::Down) => return false,
        Some(Direction::North) => "south",
        Some(Direction::South) => "north",
        Some(Direction::West) => "east",
        Some(Direction::East) => "west",
    };
    facing(state) == Some(front)
}

struct Tank {
    level: LevelRef,
    p: Pos,
}

impl Tank {
    fn data(&self, host: &dyn ServerHost) -> Option<HeaterData> {
        let at = find(host, self.level, self.p)?;
        let dimension = self.level.dimension().id(host)?;
        Some(now_in(host, dimension, self.p, &at))
    }
}

/// The id of a fluid, if it is a plain one.
fn id_of(host: &dyn ServerHost, fluid: &FluidResource) -> Option<String> {
    let stack = fluid.to_stack(1);
    if stack.has_components() {
        return None;
    }
    Some(stack.key()?.id(host)?.to_owned())
}

impl ResourceHandler<FluidResource> for Tank {
    fn size(&self, _: &mut dyn ServerHost) -> usize {
        1
    }

    fn resource(&self, host: &mut dyn ServerHost, index: usize) -> Option<FluidResource> {
        if self.amount(host, index) == 0 {
            return None;
        }
        let key = host.fluid_key(&self.data(host)?.fluid?)?;
        Some(FluidResource::of(&FluidStack::new(key, 1)))
    }

    /// Whole mB: what has begun to burn is not there.
    fn amount(&self, host: &mut dyn ServerHost, _: usize) -> u32 {
        self.data(host).map_or(0, |data| data.mb as u32)
    }

    fn capacity(&self, _: &mut dyn ServerHost, _: usize, _: Option<&FluidResource>) -> u32 {
        CAPACITY
    }

    fn is_valid(&self, host: &mut dyn ServerHost, _: usize, fluid: &FluidResource) -> bool {
        let host: &dyn ServerHost = host;
        id_of(host, fluid).is_some_and(|id| {
            let at = find(host, self.level, self.p);
            at.is_some_and(|at| at.per_mb(host, &id) > 0.0)
        })
    }

    fn insert_at(
        &self,
        host: &mut dyn ServerHost,
        tx: &TransactionContext,
        _: usize,
        fluid: &FluidResource,
        amount: u32,
    ) -> Result<u32, TransactionError<Overanswered>> {
        if !host.transaction_matches(Some(tx)) {
            return Err(TransactionError::InvalidContext);
        }
        let Some(id) = id_of(host, fluid) else {
            return Ok(0);
        };
        let done = edit(host, self.level, self.p, |host, at, data| {
            data.insert(&id, at.per_mb(host, &id), amount)
        });
        Ok(done.unwrap_or(0))
    }

    fn extract_at(
        &self,
        host: &mut dyn ServerHost,
        tx: &TransactionContext,
        _: usize,
        fluid: &FluidResource,
        amount: u32,
    ) -> Result<u32, TransactionError<Overanswered>> {
        if !host.transaction_matches(Some(tx)) {
            return Err(TransactionError::InvalidContext);
        }
        let Some(id) = id_of(host, fluid) else {
            return Ok(0);
        };
        let done = edit(host, self.level, self.p, |_, _, data| {
            data.extract(&id, amount)
        });
        Ok(done.unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipes_reach_it_from_above_and_from_behind() {
        let holes = |state: &str| {
            let sides = Direction::ALL.into_iter();
            let holes = sides.filter(|side| is_hole(state, Some(*side)));
            holes.collect::<Vec<_>>()
        };
        let state = |facing| format!("kubache_climate:brass_heater[facing={facing},power=3]");
        assert_eq!(holes(&state("north")), [Direction::Up, Direction::South]);
        assert_eq!(holes(&state("south")), [Direction::Up, Direction::North]);
        assert_eq!(holes(&state("east")), [Direction::Up, Direction::West]);
        assert_eq!(holes(&state("west")), [Direction::Up, Direction::East]);
        assert!(is_hole("kubache_climate:brass_heater", None));
    }
}
