use std::io::Cursor;

use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink, Source};

use crate::{scene::PlayerEvent, settings::Volume, voxel::Block};

const WIND: &[u8] = include_bytes!("../assets/audio/wind.wav");
const HURT: &[u8] = include_bytes!("../assets/audio/hurt.wav");
const DEATH: &[u8] = include_bytes!("../assets/audio/death.wav");
const GRASS: [&[u8]; 2] = [
    include_bytes!("../assets/audio/step_grass_1.wav"),
    include_bytes!("../assets/audio/step_grass_2.wav"),
];
const GRAVEL: [&[u8]; 2] = [
    include_bytes!("../assets/audio/step_gravel_1.wav"),
    include_bytes!("../assets/audio/step_gravel_2.wav"),
];
const STONE: [&[u8]; 2] = [
    include_bytes!("../assets/audio/step_stone_1.wav"),
    include_bytes!("../assets/audio/step_stone_2.wav"),
];
const WOOD: [&[u8]; 2] = [
    include_bytes!("../assets/audio/step_wood_1.wav"),
    include_bytes!("../assets/audio/step_wood_2.wav"),
];
const STEP_PITCHES: [f32; 4] = [0.96, 1.03, 1.01, 0.98];

pub struct Audio {
    wind: Sink,
    death: Option<Sink>,
    output: OutputStream,
    next_step: usize,
    effects_gain: f32,
}

impl Audio {
    pub fn new(volume: Volume) -> anyhow::Result<Self> {
        let mut output = OutputStreamBuilder::open_default_stream()?;
        output.log_on_drop(false);
        let wind = Sink::connect_new(output.mixer());
        wind.pause();
        wind.set_volume(0.2 * volume.ambience);
        wind.append(wav(WIND).repeat_infinite());
        Ok(Self {
            wind,
            death: None,
            output,
            next_step: 0,
            effects_gain: volume.effects,
        })
    }

    pub fn set_playing(&self, playing: bool) {
        if playing {
            self.wind.play();
        } else {
            self.wind.pause();
        }
    }

    pub fn clear_death(&mut self) {
        self.death = None;
    }

    pub fn set_volume(&mut self, volume: Volume) {
        self.wind.set_volume(0.2 * volume.ambience);
        self.effects_gain = volume.effects;
        if let Some(death) = &self.death {
            death.set_volume(volume.effects);
        }
    }

    pub fn play(&mut self, event: PlayerEvent) {
        let mixer = self.output.mixer();
        match event {
            PlayerEvent::Footstep(step) => {
                let Some(variants) = material_sounds(step.surface) else {
                    return;
                };
                let index = self.next_step;
                self.next_step = (index + 1) % STEP_PITCHES.len();
                let pitch = STEP_PITCHES[index] + 0.06 * step.run;
                let gain = (0.52 + 0.25 * step.run) * self.effects_gain;
                mixer.add(
                    wav(variants[index % variants.len()])
                        .speed(pitch)
                        .amplify(gain),
                );
            }
            PlayerEvent::BlockImpact(block) => {
                if let Some(variants) = material_sounds(block) {
                    mixer.add(
                        wav(variants[0])
                            .speed(0.85)
                            .amplify(0.49 * self.effects_gain),
                    );
                }
            }
            PlayerEvent::Hurt(amount) => {
                let gain = 0.72 + 0.28 * (f32::from(amount) / 65.0).min(1.0);
                mixer.add(wav(HURT).amplify(gain * self.effects_gain));
            }
            PlayerEvent::Died => {
                let sink = Sink::connect_new(mixer);
                sink.set_volume(self.effects_gain);
                sink.append(wav(DEATH).amplify(0.88));
                self.death = Some(sink);
            }
        }
    }
}

fn material_sounds(block: Block) -> Option<[&'static [u8]; 2]> {
    Some(match block {
        Block::Grass | Block::Leaves => GRASS,
        Block::Dirt | Block::Gravel => GRAVEL,
        Block::Stone => STONE,
        Block::Wood => WOOD,
        Block::Air => return None,
    })
}

fn wav(bytes: &'static [u8]) -> Decoder<Cursor<&'static [u8]>> {
    Decoder::try_from(Cursor::new(bytes)).expect("built-in sound is a valid PCM WAV")
}
