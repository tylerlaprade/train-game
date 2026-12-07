use std::time::Instant;

use rand::RngExt;
use rand::rngs::SmallRng;

pub const SEG_HEIGHT: usize = 13;
pub const SMOKE_RISE: f32 = -8.0;
pub const SMOKE_MAX_AGE: f32 = 3.0;
pub const SMOKE_SPAWN_INTERVAL: f32 = 0.08;
pub const TRAIN_SPEED_CELLS_PER_SEC: f32 = 32.0;
pub const TUMBLEWEED_ROLL_CELLS_PER_SEC: f32 = 6.0;
pub const DAY_CYCLE_SECS: f32 = 84.0;
pub const TIME_DEBUG_SKIP_SECS: f32 = DAY_CYCLE_SECS * 0.125;
pub const WEATHER_CYCLE_SECS: f32 = DAY_CYCLE_SECS * 1.65;
pub const WEATHER_EVENT_PHASE: f32 = 0.43;
pub const BIOME_TRANSITION_DISTANCE: f32 = TRAIN_SPEED_CELLS_PER_SEC * DAY_CYCLE_SECS * 0.5;
pub const BIOME_BLEND_FRACTION: f32 = 0.25;
pub const BIOME_BLEND_START_DISTANCE: f32 =
    BIOME_TRANSITION_DISTANCE * (1.0 - BIOME_BLEND_FRACTION);
pub const BIOME_MIDDLE_DISTANCE: f32 = BIOME_BLEND_START_DISTANCE * 0.5;
pub const TRAIN_KEEP_MOVING_MS: u128 = 650;
pub const CELEBRATE_MS: u128 = 900;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarKind {
    Boxcar,
    Tanker,
    Hopper,
    Passenger,
    Flatcar,
    Gondola,
}

impl CarKind {
    pub fn rotate(idx: usize) -> Self {
        const KINDS: &[CarKind] = &[
            CarKind::Boxcar,
            CarKind::Tanker,
            CarKind::Passenger,
            CarKind::Hopper,
            CarKind::Flatcar,
            CarKind::Gondola,
        ];
        KINDS[idx % KINDS.len()]
    }
}

#[derive(Clone, Copy, Debug)]
pub enum CarColor {
    Yellow,
    Green,
    Cyan,
    Blue,
    Magenta,
    Orange,
    Brown,
    Olive,
}

impl CarColor {
    pub fn rotate(idx: usize) -> Self {
        const COLORS: &[CarColor] = &[
            CarColor::Yellow,
            CarColor::Green,
            CarColor::Cyan,
            CarColor::Blue,
            CarColor::Magenta,
            CarColor::Orange,
            CarColor::Brown,
            CarColor::Olive,
        ];
        COLORS[idx % COLORS.len()]
    }
}

#[derive(Clone, Debug)]
pub struct Car {
    pub kind: CarKind,
    pub color: CarColor,
}

#[derive(Clone, Debug)]
pub struct Smoke {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub age: f32,
}

pub struct Game {
    pub screen_cols: u16,
    pub screen_rows: u16,

    pub head_x: f32,
    pub velocity: f32,
    /// Monotonic, unwrapped distance the train has traveled (signed: forward
    /// motion adds, backward motion subtracts). Used to drive parallax so the
    /// terrain stops with the train and reverses on backwards motion.
    pub distance_traveled: f32,
    /// How far the wind has rolled every tumbleweed, train moving or not.
    pub tumbleweed_roll: f32,
    /// Furthest-back distance the train has reached since the last car was
    /// earned. A new car ("another wheel") is granted once the train has
    /// traveled one full `cycle` forward of this point, so only a genuine
    /// round trip earns a wheel — wiggling left and right does not. The
    /// anchor follows the train backwards, so after reversing a long way a
    /// single forward lap from wherever it ended up still earns a wheel.
    wheel_anchor: f32,

    pub cars: Vec<Car>,
    /// Index in `cars` of a car that hasn't been announced yet. We delay the
    /// "another wheel" voice until the new car first appears on screen so the
    /// audio matches what the player sees.
    pub unannounced_car: Option<usize>,

    pub smoke: Vec<Smoke>,
    smoke_spawn_accum: f32,

    pub rng: SmallRng,
    pub started_at: Instant,
    time_offset_secs: f32,
    weather_offset_secs: f32,
    pub last_tick: Instant,

    pub last_move: Option<Instant>,
    pub last_celebrate: Option<Instant>,

    pub quit: bool,
}

impl Game {
    pub fn new(cols: u16, rows: u16) -> Self {
        let now = Instant::now();
        Self {
            screen_cols: cols,
            screen_rows: rows,
            // Engine fully visible at the left edge; caboose still off-screen
            // left, waiting to follow the engine into the scene.
            head_x: crate::renderer::ENGINE.width as f32 - 1.0,
            velocity: 0.0,
            distance_traveled: 0.0,
            tumbleweed_roll: 0.0,
            wheel_anchor: 0.0,
            cars: Vec::new(),
            unannounced_car: None,
            smoke: Vec::new(),
            smoke_spawn_accum: 0.0,
            rng: rand::make_rng(),
            started_at: now,
            time_offset_secs: 0.0,
            weather_offset_secs: 0.0,
            last_tick: now,
            last_move: None,
            last_celebrate: None,
            quit: false,
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.screen_cols = cols;
        self.screen_rows = rows;
        let c = self.cycle();
        if c > 0 {
            self.head_x = self.head_x.rem_euclid(c as f32);
        }
    }

    pub fn elapsed_secs(&self) -> f32 {
        self.started_at.elapsed().as_secs_f32() + self.time_offset_secs
    }

    pub fn weather_elapsed_secs(&self) -> f32 {
        self.started_at.elapsed().as_secs_f32() + self.weather_offset_secs
    }

    pub fn advance_time_of_day(&mut self) {
        self.time_offset_secs += TIME_DEBUG_SKIP_SECS;
    }

    pub fn trigger_weather(&mut self) {
        let current = self.weather_elapsed_secs().rem_euclid(WEATHER_CYCLE_SECS);
        let target = WEATHER_CYCLE_SECS * WEATHER_EVENT_PHASE;
        self.weather_offset_secs += (target - current).rem_euclid(WEATHER_CYCLE_SECS);
    }

    /// Distance the head must travel before wrapping back to 0. Picked so
    /// the new engine reaches the left edge of the screen at the exact
    /// moment the old caboose is halfway off the right edge — the `+cycle`
    /// copy of the caboose takes over from the shift-0 copy seamlessly,
    /// making the wrap invisible. Adding a car bumps `cycle` by exactly the
    /// car's width, which keeps the visible `+cycle` caboose at the same
    /// screen position across the insertion (the new car lands off-screen
    /// right, between the off-screen `+cycle` engine and the on-screen
    /// `+cycle` caboose).
    pub fn cycle(&self) -> i32 {
        let screen = i32::from(self.screen_cols);
        let train = self.train_total_width();
        let half_caboose = crate::renderer::CABOOSE.width as i32 / 2;
        screen + train - half_caboose - 1
    }

    pub fn train_total_width(&self) -> i32 {
        let mut w = crate::renderer::ENGINE.width as i32;
        for car in &self.cars {
            w += crate::renderer::car_sprite(car.kind).width as i32;
        }
        w += crate::renderer::CABOOSE.width as i32;
        w
    }

    /// Top row of the train. Puts it ~40% down the screen so there's plenty
    /// of sky for smoke and a grass apron below.
    pub fn train_top(&self) -> usize {
        let rows = self.screen_rows as usize;
        let from_top = (rows as f32 * 0.4) as usize;
        from_top.max(6).min(rows.saturating_sub(SEG_HEIGHT + 1))
    }

    pub fn engine_smokestack_world_x(&self) -> f32 {
        let smokestack_col_in_sprite = 49_i32;
        let engine_left = self.head_x - (crate::renderer::ENGINE.width as f32 - 1.0);
        engine_left + smokestack_col_in_sprite as f32
    }

    pub fn engine_smokestack_top_row(&self) -> i32 {
        self.train_top() as i32
    }

    /// On-screen horizontal position of the engine as a stereo pan value in
    /// [-1.0, 1.0] (-1 = hard left, 0 = center, +1 = hard right). Drives the
    /// spatial audio so the chug and whistle track the engine across the
    /// screen. The train is drawn at three wrap offsets; we follow whichever
    /// engine copy is nearest the screen, so the sound re-enters from the left
    /// once the engine slides off the right edge.
    pub fn engine_pan(&self) -> f32 {
        let cols = f32::from(self.screen_cols.max(1));
        let half_engine = (crate::renderer::ENGINE.width as f32 - 1.0) / 2.0;
        let center = self.head_x - half_engine;
        let cycle = self.cycle().max(1) as f32;
        let screen_center = cols / 2.0;
        let mut nearest = center;
        for shift in [-cycle, 0.0, cycle] {
            let c = center + shift;
            if (c - screen_center).abs() < (nearest - screen_center).abs() {
                nearest = c;
            }
        }
        ((nearest / cols) * 2.0 - 1.0).clamp(-1.0, 1.0)
    }

    /// Returns the number of new-car *announcements* this tick (0 or 1). A
    /// car can be added on a wrap event but the announcement is deferred
    /// until the new car is actually visible on screen (see `unannounced_car`).
    pub fn tick(&mut self) -> u32 {
        self.tick_at(Instant::now())
    }

    fn tick_at(&mut self, now: Instant) -> u32 {
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;

        let moving = matches!(self.last_move, Some(t) if now.duration_since(t).as_millis() < TRAIN_KEEP_MOVING_MS);
        if !moving {
            self.velocity *= 0.5_f32.powf(dt * 10.0);
            if self.velocity.abs() < 0.05 {
                self.velocity = 0.0;
            }
        }

        let cycle = self.cycle() as f32;
        self.head_x += self.velocity * dt;
        if cycle > 0.0 {
            self.head_x = self.head_x.rem_euclid(cycle);
        }
        self.distance_traveled += self.velocity * dt;
        self.tumbleweed_roll += TUMBLEWEED_ROLL_CELLS_PER_SEC * dt;

        self.award_wheels(cycle);

        let announce = if let Some(idx) = self.unannounced_car {
            if self.car_is_on_screen(idx) {
                self.unannounced_car = None;
                self.last_celebrate = Some(now);
                1
            } else {
                0
            }
        } else {
            0
        };

        self.smoke_spawn_accum += dt;
        while self.smoke_spawn_accum >= SMOKE_SPAWN_INTERVAL {
            self.smoke_spawn_accum -= SMOKE_SPAWN_INTERVAL;
            self.spawn_smoke_puff();
        }

        let wind = -self.velocity * 0.7;
        self.smoke.retain_mut(|s| {
            s.x += (s.vx + wind) * dt;
            s.y += s.vy * dt;
            s.vy *= (0.6_f32).powf(dt);
            s.age += dt;
            s.age < SMOKE_MAX_AGE
        });

        announce
    }

    /// Grant a new car for each full `cycle` of forward travel.
    ///
    /// Progress is measured from `wheel_anchor`, the furthest-back point the
    /// train has reached since the last car. The anchor tracks the train
    /// backwards, so reversing never earns a wheel and never inflates the
    /// next one: from wherever the train ends up, one forward lap earns the
    /// next car. Because this works off the unwrapped `distance_traveled`
    /// rather than the wrapped `head_x`, wiggling back and forth across the
    /// wrap point no longer mints wheels without real forward progress.
    ///
    /// An earned car is only spliced in once the seam it would open is off
    /// screen (see [`Game::new_car_slot_is_off_screen`]). Distance and
    /// `head_x` normally stay in lockstep, but anything that breaks their
    /// phase — a terminal resize part-way through a lap, or reversing and
    /// re-anchoring mid-screen — would otherwise let a car materialize in
    /// plain sight. Holding the award costs at most one extra lap, once:
    /// the anchor is reset at the moment of insertion, which re-locks the
    /// two together for every lap after it.
    fn award_wheels(&mut self, cycle: f32) {
        if cycle <= 0.0 {
            return;
        }
        self.wheel_anchor = self.wheel_anchor.min(self.distance_traveled);
        if self.distance_traveled - self.wheel_anchor >= cycle && self.new_car_slot_is_off_screen()
        {
            self.add_car();
            self.wheel_anchor = self.distance_traveled;
        }
    }

    /// Is the slot the next car would occupy — directly behind the engine —
    /// out of sight?
    ///
    /// New cars go in at `cars[0]`, so the slot's right edge sits one column
    /// left of the engine's left edge, and it is off the left of the screen
    /// exactly when the engine's tail has not finished entering yet. The
    /// other two wrap copies never need checking: the `-cycle` copy is a full
    /// cycle further left, and inserting a car grows `cycle` by that car's
    /// width, which pins the `+cycle` copy of the slot past the right edge.
    /// So the whole train behind the engine is off screen and the splice is
    /// invisible.
    fn new_car_slot_is_off_screen(&self) -> bool {
        self.head_x.floor() as i32 - (crate::renderer::ENGINE.width as i32) < 0
    }

    /// Test helper: move the train `delta` cells (signed, in world space) and
    /// report how many cars the move earned, exercising the same wheel logic
    /// a live tick runs.
    #[cfg(test)]
    fn travel(&mut self, delta: f32) -> usize {
        let before = self.cars.len();
        self.distance_traveled += delta;
        let cycle = self.cycle() as f32;
        self.award_wheels(cycle);
        self.cars.len() - before
    }

    /// Is car at index `idx` at least partially within the screen at any of
    /// the renderer's three wrap-offsets?
    fn car_is_on_screen(&self, idx: usize) -> bool {
        if idx >= self.cars.len() {
            return false;
        }
        let engine_w = crate::renderer::ENGINE.width as i32;
        let mut right = self.head_x.floor() as i32 - engine_w;
        for (i, car) in self.cars.iter().enumerate() {
            let w = crate::renderer::car_sprite(car.kind).width as i32;
            let left = right - w + 1;
            if i == idx {
                let cycle = self.cycle();
                let screen = i32::from(self.screen_cols);
                for shift in [-cycle, 0, cycle] {
                    let l = left + shift;
                    let r = right + shift;
                    if r >= 0 && l < screen {
                        return true;
                    }
                }
                return false;
            }
            right = left - 1;
        }
        false
    }

    fn spawn_smoke_puff(&mut self) {
        let base_x = self.engine_smokestack_world_x();
        let base_y = self.engine_smokestack_top_row() as f32 - 0.5;
        let n = self.rng.random_range(2..=4);
        for _ in 0..n {
            let dx: f32 = self.rng.random_range(-0.8..0.8);
            let dy: f32 = self.rng.random_range(-0.3..0.3);
            let vx: f32 = self.rng.random_range(-1.5..1.5);
            let vy: f32 = SMOKE_RISE + self.rng.random_range(-1.5..1.5);
            self.smoke.push(Smoke {
                x: base_x + dx,
                y: base_y + dy,
                vx,
                vy,
                age: 0.0,
            });
        }
    }

    fn add_car(&mut self) {
        let idx = self.cars.len();
        // Insert right behind the engine (cars[0]) rather than right in
        // front of the caboose (cars.push). Visually, the engine "pulls" a
        // new car out — the chain extends backward toward the caboose
        // rather than the caboose shoving back to make room.
        self.cars.insert(
            0,
            Car {
                kind: CarKind::rotate(idx),
                color: CarColor::rotate(idx),
            },
        );
        if let Some(prev) = self.unannounced_car {
            self.unannounced_car = Some(prev + 1);
        } else {
            self.unannounced_car = Some(0);
        }
    }

    pub fn nudge_forward(&mut self) {
        self.velocity = TRAIN_SPEED_CELLS_PER_SEC;
        self.last_move = Some(Instant::now());
    }

    pub fn nudge_backward(&mut self) {
        self.velocity = -TRAIN_SPEED_CELLS_PER_SEC;
        self.last_move = Some(Instant::now());
    }

    pub fn moving_recently(&self) -> bool {
        matches!(self.last_move, Some(t) if t.elapsed().as_millis() < TRAIN_KEEP_MOVING_MS + 200)
    }

    pub fn celebrating(&self) -> bool {
        matches!(self.last_celebrate, Some(t) if t.elapsed().as_millis() < CELEBRATE_MS)
    }

    /// A biome holds the screen from halfway through the blend that brings it in
    /// to halfway through the blend that takes it away, and `BIOME_MIDDLE_DISTANCE`
    /// into its segment is the middle of that span.
    pub fn skip_to_next_biome(&mut self) {
        let distance = self.distance_traveled.max(0.0);
        let current_biome =
            ((distance - BIOME_MIDDLE_DISTANCE) / BIOME_TRANSITION_DISTANCE).round();
        self.distance_traveled =
            (current_biome + 1.0) * BIOME_TRANSITION_DISTANCE + BIOME_MIDDLE_DISTANCE;
    }
}

#[cfg(test)]
mod tests {
    use super::{Car, CarColor, CarKind, Game};
    use crate::game::{
        BIOME_MIDDLE_DISTANCE, BIOME_TRANSITION_DISTANCE, TRAIN_SPEED_CELLS_PER_SEC,
    };
    use std::time::Duration;

    #[test]
    fn cycle_aligns_new_engine_with_caboose_half_off_right() {
        let mut game = Game::new(200, 40);
        for idx in 0..3 {
            game.cars.push(Car {
                kind: CarKind::rotate(idx),
                color: CarColor::rotate(idx),
            });
        }

        // At head_x = cycle (the wrap moment), the shift-0 caboose's right
        // edge sits exactly half a caboose-width past the right edge of
        // the screen — coinciding with the shift-(-cycle) engine's right
        // edge reaching column 0.
        let engine_w = crate::renderer::ENGINE.width as i32;
        let car_w = crate::renderer::car_sprite(CarKind::Boxcar).width as i32;
        let half_caboose = crate::renderer::CABOOSE.width as i32 / 2;
        let caboose_right_at_wrap = game.cycle() - engine_w - 3 * car_w;
        assert_eq!(
            caboose_right_at_wrap,
            i32::from(game.screen_cols) - 1 + half_caboose,
            "caboose should be half off the right edge at the wrap moment",
        );
    }

    #[test]
    fn engine_pan_tracks_engine_left_to_right_then_wraps_back() {
        let mut game = Game::new(200, 40);
        let half_engine = (crate::renderer::ENGINE.width as f32 - 1.0) / 2.0;

        // Engine centered on screen -> centered pan.
        game.head_x = 100.0 + half_engine;
        assert!(game.engine_pan().abs() < 0.01);

        // Engine against the left edge -> hard left (negative).
        game.head_x = half_engine;
        assert!(game.engine_pan() < -0.9);

        // Engine against the right edge -> hard right (positive).
        game.head_x = 200.0 + half_engine;
        assert!(game.engine_pan() > 0.9);

        // Just before the wrap, the nearest engine copy is the one re-entering
        // from the left, so the pan snaps back to the left rather than staying
        // pinned to the right.
        game.head_x = (game.cycle() - 1) as f32;
        assert!(game.engine_pan() < -0.9);
    }

    #[test]
    fn backward_wrap_does_not_add_car() {
        let mut game = Game::new(200, 40);

        game.head_x = 0.1;
        game.velocity = -TRAIN_SPEED_CELLS_PER_SEC;

        assert_eq!(game.tick_at(game.last_tick + Duration::from_secs(1)), 0);
        assert_eq!(game.cars.len(), 0);
    }

    #[test]
    fn forward_wrap_adds_car_off_screen_so_announcement_is_deferred() {
        let mut game = Game::new(200, 40);

        game.head_x = (game.cycle() - 1) as f32;
        game.distance_traveled = game.cycle() as f32 - 1.0;
        game.velocity = TRAIN_SPEED_CELLS_PER_SEC;

        let announced = game.tick_at(game.last_tick + Duration::from_secs(1));
        assert_eq!(game.cars.len(), 1);
        assert_eq!(
            announced, 0,
            "new car should be off-screen at the wrap moment so the voice waits"
        );
    }

    #[test]
    fn new_car_announcement_fires_when_inserted_car_first_reaches_screen() {
        let mut game = Game::new(200, 40);

        game.head_x = (game.cycle() - 1) as f32;
        game.distance_traveled = game.cycle() as f32 - 1.0;
        game.velocity = TRAIN_SPEED_CELLS_PER_SEC;
        assert_eq!(game.tick_at(game.last_tick + Duration::from_secs(1)), 0);
        assert_eq!(game.unannounced_car, Some(0));

        game.velocity = 0.0;
        game.head_x = crate::renderer::ENGINE.width as f32 - 1.0;
        assert_eq!(game.tick(), 0);
        assert_eq!(game.unannounced_car, Some(0));

        game.head_x = crate::renderer::ENGINE.width as f32;
        assert_eq!(game.tick(), 1);
        assert_eq!(game.unannounced_car, None);
    }

    #[test]
    fn wiggling_back_and_forth_without_a_full_lap_adds_no_car() {
        let mut game = Game::new(200, 40);
        let cycle = game.cycle() as f32;

        // Move forward and back, but never advance a full lap past the
        // furthest-back point, so no car should ever be earned.
        for &delta in &[0.5, -0.9, 0.8, -0.7, 0.8, -0.7] {
            assert_eq!(game.travel(delta * cycle), 0);
        }
        assert_eq!(game.cars.len(), 0);
    }

    #[test]
    fn one_forward_lap_from_far_back_adds_exactly_one_car() {
        let mut game = Game::new(200, 40);
        let cycle = game.cycle() as f32;

        // Reverse a long way: still no car, and no inflated requirement.
        assert_eq!(
            game.travel(-5.0 * cycle),
            0,
            "reversing never earns a wheel"
        );

        // A single forward lap from wherever it ended up earns one car...
        assert_eq!(
            game.travel(cycle),
            1,
            "one lap forward from the low point earns a wheel"
        );

        // ...and a partial lap more does not earn another.
        assert_eq!(
            game.travel(0.5 * cycle),
            0,
            "a partial lap earns nothing further"
        );
    }

    #[test]
    fn earned_car_waits_until_the_seam_behind_the_engine_is_off_screen() {
        let mut game = Game::new(200, 40);

        // A resize part-way through a lap (or a reversal) leaves the earned
        // distance and `head_x` out of phase, so the wheel comes due while the
        // engine is out in the middle of the screen.
        game.head_x = 120.0;
        game.distance_traveled = game.cycle() as f32;
        game.award_wheels(game.cycle() as f32);
        assert_eq!(
            game.cars.len(),
            0,
            "a car must not pop into existence while the seam is visible"
        );

        // It arrives as soon as the engine is back at the left edge, tucked
        // off screen behind it — so the voice still waits for it to slide in.
        game.head_x = 0.0;
        game.award_wheels(game.cycle() as f32);
        assert_eq!(game.cars.len(), 1);
        assert!(!game.car_is_on_screen(0));
    }

    #[test]
    fn deferred_award_relocks_head_position_for_later_laps() {
        let mut game = Game::new(200, 40);

        game.head_x = 120.0;
        game.distance_traveled = game.cycle() as f32;
        game.award_wheels(game.cycle() as f32);
        game.head_x = 4.0;
        game.award_wheels(game.cycle() as f32);
        assert_eq!(game.cars.len(), 1);

        // From here on the anchor and `head_x` are back in step: one more lap
        // brings the head around to the same spot and the car lands at once.
        assert_eq!(game.travel(game.cycle() as f32), 1);
    }

    #[test]
    fn wind_rolls_tumbleweeds_while_the_train_is_stopped() {
        let mut game = Game::new(200, 40);

        game.tick_at(game.last_tick + Duration::from_millis(50));
        let rolled = game.tumbleweed_roll;
        game.tick_at(game.last_tick + Duration::from_millis(50));

        assert!(game.distance_traveled.abs() < f32::EPSILON);
        assert!(game.tumbleweed_roll > rolled);
    }

    #[test]
    fn debug_skip_lands_in_the_middle_of_the_next_biome() {
        let mut game = Game::new(200, 40);

        game.skip_to_next_biome();

        let expected = BIOME_TRANSITION_DISTANCE + BIOME_MIDDLE_DISTANCE;
        assert!((game.distance_traveled - expected).abs() < f32::EPSILON);
    }

    #[test]
    fn debug_skip_ignores_backward_biome_segments() {
        let mut game = Game::new(200, 40);
        game.distance_traveled = -BIOME_TRANSITION_DISTANCE * 2.0;

        game.skip_to_next_biome();

        let expected = BIOME_TRANSITION_DISTANCE + BIOME_MIDDLE_DISTANCE;
        assert!((game.distance_traveled - expected).abs() < f32::EPSILON);
    }

    #[test]
    fn pressing_debug_skip_twice_moves_on_to_the_following_biome() {
        let mut game = Game::new(200, 40);

        game.skip_to_next_biome();
        game.skip_to_next_biome();

        let expected = BIOME_TRANSITION_DISTANCE * 2.0 + BIOME_MIDDLE_DISTANCE;
        assert!((game.distance_traveled - expected).abs() < f32::EPSILON);
    }

    #[test]
    fn debug_skip_always_moves_forward_into_a_new_biome() {
        let mut game = Game::new(200, 40);
        let mut distance = 0.0;
        while distance < BIOME_TRANSITION_DISTANCE * 3.0 {
            game.distance_traveled = distance;

            game.skip_to_next_biome();

            let jump = game.distance_traveled - distance;
            let biome =
                (game.distance_traveled - BIOME_MIDDLE_DISTANCE) / BIOME_TRANSITION_DISTANCE;
            assert!(
                (BIOME_TRANSITION_DISTANCE * 0.5..=BIOME_TRANSITION_DISTANCE * 1.5).contains(&jump),
                "skip from {distance} jumped {jump}"
            );
            assert!((biome - biome.round()).abs() < 1e-4);
            distance += 7.0;
        }
    }
}
