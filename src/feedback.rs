use std::time::{Duration, Instant};

use crate::{audio::Audio, scene::PlayerEvent, settings::Volume};

const HURT_FADE: Duration = Duration::from_millis(650);
const DEATH_FADE: Duration = Duration::from_millis(950);

pub struct ScreenEffects {
    pub hurt: f32,
    pub death: f32,
}

pub struct Feedback {
    hurt: Option<(Instant, f32)>,
    death: Option<Instant>,
    audio: Option<Audio>,
}

impl Feedback {
    pub fn new(volume: Volume) -> Self {
        let audio = match Audio::new(volume) {
            Ok(audio) => Some(audio),
            Err(error) => {
                eprintln!("Rustorium audio: {error:#}");
                None
            }
        };
        Self {
            hurt: None,
            death: None,
            audio,
        }
    }

    pub fn react(&mut self, event: PlayerEvent, now: Instant) {
        match event {
            PlayerEvent::Footstep(_) | PlayerEvent::BlockImpact(_) => {}
            PlayerEvent::Hurt(amount) => {
                let severity = (f32::from(amount) / 65.0).min(1.0);
                self.hurt = Some((now, 0.58 + 0.42 * severity));
            }
            PlayerEvent::Died => {
                self.hurt = Some((now, 1.0));
                self.death = Some(now);
            }
        }
        if let Some(audio) = &mut self.audio {
            audio.play(event);
        }
    }

    pub fn set_playing(&self, playing: bool) {
        if let Some(audio) = &self.audio {
            audio.set_playing(playing);
        }
    }

    pub fn set_volume(&mut self, volume: Volume) {
        if let Some(audio) = &mut self.audio {
            audio.set_volume(volume);
        }
    }

    pub fn clear_death_sound(&mut self) {
        if let Some(audio) = &mut self.audio {
            audio.clear_death();
        }
    }

    pub fn reset(&mut self) {
        self.hurt = None;
        self.death = None;
        self.clear_death_sound();
    }

    pub fn is_animating(&self, last_frame: Instant) -> bool {
        self.hurt
            .is_some_and(|(start, _)| last_frame - start < HURT_FADE)
            || self
                .death
                .is_some_and(|start| last_frame - start < DEATH_FADE)
    }

    pub fn effects(&self, now: Instant) -> ScreenEffects {
        ScreenEffects {
            hurt: self.hurt.map_or(0.0, |(start, strength)| {
                strength * (1.0 - progress(now - start, HURT_FADE)).powi(2)
            }),
            death: self
                .death
                .map_or(0.0, |start| progress(now - start, DEATH_FADE)),
        }
    }
}

fn progress(elapsed: Duration, length: Duration) -> f32 {
    (elapsed.as_secs_f32() / length.as_secs_f32()).min(1.0)
}
