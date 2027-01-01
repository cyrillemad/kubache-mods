//! `/circuits_debug`, for operators and for the checks in the game.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

use circuit_rules::geometry::Place;
use circuit_rules::graph::Part;
use mod_api::{
    Command, CommandArgumentValue, CommandInvocation, CommandSource, LevelRef,
    RegisterCommandsEvent, ServerHost, Text,
};

use crate::{glow, look, place, saved, state};

type Run = fn(&mut dyn ServerHost, &CommandInvocation) -> String;

pub fn register(event: &mut RegisterCommandsEvent<'_>) {
    let commands: [(&str, Run); 4] = [
        ("circuits_debug info", info),
        ("circuits_debug at <pos:block_pos>", at),
        ("circuits_debug check", check),
        ("circuits_debug save", save),
    ];
    for (usage, run) in commands {
        let execute = move |host: &mut dyn ServerHost,
                            _: &CommandSource,
                            call: &CommandInvocation|
              -> Result<i32, Box<Text>> {
            let line = run(host, call);
            // A command from the console of the server is answered nowhere else.
            log::info!("circuits_debug: {line}");
            let _ = host.commands().feedback(Text::literal(line), false);
            Ok(1)
        };
        event.commands.push(Command::op(usage, 2).executes(execute));
    }
}

const OFF: &str = "no circuits are open";

fn info(_: &mut dyn ServerHost, _: &CommandInvocation) -> String {
    let line = state::with(|state| {
        let (mut parts, mut visits) = (0, 0);
        let counts = [&look::MARKED, &glow::BUILT, &glow::WRITES];
        let [marked, built, writes] = counts.map(|count| count.load(Ordering::Relaxed));
        for (_, graph) in state.graphs() {
            parts += graph.places().count();
            visits += graph.take_visits();
        }
        format!(
            "{parts} parts, {visits} visits since asked, {} late ticks; client: {marked} sections \
             meshed, {built} glows built, {writes} writes",
            state.late
        )
    });
    line.unwrap_or_else(|| OFF.to_owned())
}

fn save(host: &mut dyn ServerHost, _: &CommandInvocation) -> String {
    let start = std::time::Instant::now();
    let is_saved = saved::store(host);
    let time = start.elapsed().as_micros();
    format!("saved {is_saved}, {} bytes, {time} us", saved::size())
}

/// The level where the command runs.
fn here(host: &dyn ServerHost) -> Option<LevelRef> {
    host.level(host.dimension())
}

fn at(host: &mut dyn ServerHost, call: &CommandInvocation) -> String {
    let pos = call.arguments.iter().find_map(|a| match a.value {
        CommandArgumentValue::BlockPos(pos) => Some(pos),
        _ => None,
    });
    let (Some(pos), Some(level)) = (pos, here(host)) else {
        return "no such place".to_owned();
    };
    let Some((_, parts)) = place::find(host, level, pos) else {
        return format!("{pos:?}: no wiring");
    };
    let lines = parts.all().map(|(slot, laid)| {
        let dim = state::with(|state| state.dimensions.number(level.dimension_id()));
        let dim = dim.unwrap_or(0);
        let at = Place { dim, pos, slot };
        let known = state::with(|s| (s.graph(dim).links(at).len(), s.graph(dim).signal(at)));
        let (links, signal) = known.unwrap_or_default();
        let gate = state::with(|s| (s.graph(dim).inputs_on(at), s.graph(dim).outputs(at)));
        let (inputs, outputs) = gate.unwrap_or_default();
        let (part, arms) = (laid.part, laid.arms);
        match part {
            Part::Wire(wire) => {
                format!("{slot:?} {wire:?} arms {arms:04b} links {links} signal {signal}")
            }
            Part::Gate(gate) => format!(
                "{slot:?} {:?} turn {} mode {} links {links} in {inputs:04b} out {outputs:04b}",
                gate.kind, gate.turn, gate.mode
            ),
        }
    });
    format!("{pos:?}: {}", lines.collect::<Vec<_>>().join("; "))
}

/// How many places differ between the graph and the blocks of the loaded chunks.
fn check(host: &mut dyn ServerHost, _: &CommandInvocation) -> String {
    let Some(places) = state::with(|state| {
        let places = state.graphs().flat_map(|(_, graph)| graph.places());
        let places: Vec<_> = places.collect();
        let places = places.into_iter();
        let named = places.filter_map(|at| Some((state.dimensions.id(at.dim)?.to_owned(), at)));
        named.collect::<Vec<_>>()
    }) else {
        return OFF.to_owned();
    };
    let (mut seen, mut wrong, mut away) = (0, 0, 0);
    let mut dimensions = BTreeSet::from([host.dimension().to_owned()]);
    for (dimension, at) in &places {
        dimensions.insert(dimension.clone());
        let level = host.level(dimension);
        let Some(level) = level.filter(|l| l.block_state(host, at.pos).is_some()) else {
            away += 1;
            continue;
        };
        seen += 1;
        let parts = place::find(host, level, at.pos);
        let part = parts.and_then(|(_, parts)| parts.part(at.slot));
        let same = state::with(|state| {
            let known = state.graph(at.dim).part(*at).copied();
            known == part.map(|laid| laid.part)
        });
        wrong += i32::from(same != Some(true));
    }
    // The blocks that the graph knows nothing of.
    let known: BTreeSet<_> = places
        .iter()
        .map(|(d, at)| (d.as_str(), at.pos, at.slot))
        .collect();
    for dimension in &dimensions {
        let Some(level) = host.level(dimension) else {
            continue;
        };
        let all = level.block_entities(host, [i32::MIN; 3], [i32::MAX; 3]);
        for at in all.unwrap_or_default() {
            let Some((_, parts)) = place::find(host, level, at.pos) else {
                continue;
            };
            let parts = parts
                .all()
                .map(|(slot, _)| (dimension.as_str(), at.pos, slot));
            wrong += parts.filter(|part| !known.contains(part)).count() as i32;
        }
    }
    format!("{wrong} wrong, {seen} seen, {away} away")
}
