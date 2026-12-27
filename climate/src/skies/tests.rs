use climate_rules::calendar::{Season, YEAR_TICKS};

use super::*;
use crate::state::{self, OVERWORLD};
use crate::test_host::{NETHER, TestHost};

/// The news of a server with this season, as they arrive.
fn news() -> SkyNews {
    state::with(Climate::sky_news).unwrap()
}

/// All in one test: what the client knows is the same for all threads.
#[test]
fn a_client_goes_by_what_it_was_told() {
    let mut host = TestHost::running();
    let plains = |y| sky(OVERWORLD, "minecraft:plains", 0.8, [0, y, 0]);
    forget();
    assert_eq!(plains(64), None, "told nothing");

    crate::api::set_season(&mut host, Season::Winter).unwrap();
    host.now += YEAR_TICKS / 8;
    state::with(|climate| climate.look(host.now));
    hear(news());
    assert!(plains(64).unwrap().snows);
    assert!(
        !sky(OVERWORLD, "minecraft:jungle", 0.95, [0, 64, 0])
            .unwrap()
            .snows
    );
    assert_eq!(sky(NETHER, "minecraft:plains", 0.8, [0, 64, 0]), None);

    crate::api::set_season(&mut host, Season::Summer).unwrap();
    host.now += YEAR_TICKS / 8;
    state::with(|climate| climate.look(host.now));
    hear(news());
    assert!(!plains(64).unwrap().snows);
    assert!(plains(420).unwrap().snows, "on the highest peaks");

    data::TEST_COVER.set((false, true));
    hear(news());
    assert_eq!(plains(64), None, "switched off on the server");
    data::TEST_COVER.set((true, true));
    hear(news());
    forget();
    assert_eq!(plains(64), None, "left the server");
}

#[test]
fn server_and_client_agree() {
    let mut host = TestHost::running();
    let biomes = data::tables().biomes.clone();
    let named = biomes.named.iter().filter(|(_, profile)| profile.is_some());
    let mut asked: Vec<_> = named.map(|(id, _)| (id.as_str(), 0.8)).collect();
    asked.extend([-0.5, 0.0, 0.2, 0.49, 0.8, 1.6, 2.0].map(|t| ("test:other", t)));
    for _ in 0..32 {
        host.now += YEAR_TICKS / 32;
        state::with(|climate| climate.look(host.now));
        let mut client = Known::from(news());
        for (biome, temperature) in &asked {
            for y in [40, 64, 120, 200] {
                let place = Place {
                    realm: Realm::Seasonal,
                    profile: biomes.profile(biome, *temperature).unwrap(),
                    y: y as f32,
                    depth_k: 0.0,
                };
                let server = state::with(|climate| {
                    let now = climate.now;
                    let temp = climate.weather(&place, 0.0, now, now + 1)[0].temp;
                    climate.tables.snow.sky(temp, false, 1.0).snows
                });
                let client = client.sky(OVERWORLD, biome, *temperature, y);
                assert_eq!(client.map(|sky| sky.snows), server, "{biome} at {y}");
            }
        }
    }
}

#[test]
fn a_refresh_comes_within_a_minute_and_once() {
    let mut painter = Painter::new(700);
    assert!(
        painter.tick(None),
        "the colours of the game, whatever was there"
    );
    assert!(!painter.tick(None));
    assert!(painter.tick(Some(3)), "at once after joining");
    for _ in 0..SPREAD {
        assert!(!painter.tick(Some(3)));
    }
    let mut painted = Vec::new();
    for tick in 0..2000 {
        let wanted = match tick {
            0..100 => 4,
            100..200 => 6,
            _ => 5,
        };
        if painter.tick(Some(wanted)) {
            painted.push((tick, painter.painted));
        }
    }
    assert_eq!(painted, [(700, Some(Some(5)))]);
}

#[test]
fn seasons_back_and_forth_repaint_once_a_minute_at_most() {
    for delay in [0, 99, 400, SPREAD - 1] {
        let mut painter = Painter::new(delay);
        painter.tick(Some(3));
        let mut painted = Vec::new();
        for tick in 0..6 * SPREAD {
            let wanted = if tick / 100 % 2 == 0 { 6 } else { 2 };
            if painter.tick(Some(wanted)) {
                painted.push(tick);
            }
        }
        assert!(!painted.is_empty());
        let mut gaps = painted.windows(2).map(|pair| pair[1] - pair[0]);
        assert!(gaps.all(|gap| gap >= SPREAD), "{delay}: {painted:?}");
        let mut end = (0..2 * SPREAD).filter(|_| painter.tick(Some(5)));
        assert!(end.next().is_some() && end.next().is_none(), "{delay}");
        assert_eq!(painter.painted, Some(Some(5)));
    }
}

#[test]
fn a_season_taken_back_paints_nothing() {
    let mut painter = Painter::new(700);
    painter.tick(Some(3));
    for _ in 0..500 {
        assert!(!painter.tick(Some(4)));
    }
    for _ in 0..2000 {
        assert!(!painter.tick(Some(3)));
    }
}

#[test]
fn the_setting_gives_the_colours_back_at_once() {
    let mut painter = Painter::new(700);
    painter.tick(Some(5));
    assert!(painter.tick(None));
    assert!(painter.tick(Some(5)));
    // The game made them anew.
    painter.painted = None;
    assert!(painter.tick(Some(5)));
}

#[test]
fn the_plains_turn_brown_and_the_jungle_does_not() {
    let game = BiomeColors {
        grass: 0x91_BD59,
        foliage: 0x77_AB2F,
        dry_foliage: 0xA3_7546,
        water: 0x3F_76E4,
    };
    let painted = |shade, biome: &str| {
        let mut colors = game;
        let profile = data::tables().biomes.profile(biome, 0.8).unwrap();
        paint(&mut colors, shade, &profile);
        colors
    };
    let autumn = painted(5, "minecraft:plains");
    assert!(autumn.foliage >> 16 > game.foliage >> 16);
    assert_eq!(autumn.dry_foliage, game.dry_foliage);
    assert_eq!(painted(2, "minecraft:plains"), game);
    assert_eq!(painted(5, "minecraft:jungle"), game);
}

#[test]
fn the_fog_of_a_winter_night_is_dark() {
    assert_eq!(frosted([0.0; 3], 0.12), [0.0; 3]);
    let day = frosted([0.7, 0.8, 1.0], 0.12);
    assert!(day[0] > 0.7 && day[2] <= 1.0, "{day:?}");
    assert_eq!(frosted([0.7, 0.8, 1.0], 0.0), [0.7, 0.8, 1.0]);
}
