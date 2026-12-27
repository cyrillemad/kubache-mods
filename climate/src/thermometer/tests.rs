use std::collections::BTreeMap;

use climate_rules::calendar::Season;
use mod_api::text::TextContent;
use mod_api::{CreativeTabList, ItemStackView, StackWriteError};

use super::*;
use crate::test_host::{BURNER_LIT, GLASS, NETHER, TestHost, TestPlayer, item_keys};

pub(crate) const EN: &str = include_str!("../../assets/kubache_climate/lang/en_us.json");
pub(crate) const RU: &str = include_str!("../../assets/kubache_climate/lang/ru_ru.json");

/// The text as a player with this language file reads it.
pub(crate) fn read(text: &Text, language: &str) -> String {
    fn go(text: &Text, texts: &BTreeMap<String, String>) -> String {
        match &text.content {
            TextContent::Literal(literal) => literal.clone(),
            TextContent::Translatable { key, arguments, .. } => {
                let template = texts.get(key).unwrap_or_else(|| panic!("no text {key}"));
                let mut parts = template.split("%s");
                let mut line = parts.next().unwrap().to_owned();
                let mut arguments = arguments.iter();
                for part in parts {
                    line += &go(arguments.next().expect("an argument"), texts);
                    line += part;
                }
                assert!(arguments.next().is_none(), "{key} leaves arguments out");
                line
            }
            other => panic!("{other:?}"),
        }
    }
    go(text, &serde_json::from_str(language).unwrap()).replace("%%", "%")
}

fn both(temperature: f32, place: Where) -> [String; 2] {
    let reading = Reading { temperature, place };
    let line = line(reading, Season::Winter, 3, 8);
    [read(&line, RU), read(&line, EN)]
}

fn room(openings: u32) -> Where {
    Where::Room {
        cells: 366,
        openings,
    }
}

#[test]
fn the_line_in_both_languages() {
    let expected = [
        (
            -4.0,
            Where::Outdoors,
            "Зима, день 3 из 8 · −4 °C",
            "Winter, day 3 of 8 · −4 °C",
        ),
        (
            19.0,
            room(2),
            "Зима, день 3 из 8 · 19 °C · комната 366 · есть проёмы",
            "Winter, day 3 of 8 · 19 °C · room 366 · has openings",
        ),
        (
            19.0,
            room(0),
            "Зима, день 3 из 8 · 19 °C · комната 366",
            "Winter, day 3 of 8 · 19 °C · room 366",
        ),
        (
            8.0,
            Where::Underground,
            "Зима, день 3 из 8 · 8 °C · под землёй",
            "Winter, day 3 of 8 · 8 °C · underground",
        ),
        (
            11.0,
            Where::Unclosed,
            "Зима, день 3 из 8 · 11 °C · не замкнуто",
            "Winter, day 3 of 8 · 11 °C · not closed",
        ),
    ];
    for (temperature, place, russian, english) in expected {
        assert_eq!(both(temperature, place), [russian, english]);
    }
}

#[test]
fn degrees_are_whole_with_a_real_minus_and_no_negative_zero() {
    let expected = [
        (-0.4, "0"),
        (-0.6, "−1"),
        (0.4, "0"),
        (18.6, "19"),
        (-12.3, "−12"),
        (40.0, "40"),
    ];
    for (temperature, degrees) in expected {
        let [russian, _] = both(temperature, Where::Outdoors);
        assert_eq!(russian, format!("Зима, день 3 из 8 · {degrees} °C"));
    }
}

const THERMOMETER: usize = 0;
const CLOCK: usize = 1;

/// A world with the items of this test: the thermometer and a clock.
fn world() -> (TestHost, [ItemKey; 2]) {
    let keys = item_keys([ID, "minecraft:clock"]);
    let mut host = TestHost::running();
    host.load([0, 0]);
    host.ticks(1);
    (host, keys)
}

fn player(host: &TestHost, eyes: [f64; 3], hands: [Option<ItemKey>; 2]) -> TestPlayer {
    TestPlayer {
        level: host.level_ref(),
        eyes,
        hands: hands.map(|item| item.map(|item| ItemStack::new(item, 1).unwrap())),
        action_bar: Vec::new(),
    }
}

/// `n` server ticks.
fn ticks(host: &mut TestHost, item: ItemKey, n: u32) {
    for _ in 0..n {
        show(host, item);
    }
}

fn lines(host: &TestHost, player: usize) -> Vec<String> {
    let lines = host.players[player].action_bar.iter();
    lines.map(|line| read(line, EN)).collect()
}

#[test]
fn each_holder_reads_the_place_of_their_eyes() {
    let (mut host, keys) = world();
    let item = keys[THERMOMETER];
    // A glass room of 3×3×3 cells: feet on its floor, eyes in its second layer.
    for x in 3..8 {
        for y in 64..69 {
            for z in 3..8 {
                let inside = [x, y, z]
                    .iter()
                    .zip([4, 65, 4])
                    .all(|(c, min)| (min..min + 3).contains(c));
                if !inside {
                    host.set([x, y, z], GLASS);
                }
            }
        }
    }
    host.set([4, 65, 4], BURNER_LIT);
    host.ticks(40);
    let none = [None, None];
    let holder = [Some(item), None];
    host.players = vec![
        player(&host, [12.5, 65.6, 12.5], holder),
        player(&host, [6.5, 66.6, 6.5], [None, Some(item)]),
        player(&host, [12.5, 65.6, 12.5], none),
        player(&host, [12.5, 65.6, 12.5], [Some(keys[CLOCK]), None]),
        // Not loaded.
        player(&host, [100.5, 65.6, 12.5], holder),
    ];
    ticks(&mut host, item, 20);
    let outdoors = lines(&host, 0);
    assert_eq!(outdoors.len(), 1);
    assert!(outdoors[0].starts_with("Spring, day 1 of 8 · "));
    assert!(outdoors[0].ends_with(" °C"), "{}", outdoors[0]);
    let inside = lines(&host, 1);
    assert_eq!(inside.len(), 1);
    assert!(inside[0].ends_with(" °C · room 27"), "{}", inside[0]);
    for player in 2..5 {
        assert_eq!(lines(&host, player), [""; 0]);
    }
}

#[test]
fn a_holder_gets_one_line_a_second_and_none_after_putting_it_away() {
    let (mut host, keys) = world();
    let item = keys[THERMOMETER];
    let eyes = [12.5, 65.6, 12.5];
    host.players = vec![player(&host, eyes, [Some(item), Some(item)])];
    ticks(&mut host, item, 60);
    assert_eq!(lines(&host, 0).len(), 3);
    host.players[0].hands = [None, None];
    ticks(&mut host, item, 60);
    assert_eq!(lines(&host, 0).len(), 3);
}

/// Also while the game time stands still.
#[test]
fn the_players_are_spread_over_the_second() {
    let (mut host, keys) = world();
    let item = keys[THERMOMETER];
    let holder = player(&host, [12.5, 65.6, 12.5], [Some(item), None]);
    host.players = vec![holder; 50];
    let mut before = 0;
    for _ in 0..20 {
        show(&mut host, item);
        let sent = host.players.iter().map(|p| p.action_bar.len()).sum();
        assert!((2..=3).contains(&(sent - before)));
        before = sent;
    }
    assert!(host.players.iter().all(|p| p.action_bar.len() == 1));
}

#[test]
fn another_dimension_has_its_own_temperature() {
    let (mut host, keys) = world();
    let item = keys[THERMOMETER];
    host.enter(1);
    host.load([0, 0]);
    host.ticks(1);
    assert_eq!(host.level_ref().dimension_id(), NETHER);
    host.players = vec![player(&host, [2.5, 70.6, 2.5], [Some(item), None])];
    // The levels are not in place any more at the end of a server tick.
    host.enter(0);
    ticks(&mut host, item, 20);
    assert_eq!(lines(&host, 0), ["Spring, day 1 of 8 · 45 °C"]);
}

/// The lists of a creative tab.
#[derive(Default)]
struct Tab {
    parent: Vec<ItemStack>,
    search: Vec<ItemStack>,
}

impl CreativeTabOutput for Tab {
    fn entries(
        &self,
        list: CreativeTabList,
        visit: &mut dyn FnMut(ItemStackView<'_>),
    ) -> Result<(), CreativeTabEditError> {
        let list = match list {
            CreativeTabList::Parent => &self.parent,
            CreativeTabList::Search => &self.search,
        };
        list.iter()
            .for_each(|stack| visit(ItemStackView::from_stack(stack)));
        Ok(())
    }

    fn insert(
        &mut self,
        placement: CreativeTabPlacement,
        stack: ItemStack,
        visibility: CreativeTabVisibility,
    ) -> Result<(), CreativeTabEditError> {
        let (list, name) = match visibility {
            CreativeTabVisibility::Parent => (&mut self.parent, CreativeTabList::Parent),
            CreativeTabVisibility::Search => (&mut self.search, CreativeTabList::Search),
            CreativeTabVisibility::Both => {
                return Err(CreativeTabEditError::Stack(StackWriteError::UnknownItem));
            }
        };
        let at = match placement {
            CreativeTabPlacement::Last => list.len(),
            CreativeTabPlacement::After(anchor) => {
                let at = list.iter().position(|stack| *stack == anchor);
                at.ok_or(CreativeTabEditError::MissingAnchor(name))? + 1
            }
            other => panic!("{other:?}"),
        };
        list.insert(at, stack);
        Ok(())
    }

    fn remove(
        &mut self,
        _: &ItemStack,
        _: CreativeTabVisibility,
    ) -> Result<(), CreativeTabEditError> {
        unreachable!()
    }

    fn remove_if(
        &mut self,
        _: CreativeTabVisibility,
        _: &mut dyn FnMut(ItemStackView<'_>) -> bool,
    ) -> Result<(), CreativeTabEditError> {
        unreachable!()
    }
}

#[test]
fn it_stands_after_the_clock_among_the_tools_and_in_search() {
    let [item, clock, bucket] = item_keys([ID, "minecraft:clock", "minecraft:bucket"]);
    let stack = |item| ItemStack::new(item, 1).unwrap();
    let tab = || Tab {
        parent: vec![stack(clock), stack(bucket)],
        search: vec![stack(bucket)],
    };
    let keys = Keys { item, clock };
    let mut tools = tab();
    add_to_tab(TOOLS, &mut tools, keys);
    assert_eq!(tools.parent, [stack(clock), stack(item), stack(bucket)]);
    // Without the clock it comes last.
    assert_eq!(tools.search, [stack(bucket), stack(item)]);
    let mut other = tab();
    add_to_tab("minecraft:ingredients", &mut other, keys);
    assert_eq!((other.parent.len(), other.search.len()), (2, 1));
}
