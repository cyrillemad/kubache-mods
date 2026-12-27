//! A heated room while nobody is there: how warm it was and what its sources burned.

use crate::crops::Piece;
use crate::rooms::{decay, equilibrium, held_loss};

/// A heat source and what it has to burn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Supply {
    /// Its power as long as nothing holds it back.
    pub heat: f32,
    /// Power times ticks.
    pub fuel: f64,
    /// It gives no more than keeps the room at this temperature.
    pub limit: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AwayRoom {
    pub temp: f32,
    pub cells: u32,
    pub loss: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Away {
    pub pieces: Vec<Piece>,
    /// What each source burned, power times ticks.
    pub spent: Vec<f64>,
    /// The temperature at the end.
    pub temp: f32,
}

/// The room from the start of `outside` until `to`. The pieces have it at the temperature it tends
/// to, which it reaches within minutes; only the last one counts how far it has come.
pub fn away(room: &AwayRoom, supplies: &[Supply], outside: &[Piece], to: i64) -> Away {
    let mut left: Vec<f64> = supplies.iter().map(|s| s.fuel).collect();
    let mut rates = vec![0.0; supplies.len()];
    // Nearly every step is a day long.
    let mut kept = (0, 1.0);
    let mut result = Away {
        pieces: Vec::with_capacity(outside.len() + supplies.len()),
        spent: vec![0.0; supplies.len()],
        temp: room.temp,
    };
    for (i, piece) in outside.iter().enumerate() {
        let end = outside.get(i + 1).map_or(to, |next| next.from).min(to);
        let mut at = piece.from;
        loop {
            let temp = share(room, supplies, &left, piece.temp, &mut rates);
            if result.pieces.last().is_none_or(|last| last.temp != temp) {
                result.pieces.push(Piece { from: at, temp });
            }
            if at >= end {
                break;
            }
            // Until the first one runs out.
            let lasts = left.iter().zip(&rates).filter(|&(_, &rate)| rate > 0.0);
            let lasts = lasts.map(|(left, rate)| (left / rate).ceil());
            let ticks = lasts.fold((end - at) as f64, f64::min).max(1.0);
            for ((left, rate), spent) in left.iter_mut().zip(&rates).zip(&mut result.spent) {
                let burned = (rate * ticks).min(*left);
                *left -= burned;
                *spent += burned;
            }
            let ticks = ticks as i64;
            if ticks != kept.0 {
                kept = (ticks, decay(room.loss, room.cells, ticks));
            }
            result.temp = temp + (result.temp - temp) * kept.1;
            at += ticks;
            if at >= end {
                break;
            }
        }
    }
    result
}

/// Sets how fast each source burns now; the temperature that the room tends to.
fn share(
    room: &AwayRoom,
    supplies: &[Supply],
    left: &[f64],
    outside: f32,
    rates: &mut [f64],
) -> f32 {
    let is_lit = |i: usize| left[i] > 0.0 && supplies[i].heat > 0.0;
    let mut heat = 0.0;
    for (i, supply) in supplies.iter().enumerate() {
        rates[i] = 0.0;
        if is_lit(i) && supply.limit.is_none() {
            rates[i] = f64::from(supply.heat);
            heat += supply.heat;
        }
    }
    // Who wants it warmest goes on when the others have enough already, so it comes first.
    let mut below = f32::INFINITY;
    loop {
        let limits = supplies.iter().enumerate();
        let limits = limits.filter_map(|(i, s)| s.limit.filter(|&l| is_lit(i) && l < below));
        let Some(limit) = limits.reduce(f32::max) else {
            return equilibrium(outside, heat, room.loss);
        };
        below = limit;
        let is_one = |i: usize| is_lit(i) && supplies[i].limit == Some(limit);
        let all: f32 = (0..supplies.len())
            .filter(|&i| is_one(i))
            .map(|i| supplies[i].heat)
            .sum();
        let need = (limit - outside) * held_loss(room.loss) - heat;
        let part = (need / all).clamp(0.0, 1.0);
        for i in (0..supplies.len()).filter(|&i| is_one(i)) {
            rates[i] = f64::from(supplies[i].heat * part);
        }
        heat += all * part;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 24_000;

    fn room() -> AwayRoom {
        AwayRoom {
            temp: 20.0,
            cells: 1000,
            loss: 400.0,
        }
    }

    fn cold(days: i64) -> Vec<Piece> {
        let day = |d| Piece {
            from: d * DAY,
            temp: -3.0,
        };
        (0..days).map(day).collect()
    }

    fn source(heat: f32, fuel: f64, limit: Option<f32>) -> Supply {
        Supply { heat, fuel, limit }
    }

    fn at(away: &Away, tick: i64) -> f32 {
        away.pieces.iter().rfind(|p| p.from <= tick).unwrap().temp
    }

    #[track_caller]
    fn near(got: f64, want: f64) {
        let most = want.abs().max(1.0) * 1e-4;
        assert!((got - want).abs() <= most, "{got}, want {want}");
    }

    #[test]
    fn a_room_is_warm_until_its_fuel_ends() {
        let fuel = 8000.0 * 60_000.0;
        let a = away(&room(), &[source(8000.0, fuel, None)], &cold(5), 5 * DAY);
        near(at(&a, 30_000).into(), 17.0);
        near(at(&a, 59_999).into(), 17.0);
        near(at(&a, 60_000).into(), -3.0);
        near(at(&a, 100_000).into(), -3.0);
        near(a.spent[0], fuel);
        near(a.temp.into(), -3.0);
    }

    #[test]
    fn it_cools_and_warms_with_inertia() {
        let a = away(&room(), &[], &cold(1), 4500);
        // 225 s of 90·1000/400: one time constant.
        near(a.temp.into(), -3.0 + 23.0 * f64::exp(-1.0));
    }

    #[test]
    fn a_limit_takes_only_the_heat_it_needs() {
        let a = away(&room(), &[source(8000.0, 1e12, Some(10.0))], &cold(1), DAY);
        near(at(&a, 12_000).into(), 10.0);
        near(a.spent[0], 13.0 * 400.0 * DAY as f64);
    }

    #[test]
    fn a_limit_out_of_reach_takes_all_there_is() {
        let a = away(&room(), &[source(4000.0, 1e12, Some(30.0))], &cold(1), DAY);
        near(at(&a, 0).into(), 7.0);
        near(a.spent[0], 4000.0 * DAY as f64);
    }

    #[test]
    fn heat_without_a_limit_is_counted_first() {
        let fire = source(50.0, f64::INFINITY, None);
        let heater = source(8000.0, 1e12, Some(10.0));
        let a = away(&room(), &[heater, fire], &cold(1), DAY);
        near(at(&a, 0).into(), 10.0);
        near(a.spent[0], (13.0 * 400.0 - 50.0) * DAY as f64);
        near(a.spent[1], 50.0 * DAY as f64);
    }

    #[test]
    fn sources_with_one_limit_share_by_their_heat() {
        let heaters = [
            source(8000.0, 1e12, Some(10.0)),
            source(4000.0, 1e12, Some(10.0)),
        ];
        let a = away(&room(), &heaters, &cold(1), DAY);
        near(a.spent[0], 2.0 * a.spent[1]);
        near(a.spent[0] + a.spent[1], 13.0 * 400.0 * DAY as f64);
    }

    #[test]
    fn who_wants_it_warmer_heats_alone_once_the_other_has_enough() {
        let heaters = [
            source(8000.0, 1e12, Some(5.0)),
            source(8000.0, 1e12, Some(10.0)),
        ];
        let a = away(&room(), &heaters, &cold(1), DAY);
        near(at(&a, 0).into(), 10.0);
        near(a.spent[0], 0.0);
    }

    #[test]
    fn when_one_runs_out_the_other_takes_over() {
        let heaters = [
            source(8000.0, 100.0 * 4000.0, None),
            source(8000.0, 1e12, Some(10.0)),
        ];
        let a = away(&room(), &heaters, &cold(1), 1000);
        // 17° from the first one alone for 50 ticks, then the second one holds 10°.
        near(at(&a, 49).into(), 17.0);
        near(at(&a, 50).into(), 10.0);
        near(a.spent[1], 13.0 * 400.0 * 950.0);
    }

    #[test]
    fn a_warm_day_needs_no_heater() {
        let warm = [Piece {
            from: 0,
            temp: 22.0,
        }];
        let a = away(&room(), &[source(8000.0, 1e12, Some(10.0))], &warm, DAY);
        near(at(&a, 0).into(), 22.0);
        assert_eq!(a.spent, [0.0]);
    }

    #[test]
    fn without_any_time_nothing_changes() {
        let outside = [Piece {
            from: 700,
            temp: -3.0,
        }];
        let a = away(&room(), &[source(8000.0, 9.0, None)], &outside, 700);
        assert_eq!((a.temp, a.spent), (20.0, vec![0.0]));
        assert_eq!(a.pieces[0].from, 700);
    }

    #[test]
    #[ignore = "a measurement, run with --release"]
    fn cost_of_a_year() {
        let sources = [
            source(8000.0, 1e12, Some(15.0)),
            source(8000.0, 1e12, None),
            source(1500.0, 1e8, None),
            source(50.0, f64::INFINITY, None),
        ];
        let outside: Vec<_> = (0..2160)
            .map(|d| Piece {
                from: d * DAY,
                temp: (d as f32 / 340.0).sin() * 14.0,
            })
            .collect();
        let start = std::time::Instant::now();
        for _ in 0..1000 {
            std::hint::black_box(away(&room(), &sources, &outside, 2160 * DAY));
        }
        println!("a year: {:?}", start.elapsed() / 1000);
    }
}
