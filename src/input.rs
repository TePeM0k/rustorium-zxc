use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use glam::{Vec2, vec2};
use winit::event::ElementState;

use crate::settings::{Action, Bindings, Button};

const DOUBLE_TAP_WINDOW: Duration = Duration::from_millis(320);

#[derive(Default)]
pub struct Input {
    held: HashSet<Button>,
    pressed: HashSet<Action>,
    mouse_delta: Vec2,
    last_jump_press: Option<Instant>,
}

impl Input {
    pub fn button(
        &mut self,
        button: Button,
        state: ElementState,
        action: Action,
        repeat: bool,
    ) -> bool {
        if state.is_pressed() {
            if self.held.insert(button) && !repeat {
                self.pressed.insert(action);
                return true;
            }
        } else {
            self.held.remove(&button);
        }
        false
    }

    pub fn set_button_state(&mut self, button: Button, state: ElementState) {
        if state.is_pressed() {
            self.held.insert(button);
        } else {
            self.held.remove(&button);
        }
    }

    pub fn jump_double_tap(&mut self, now: Instant) -> bool {
        if self
            .last_jump_press
            .take()
            .is_some_and(|previous| now.saturating_duration_since(previous) <= DOUBLE_TAP_WINDOW)
        {
            true
        } else {
            self.last_jump_press = Some(now);
            false
        }
    }

    pub fn held(&self, bindings: &Bindings, action: Action) -> bool {
        self.held
            .iter()
            .any(|&button| bindings.action(button) == Some(action))
    }

    pub fn held_button(&self, button: Button) -> bool {
        self.held.contains(&button)
    }

    pub fn take(&mut self, action: Action) -> bool {
        self.pressed.remove(&action)
    }

    pub fn mouse_motion(&mut self, (x, y): (f64, f64)) {
        self.mouse_delta += vec2(x as f32, y as f32);
    }

    pub fn movement(&self, bindings: &Bindings) -> Vec2 {
        let held = |action| f32::from(u8::from(self.held(bindings, action)));
        vec2(
            held(Action::Right) - held(Action::Left),
            held(Action::Forward) - held(Action::Back),
        )
        .clamp_length_max(1.0)
    }

    pub fn take_mouse_delta(&mut self) -> Vec2 {
        std::mem::take(&mut self.mouse_delta)
    }

    pub fn clear(&mut self) {
        self.held.clear();
        self.pressed.clear();
        self.mouse_delta = Vec2::ZERO;
        self.last_jump_press = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode;

    #[test]
    fn flight_requires_fresh_jump_presses_and_consumes_each_pair() {
        let mut input = Input::default();
        let space = Button::Key(KeyCode::Space);
        let now = Instant::now();
        let pressed = ElementState::Pressed;
        let released = ElementState::Released;

        assert!(input.button(space, pressed, Action::Jump, false));
        assert!(!input.jump_double_tap(now));
        assert!(!input.button(space, pressed, Action::Jump, true));
        assert!(!input.button(space, released, Action::Jump, false));
        assert!(input.button(space, pressed, Action::Jump, false));
        assert!(input.jump_double_tap(now + Duration::from_millis(120)));
        assert!(!input.jump_double_tap(now + Duration::from_millis(240)));
        assert!(!input.jump_double_tap(now + Duration::from_millis(600)));

        input.clear();
        assert!(!input.jump_double_tap(now + Duration::from_millis(720)));
    }
}
