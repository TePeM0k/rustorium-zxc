//! Small, time-based easing for the menu screens: panels fade and slide into
//! place, while button highlights settle instead of snapping.

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    time::Instant,
};

use glam::{Vec2, vec2};

use crate::hud::{Rect, Screen};

/// A freshly opened panel fades and slides into place over this many seconds.
const ENTER_SECONDS: f32 = 0.18;
/// How far (in unscaled panel units) a panel travels while opening.
const ENTER_SLIDE: f32 = 9.0;
/// Exponential rates that settle a highlight in roughly 100-180 milliseconds.
const HOVER_RATE: f32 = 26.0;
const SELECT_RATE: f32 = 16.0;
/// Values this close to their target snap, so an animation can finish.
const EPSILON: f32 = 0.002;
/// Longest frame time fed into the easing, so a hitch does not teleport a fade.
const MAX_STEP: f32 = 0.05;

/// The transform a panel should use on this frame.
#[derive(Clone, Copy)]
pub struct Enter {
    pub alpha: f32,
    pub offset: Vec2,
}

impl Enter {
    pub const VISIBLE: Self = Self {
        alpha: 1.0,
        offset: Vec2::ZERO,
    };
}

#[derive(Clone, Copy, Default)]
struct Widget {
    hover: f32,
    select: f32,
    seen: bool,
}

pub struct UiAnimation {
    screen: Option<u64>,
    entered: Instant,
    last: Instant,
    step: f32,
    widgets: HashMap<u64, Widget>,
    active: bool,
}

impl UiAnimation {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            screen: None,
            entered: now,
            last: now,
            step: 0.0,
            widgets: HashMap::new(),
            active: false,
        }
    }

    /// Starts a frame: measures elapsed time and notices screen changes.
    pub fn begin(&mut self, screen: Option<u64>, now: Instant) {
        self.step = now
            .saturating_duration_since(self.last)
            .as_secs_f32()
            .min(MAX_STEP);
        self.last = now;
        self.active = false;
        if screen != self.screen {
            self.screen = screen;
            self.entered = now;
            self.widgets.clear();
        }
    }

    /// Fade/slide values for the panel being drawn, based on how long its
    /// screen has been open.
    pub fn enter(&mut self, scale: f32, now: Instant) -> Enter {
        if self.screen.is_none() {
            return Enter::VISIBLE;
        }
        let elapsed = now.saturating_duration_since(self.entered).as_secs_f32();
        let t = (elapsed / ENTER_SECONDS).clamp(0.0, 1.0);
        if t >= 1.0 {
            return Enter::VISIBLE;
        }
        self.active = true;
        let eased = 1.0 - (1.0 - t).powi(3);
        Enter {
            alpha: eased,
            offset: vec2(0.0, (1.0 - eased) * ENTER_SLIDE * scale),
        }
    }

    /// Eased hover and selection weights for one clickable rect (0..=1).
    pub fn widget(&mut self, rect: Rect, hovered: bool, selected: bool) -> (f32, f32) {
        let widget = self.widgets.entry(rect_key(rect)).or_default();
        widget.seen = true;
        let hover = if hovered { 1.0 } else { 0.0 };
        let select = if selected { 1.0 } else { 0.0 };
        widget.hover = approach(widget.hover, hover, HOVER_RATE, self.step);
        widget.select = approach(widget.select, select, SELECT_RATE, self.step);
        if widget.hover != hover || widget.select != select {
            self.active = true;
        }
        (widget.hover, widget.select)
    }

    /// Drops state for widgets that were not drawn this frame.
    pub fn finish(&mut self) {
        self.widgets.retain(|_, widget| {
            let drawn = widget.seen;
            widget.seen = false;
            drawn
        });
    }

    /// Whether another frame is needed to finish the current animation.
    pub fn animating(&self) -> bool {
        self.active
    }
}

/// Identifies the animated screens. Settings pages share one key so switching
/// tabs does not replay the panel entrance.
pub fn screen_key(screen: &Screen) -> Option<u64> {
    Some(match screen {
        Screen::Menu(menu) => {
            if menu.in_game {
                2
            } else {
                1
            }
        }
        Screen::Credits(_) => 3,
        Screen::Creator(_) => 4,
        Screen::Worlds(_) => 5,
        Screen::Network(_) => 6,
        Screen::WorldCreator(_) => 7,
        Screen::Settings(_) => 8,
        Screen::Inventory(_) => 9,
        Screen::Chat { .. } => 10,
        Screen::Game => return None,
    })
}

fn approach(current: f32, target: f32, rate: f32, step: f32) -> f32 {
    let next = current + (target - current) * (1.0 - (-rate * step).exp());
    if (target - next).abs() < EPSILON {
        target
    } else {
        next
    }
}

/// A rect's position and size identify its widget for as long as the screen
/// stays open, so highlight state survives between frames.
fn rect_key(rect: Rect) -> u64 {
    let mut hasher = DefaultHasher::new();
    for value in [rect.origin.x, rect.origin.y, rect.size.x, rect.size.y] {
        value.to_bits().hash(&mut hasher);
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_new_panel_fades_in_and_settles() {
        let mut animation = UiAnimation::new();
        let start = Instant::now();
        animation.begin(Some(1), start);
        let opening = animation.enter(1.0, start);
        assert!(opening.alpha < 0.01);
        assert!(opening.offset.y > 0.0);
        assert!(animation.animating());

        let end = start + Duration::from_millis(220);
        animation.begin(Some(1), end);
        let done = animation.enter(1.0, end);
        assert_eq!(done.alpha, 1.0);
        assert_eq!(done.offset, Vec2::ZERO);
        assert!(!animation.animating());
    }

    #[test]
    fn highlights_ease_in_and_out() {
        let mut animation = UiAnimation::new();
        let mut now = Instant::now();
        let rect = Rect {
            origin: Vec2::ZERO,
            size: Vec2::splat(40.0),
        };

        animation.begin(Some(1), now);
        assert!(animation.widget(rect, true, false).0 < 0.01);
        for _ in 0..30 {
            now += Duration::from_millis(16);
            animation.begin(Some(1), now);
            animation.widget(rect, true, false);
        }
        assert_eq!(animation.widget(rect, true, false).0, 1.0);
        assert!(!animation.animating());

        now += Duration::from_millis(16);
        animation.begin(Some(1), now);
        let (hover, _) = animation.widget(rect, false, false);
        assert!(hover < 1.0 && hover > 0.0);
        assert!(animation.animating());
    }

    #[test]
    fn screen_change_restarts_the_entrance() {
        let mut animation = UiAnimation::new();
        let start = Instant::now();
        animation.begin(Some(1), start);
        animation.enter(1.0, start);

        let later = start + Duration::from_secs(1);
        animation.begin(Some(2), later);
        assert!(animation.enter(1.0, later).alpha < 0.01);
        assert!(animation.animating());
    }

    #[test]
    fn game_screens_do_not_animate() {
        assert_eq!(screen_key(&Screen::Game), None);
    }

    #[test]
    fn inventory_and_chat_animate() {
        assert_eq!(
            screen_key(&Screen::Chat { resume_play: false }),
            Some(10)
        );
        assert_eq!(
            screen_key(&Screen::Inventory(crate::hud::Inventory::open(false))),
            Some(9)
        );
    }
}
