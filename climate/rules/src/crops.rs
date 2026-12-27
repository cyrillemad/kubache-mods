//! How plants grow and die by the temperature.

/// Ticks in a row beyond a deadly temperature that a plant survives.
pub const GRACE: i64 = 24_000;

/// What a plant needs, in °C: `kill_low < min < best_low <= best_high < max < kill_high`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    /// Below it the plant dies.
    pub kill_low: Option<f32>,
    pub min: f32,
    pub best_low: f32,
    pub best_high: f32,
    pub max: f32,
    /// Above it the plant dies.
    pub kill_high: Option<f32>,
}

impl Crop {
    /// 1 in the best range, 0 at `min` and `max` and beyond them.
    pub fn speed(&self, t: f32) -> f32 {
        let warm = (t - self.min) / (self.best_low - self.min);
        let cool = (self.max - t) / (self.max - self.best_high);
        warm.min(cool).clamp(0.0, 1.0)
    }

    pub fn is_deadly(&self, t: f32) -> bool {
        self.kill_low.is_some_and(|low| t < low) || self.kill_high.is_some_and(|high| t > high)
    }
}

/// The temperature from a tick until the next piece.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub from: i64,
    pub temp: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Dead {
        at: i64,
    },
    /// The stage was over at `at`.
    Grown {
        at: i64,
        harm: i64,
    },
    Still {
        left: Option<i64>,
        harm: i64,
    },
}

struct Stretch {
    from: i64,
    speed: f64,
    /// Growth from the start of the first stretch to that of this one.
    grown: f64,
}

/// What a stretch of time does to the plants of one kind in one place.
pub struct Course {
    stretches: Vec<Stretch>,
    /// When it was deadly: from, to.
    deadly: Vec<(i64, i64)>,
    end: i64,
}

impl Course {
    /// `pieces` are in order; the first one also covers the time before it, the last one goes on
    /// to `end`.
    pub fn new(crop: &Crop, pieces: &[Piece], end: i64) -> Self {
        let mut stretches: Vec<Stretch> = Vec::with_capacity(pieces.len());
        let mut deadly: Vec<(i64, i64)> = Vec::new();
        for (i, piece) in pieces.iter().enumerate() {
            let speed = f64::from(crop.speed(piece.temp));
            let grown = stretches.last().map_or(0.0, |last| last.until(piece.from));
            if stretches.last().is_none_or(|last| last.speed != speed) {
                stretches.push(Stretch {
                    from: piece.from,
                    speed,
                    grown,
                });
            }
            if crop.is_deadly(piece.temp) {
                let from = if i == 0 { i64::MIN } else { piece.from };
                let to = pieces.get(i + 1).map_or(end, |next| next.from);
                match deadly.last_mut() {
                    Some(last) if last.1 == from => last.1 = to,
                    _ => deadly.push((from, to)),
                }
            }
        }
        Course {
            stretches,
            deadly,
            end,
        }
    }

    /// `run_to` the end.
    pub fn run(&self, from: i64, left: Option<i64>, harm: i64) -> Outcome {
        self.run_to(self.end, from, left, harm)
    }

    /// What comes first for a plant between `from` and `to`. It needs `left` more ticks at full
    /// speed, `None` if it is ripe, and at `from` it was beyond a deadly temperature for `harm`
    /// ticks in a row.
    pub fn run_to(&self, to: i64, from: i64, left: Option<i64>, harm: i64) -> Outcome {
        let to = to.min(self.end).max(from);
        let grown = left.and_then(|left| self.reached(from, left));
        let grown = grown.filter(|&at| at <= to);
        let first = self.deadly.partition_point(|&(_, end)| end <= from);
        // Deadly since when, as far as this plant is concerned.
        let since = |start: i64| if start <= from { from - harm } else { start };
        let dead = self.deadly[first..].iter().find_map(|&(start, end)| {
            let at = (since(start) + GRACE).max(from);
            (at <= end.min(to)).then_some(at)
        });
        let harm_at = |at: i64| {
            if at == from {
                return harm;
            }
            let run = self.deadly[first..].iter().find(|&&(_, end)| end >= at);
            run.map_or(0, |&(start, _)| (at - since(start)).max(0))
        };
        match (grown, dead) {
            (Some(at), dead) if dead.is_none_or(|dead| at <= dead) => Outcome::Grown {
                at,
                harm: harm_at(at),
            },
            (_, Some(at)) => Outcome::Dead { at },
            _ => Outcome::Still {
                left: left.map(|left| {
                    let more = self.growth(to) - self.growth(from);
                    // Not over yet, whatever the rounding says.
                    ((left as f64 - more).round() as i64).clamp(1, left.max(1))
                }),
                harm: harm_at(to),
            },
        }
    }

    /// Growth from the start of the first stretch to `tick`.
    fn growth(&self, tick: i64) -> f64 {
        let after = self.stretches.partition_point(|s| s.from <= tick);
        let stretch = self.stretches.get(after.saturating_sub(1));
        stretch.map_or(0.0, |stretch| stretch.until(tick))
    }

    /// The first tick with `left` more growth than at `from`, if the last speed went on for ever.
    fn reached(&self, from: i64, left: i64) -> Option<i64> {
        if left <= 0 {
            return Some(from);
        }
        let want = self.growth(from) + left as f64;
        let after = self.stretches.partition_point(|s| s.grown < want);
        let stretch = self.stretches.get(after.saturating_sub(1))?;
        let ticks = (want - stretch.grown) / stretch.speed;
        // Sums of tenths are a little off.
        let ticks = (ticks - 1e-6).ceil();
        (ticks.is_finite() && ticks < 1e15).then(|| (stretch.from + ticks as i64).max(from))
    }
}

impl Stretch {
    fn until(&self, tick: i64) -> f64 {
        self.grown + (tick - self.from) as f64 * self.speed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHEAT: Crop = Crop {
        kill_low: Some(-2.0),
        min: 4.0,
        best_low: 14.0,
        best_high: 24.0,
        max: 32.0,
        kill_high: Some(42.0),
    };

    fn course(pieces: &[(i64, f32)], end: i64) -> Course {
        let pieces: Vec<_> = pieces
            .iter()
            .map(|&(from, temp)| Piece { from, temp })
            .collect();
        Course::new(&WHEAT, &pieces, end)
    }

    #[track_caller]
    fn near(got: f32, want: f32) {
        assert!((got - want).abs() < 1e-4, "{got}, want {want}");
    }

    #[test]
    fn speed_is_full_in_the_best_range_and_falls_to_zero_at_the_limits() {
        for (t, want) in [
            (3.0, 0.0),
            (4.0, 0.0),
            (8.0, 0.4),
            (14.0, 1.0),
            (24.0, 1.0),
            (28.0, 0.5),
            (32.0, 0.0),
            (33.0, 0.0),
        ] {
            near(WHEAT.speed(t), want);
        }
    }

    #[test]
    fn only_beyond_the_deadly_temperatures_it_dies() {
        assert!(WHEAT.is_deadly(-2.1) && WHEAT.is_deadly(42.1));
        assert!(!WHEAT.is_deadly(-2.0) && !WHEAT.is_deadly(42.0));
        let hardy = Crop {
            kill_low: None,
            kill_high: None,
            ..WHEAT
        };
        assert!(!hardy.is_deadly(-100.0) && !hardy.is_deadly(100.0));
    }

    #[test]
    fn growth_is_the_integral_of_the_speed() {
        let c = course(&[(0, 20.0), (1000, 8.0)], 10_000);
        assert_eq!(
            c.run(0, Some(1400), 0),
            Outcome::Grown { at: 2000, harm: 0 }
        );
        let still = Outcome::Still {
            left: Some(4900),
            harm: 0,
        };
        assert_eq!(c.run(500, Some(9000), 0), still);
    }

    #[test]
    fn a_plant_dies_after_twenty_minutes_in_a_row() {
        let c = course(&[(0, -5.0)], 30_000);
        let dead = Outcome::Dead { at: 24_000 };
        assert_eq!(c.run(0, Some(4096), 0), dead);
        assert_eq!(c.run(0, None, 0), dead);
        assert_eq!(c.run(20_000, None, 20_000), dead);
        // It may have been beyond it already when the plant was looked at last.
        assert_eq!(
            c.run(20_000, None, 0),
            Outcome::Still {
                left: None,
                harm: 10_000
            }
        );
    }

    #[test]
    fn a_warm_moment_starts_the_grace_anew() {
        let c = course(&[(0, -5.0), (23_999, 0.0), (24_100, -5.0)], 40_000);
        let still = Outcome::Still {
            left: None,
            harm: 15_900,
        };
        assert_eq!(c.run(0, None, 0), still);
    }

    #[test]
    fn heat_and_frost_one_after_the_other_count_together() {
        let c = course(&[(0, -5.0), (12_000, 50.0)], 30_000);
        assert_eq!(c.run(0, None, 0), Outcome::Dead { at: 24_000 });
    }

    #[test]
    fn growth_before_death_comes_first() {
        let c = course(&[(0, 20.0), (5000, -5.0)], 60_000);
        assert_eq!(
            c.run(0, Some(4096), 0),
            Outcome::Grown { at: 4096, harm: 0 }
        );
        assert_eq!(c.run(4096, Some(4096), 0), Outcome::Dead { at: 29_000 });
    }

    #[test]
    fn the_first_piece_also_covers_the_time_before_it() {
        let c = course(&[(1000, 20.0)], 2000);
        assert_eq!(
            c.run(0, Some(1500), 0),
            Outcome::Grown { at: 1500, harm: 0 }
        );
    }

    #[test]
    fn nothing_happens_in_no_time() {
        let c = course(&[(0, 20.0)], 500);
        let still = Outcome::Still {
            left: Some(10),
            harm: 7,
        };
        assert_eq!(c.run(500, Some(10), 7), still);
        assert_eq!(c.run(900, Some(10), 7), still);
    }

    #[test]
    fn a_stage_without_length_is_over_at_once() {
        let c = course(&[(0, -5.0)], 500);
        assert_eq!(c.run(100, Some(0), 7), Outcome::Grown { at: 100, harm: 7 });
    }

    /// 0..1, the same for every run.
    fn noise(seed: &mut u64) -> f32 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Stage by stage until `end`: when each was over, and the death.
    fn live(c: &Course, end: i64, step: i64) -> (Vec<i64>, Option<i64>) {
        let (mut stages, mut at, mut left, mut harm) = (Vec::new(), 0, Some(4096), 0);
        while at < end {
            // A look only sees what has happened by then.
            let now = (at / step + 1) * step;
            match c.run_to(now.min(end), at, left, harm) {
                Outcome::Dead { at } => return (stages, Some(at)),
                Outcome::Grown { at: grown, harm: h } => {
                    stages.push(grown);
                    (at, left, harm) = (grown, Some(4096), h);
                }
                Outcome::Still { left: l, harm: h } => {
                    (at, left, harm) = (now.min(end), l, h);
                }
            }
        }
        (stages, None)
    }

    #[test]
    fn one_long_run_equals_many_short_ones() {
        let day = 24_000;
        for (low, high) in [(-6.0, 45.0), (2.0, 30.0), (-8.0, 10.0)] {
            let mut seed = 7;
            let end = 30 * day;
            let pieces: Vec<_> = (0..20)
                .map(|i| (i * end / 20, low + (high - low) * noise(&mut seed)))
                .collect();
            let c = course(&pieces, end);
            let (stages, death) = live(&c, end, end);
            let (short, short_death) = live(&c, end, 1200);
            assert_eq!(death, short_death);
            assert_eq!(stages.len(), short.len(), "{low}..{high}");
            for (a, b) in stages.iter().zip(&short) {
                // Each look rounds what is left to a tick.
                assert!((a - b).abs() <= 2 + a / 1000, "{a} and {b}");
            }
        }
    }
}
