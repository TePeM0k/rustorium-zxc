use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    appearance::Appearance,
    inventory::SLOT_COUNT,
    scene::{SceneProgress, WorldSettings},
    settings,
};

#[derive(Clone, Deserialize, Serialize)]
pub struct CharacterProfile {
    pub name: String,
    pub appearance: Appearance,
}

impl CharacterProfile {
    pub const NAME_LIMIT: usize = 24;
}

#[derive(Deserialize, Serialize)]
pub struct WorldProgress {
    pub scene: SceneProgress,
    pub active_slot: usize,
}

#[derive(Clone)]
pub struct WorldEntry {
    directory: PathBuf,
    pub settings: WorldSettings,
}

impl WorldEntry {
    pub fn load_progress(&self) -> io::Result<Option<WorldProgress>> {
        let progress: Option<WorldProgress> = read_json(&self.directory.join("progress.json"))?;
        if progress
            .as_ref()
            .is_some_and(|save| save.active_slot >= SLOT_COUNT)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid selected slot",
            ));
        }
        Ok(progress)
    }

    pub fn save_progress(&self, progress: &WorldProgress) -> io::Result<()> {
        write_json(&self.directory.join("progress.json"), progress)
    }
}

pub struct Saves {
    directory: Option<PathBuf>,
}

impl Saves {
    pub fn open() -> Self {
        Self {
            directory: settings::data_dir(),
        }
    }

    fn directory(&self) -> io::Result<&Path> {
        self.directory
            .as_deref()
            .ok_or_else(|| io::Error::other("save directory unavailable"))
    }

    pub fn load_character(&self) -> io::Result<Option<CharacterProfile>> {
        let profile: Option<CharacterProfile> =
            read_json(&self.directory()?.join("character.json"))?;
        if profile.as_ref().is_some_and(|profile| {
            !valid_name(&profile.name, CharacterProfile::NAME_LIMIT)
                || !profile.appearance.is_valid()
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid character profile",
            ));
        }
        Ok(profile)
    }

    pub fn save_character(&self, profile: &CharacterProfile) -> io::Result<()> {
        write_json(&self.directory()?.join("character.json"), profile)
    }

    pub fn worlds(&self) -> io::Result<Vec<WorldEntry>> {
        let entries = match fs::read_dir(self.directory()?.join("worlds")) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut worlds = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                let directory = entry.path();
                match read_json::<WorldSettings>(&directory.join("world.json")) {
                    Ok(Some(settings)) if valid_name(&settings.name, WorldSettings::NAME_LIMIT) => {
                        worlds.push(WorldEntry {
                            directory,
                            settings,
                        });
                    }
                    Ok(None) => {} // New worlds appear after their settings are committed.
                    Ok(Some(_)) => {
                        eprintln!("Rustorium world {}: invalid name", directory.display())
                    }
                    Err(error) => eprintln!("Rustorium world {}: {error}", directory.display()),
                }
            }
        }
        worlds.sort_unstable_by(|a, b| b.directory.cmp(&a.directory));
        Ok(worlds)
    }

    pub fn create_world(&self, settings: WorldSettings) -> io::Result<WorldEntry> {
        let worlds = self.directory()?.join("worlds");
        fs::create_dir_all(&worlds)?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let pid = std::process::id();
        for attempt in 0.. {
            let directory = worlds.join(format!("{stamp:020}-{pid}-{attempt}"));
            match fs::create_dir(&directory) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
            if let Err(error) = write_json(&directory.join("world.json"), &settings) {
                let _ = fs::remove_dir(&directory);
                return Err(error);
            }
            return Ok(WorldEntry {
                directory,
                settings,
            });
        }
        unreachable!()
    }
}

fn valid_name(name: &str, limit: usize) -> bool {
    !name.trim().is_empty() && name.chars().count() <= limit && !name.chars().any(char::is_control)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match fs::read(path) {
        Ok(data) => Ok(Some(serde_json::from_slice(&data)?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let data = serde_json::to_vec(value)?;
    fs::create_dir_all(path.parent().expect("save directory"))?;
    let pending = path.with_extension(format!("{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = File::create(&pending)?;
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&pending, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&pending);
    }
    result
}

#[cfg(test)]
mod tests {
    use glam::{IVec3, ivec3};

    use super::*;
    use crate::{
        appearance::AppearancePart,
        item::Item,
        scene::{BlockControls, GameMode, Scene, Terrain},
        voxel::{Block, BlockHit},
    };

    #[test]
    fn profile_and_named_worlds_survive_reopening_the_save_directory() -> io::Result<()> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("rustorium-test-{}-{stamp}", std::process::id()));
        fs::create_dir(&root)?;
        let saves = Saves {
            directory: Some(root.clone()),
        };
        assert!(saves.load_character()?.is_none());
        let mut profile = CharacterProfile {
            name: "Саша".into(),
            appearance: Appearance::default(),
        };
        saves.save_character(&profile)?;
        profile.name = "Ирина".into();
        for part in AppearancePart::ALL {
            profile.appearance.cycle(part, 1);
        }
        saves.save_character(&profile)?;

        let flat = saves.create_world(WorldSettings {
            name: "Долина / 1".into(),
            terrain: Terrain::Flat,
            mode: GameMode::Creative,
            multiplayer: true,
        })?;
        let islands = saves.create_world(WorldSettings {
            name: flat.settings.name.clone(),
            terrain: Terrain::Islands,
            mode: GameMode::Survival,
            multiplayer: false,
        })?;
        assert_ne!(flat.directory, islands.directory);

        let mut scene = Scene::for_world(&flat.settings);
        assert!(scene.items.is_admin());
        let original_indices = scene.mesh().indices.len();
        scene.items.choose_creative(2, Item::Block(Block::Wood));
        let edit = scene.interact(
            Some(BlockHit {
                cell: ivec3(5, 12, 5),
                normal: IVec3::Y,
                block: Block::Grass,
                distance: 1.0,
            }),
            BlockControls {
                slot: 2,
                place_pressed: true,
                ..BlockControls::default()
            },
            0.01,
        );
        assert!(edit.changed);
        let edited_indices = scene.mesh().indices.len();
        assert!(edited_indices > original_indices);
        flat.save_progress(&WorldProgress {
            scene: scene.progress(),
            active_slot: 2,
        })?;

        let reopened = Saves {
            directory: Some(root.clone()),
        };
        let restored_profile = reopened.load_character()?.unwrap();
        assert_eq!(restored_profile.name, profile.name);
        assert!(restored_profile.appearance == profile.appearance);
        let worlds = reopened.worlds()?;
        assert_eq!(worlds.len(), 2);
        let restored = worlds
            .iter()
            .find(|entry| entry.directory == flat.directory)
            .unwrap();
        assert_eq!(restored.settings.name, flat.settings.name);
        assert!(
            restored.settings.mode == GameMode::Creative
                && restored.settings.terrain == Terrain::Flat
                && restored.settings.multiplayer
        );
        assert!(!worlds.iter().any(|entry| entry.settings.multiplayer && entry.settings.name != "Долина / 1"));
        let progress = restored.load_progress()?.unwrap();
        assert_eq!(progress.active_slot, 2);
        let mut scene = Scene::for_world(&restored.settings);
        scene.restore(progress.scene).unwrap();
        assert_eq!(scene.mesh().indices.len(), edited_indices);
        assert_eq!(
            scene.items.hotbar(2).unwrap().item,
            Item::Block(Block::Wood)
        );
        assert!(islands.load_progress()?.is_none());
        assert!(!Scene::for_world(&islands.settings).items.is_admin());

        fs::remove_file(flat.directory.join("progress.json"))?;
        for entry in [flat, islands] {
            fs::remove_file(entry.directory.join("world.json"))?;
            fs::remove_dir(entry.directory)?;
        }
        fs::remove_dir(root.join("worlds"))?;
        fs::remove_file(root.join("character.json"))?;
        fs::remove_dir(root)?;
        Ok(())
    }
}
