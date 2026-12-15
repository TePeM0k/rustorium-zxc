use std::time::Instant;

use crate::{
    appearance::Appearance,
    net::DiscoveredWorld,
    save::{CharacterProfile, WorldEntry},
    scene::{GameMode, Terrain, WorldSettings},
    text_input::TextInput,
};

#[derive(Clone, Copy, Default)]
pub struct MainMenu {
    pub in_game: bool,
    pub selected: MenuAction,
}

impl MainMenu {
    pub fn select_next(&mut self, step: isize) {
        let actions = MenuAction::available(self.in_game);
        let selected = actions
            .iter()
            .position(|&action| action == self.selected)
            .unwrap_or(0);
        let index = (selected as isize + step).rem_euclid(actions.len() as isize);
        self.selected = actions[index as usize];
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum MenuAction {
    #[default]
    Play,
    Network,
    Settings,
    Credits,
    SaveAndExit,
    Exit,
}

impl MenuAction {
    pub fn available(in_game: bool) -> &'static [Self] {
        if in_game {
            &[Self::Play, Self::Settings, Self::Credits, Self::SaveAndExit]
        } else {
            // Network play is only reachable from the main menu.
            &[
                Self::Play,
                Self::Network,
                Self::Settings,
                Self::Credits,
                Self::Exit,
            ]
        }
    }

    pub fn label(self, in_game: bool) -> &'static str {
        match self {
            Self::Play if in_game => "Продолжить",
            Self::Play => "Играть",
            Self::Network => "Сетевая игра",
            Self::Settings => "Настройки",
            Self::Credits => "Разработчики",
            Self::SaveAndExit => "Сохранить и выйти",
            Self::Exit => "Выйти из игры",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Credits {
    pub menu: MainMenu,
    started: Instant,
}

impl Credits {
    pub const VIEW_HEIGHT: f32 = 292.0;
    // Vertical offset, text, and heading style.
    pub const LINES: [(f32, &str, bool); 11] = [
        (0.0, "Разработка", true),
        (30.0, "Команда Rustorium (wakaranaii.h, yakute)", false),
        (92.0, "Инструменты", true),
        (122.0, "Rust и Cargo", false),
        (148.0, "wgpu, WGSL, winit и softbuffer", false),
        (174.0, "glam, fontdue и Rodio", false),
        (236.0, "Спасибо, что играете!", true),
        (269.0, "За каждый прыжок между островами,", false),
        (293.0, "за первые постройки и за то, что", false),
        (317.0, "возвращаетесь исследовать этот мир.", false),
        (353.0, "Спасибо, что вы с нами!", false),
    ];

    pub fn open(menu: MainMenu) -> Self {
        Self {
            menu,
            started: Instant::now(),
        }
    }

    pub fn distance(self, now: Instant) -> f32 {
        now.saturating_duration_since(self.started).as_secs_f32() * 42.0
    }

    pub fn finished(self, now: Instant) -> bool {
        self.distance(now) >= Self::VIEW_HEIGHT + Self::LINES[Self::LINES.len() - 1].0
    }
}

pub struct CharacterCreator {
    pub appearance: Appearance,
    pub name: TextInput,
    pub yaw: f32,
    pub rotating: bool,
    pub editing: bool,
    pub error: Option<&'static str>,
}

impl Default for CharacterCreator {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            name: TextInput::new(CharacterProfile::NAME_LIMIT),
            yaw: -0.36,
            rotating: false,
            editing: false,
            error: None,
        }
    }
}

impl CharacterCreator {
    pub fn title(&self) -> &'static str {
        if self.editing {
            "Редактирование персонажа"
        } else {
            "Создание персонажа"
        }
    }

    pub fn can_save(&self) -> bool {
        self.name.preedit.is_empty() && !self.name.text().trim().is_empty()
    }
}

pub struct WorldMenu {
    pub character_name: String,
    pub worlds: Vec<WorldEntry>,
    pub page: usize,
    pub selected: Option<usize>,
    pub error: Option<&'static str>,
}

impl WorldMenu {
    pub const PAGE_SIZE: usize = 4;

    pub fn new(character_name: String, worlds: Vec<WorldEntry>) -> Self {
        Self {
            character_name,
            selected: (!worlds.is_empty()).then_some(0),
            worlds,
            page: 0,
            error: None,
        }
    }

    pub fn page_count(&self) -> usize {
        self.worlds.len().div_ceil(Self::PAGE_SIZE)
    }

    pub fn visible_worlds(&self) -> &[WorldEntry] {
        let first = self.page * Self::PAGE_SIZE;
        &self.worlds[first..(first + Self::PAGE_SIZE).min(self.worlds.len())]
    }

    pub fn page_in_direction(&self, step: isize) -> Option<usize> {
        self.page
            .checked_add_signed(step)
            .filter(|&page| page < self.page_count())
    }

    pub fn turn_page(&mut self, step: isize) {
        if let Some(page) = self.page_in_direction(step) {
            self.page = page;
            self.selected = Some(page * Self::PAGE_SIZE);
        }
    }

    pub fn select_next(&mut self, step: isize) {
        let count = self.worlds.len();
        let index = self.selected.unwrap_or(count);
        let next = (index as isize + step).rem_euclid((count + 1) as isize) as usize;
        self.selected = (next < count).then_some(next);
        if let Some(selected) = self.selected {
            self.page = selected / Self::PAGE_SIZE;
        }
    }
}

pub struct WorldCreator {
    pub name: TextInput,
    pub terrain: Terrain,
    pub mode: GameMode,
    pub multiplayer: bool,
    pub error: Option<&'static str>,
}

impl Default for WorldCreator {
    fn default() -> Self {
        Self {
            name: TextInput::new(WorldSettings::NAME_LIMIT),
            terrain: Terrain::default(),
            mode: GameMode::default(),
            multiplayer: false,
            error: None,
        }
    }
}

impl WorldCreator {
    pub fn can_create(&self) -> bool {
        !self.name.text().trim().is_empty() && self.name.preedit.is_empty()
    }

    pub fn settings(&self) -> Option<WorldSettings> {
        self.can_create().then(|| WorldSettings {
            name: self.name.text().trim().to_owned(),
            terrain: self.terrain,
            mode: self.mode,
            multiplayer: self.multiplayer,
        })
    }
}

/// The "Сетевая игра" screen: live multiplayer worlds discovered on the local network.
pub struct NetworkMenu {
    pub worlds: Vec<DiscoveredWorld>,
    pub page: usize,
    pub selected: Option<usize>,
    pub connecting: bool,
    pub error: Option<String>,
}

impl NetworkMenu {
    pub const PAGE_SIZE: usize = 4;

    pub fn new() -> Self {
        Self {
            worlds: Vec::new(),
            page: 0,
            selected: None,
            connecting: false,
            error: None,
        }
    }

    pub fn page_count(&self) -> usize {
        self.worlds.len().div_ceil(Self::PAGE_SIZE)
    }

    pub fn visible_worlds(&self) -> &[DiscoveredWorld] {
        let first = self.page.min(self.page_count().saturating_sub(1)) * Self::PAGE_SIZE;
        &self.worlds[first..(first + Self::PAGE_SIZE).min(self.worlds.len())]
    }

    pub fn page_in_direction(&self, step: isize) -> Option<usize> {
        self.page
            .checked_add_signed(step)
            .filter(|&page| page < self.page_count())
    }

    pub fn turn_page(&mut self, step: isize) {
        if let Some(page) = self.page_in_direction(step) {
            self.page = page;
            self.selected = Some(page * Self::PAGE_SIZE);
        }
    }

    pub fn select_next(&mut self, step: isize) {
        let count = self.worlds.len();
        if count == 0 {
            self.selected = None;
            return;
        }
        let index = self.selected.unwrap_or(if step > 0 { count - 1 } else { 0 });
        let next = (index as isize + step).rem_euclid(count as isize) as usize;
        self.selected = Some(next);
        self.page = next / Self::PAGE_SIZE;
    }

    /// Replaces the live list, keeping the selection on the same server when possible.
    pub fn set_worlds(&mut self, worlds: Vec<DiscoveredWorld>) -> bool {
        if self.worlds == worlds {
            return false;
        }
        let selected_addr = self
            .selected
            .and_then(|index| self.worlds.get(index))
            .map(|world| world.addr);
        self.worlds = worlds;
        self.selected = selected_addr
            .and_then(|addr| self.worlds.iter().position(|world| world.addr == addr))
            .or_else(|| (!self.worlds.is_empty()).then_some(0));
        let pages = self.page_count();
        if pages == 0 {
            self.page = 0;
        } else if self.page >= pages {
            self.page = pages - 1;
        }
        if let Some(selected) = self.selected {
            self.page = selected / Self::PAGE_SIZE;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_tab_exists_only_in_the_main_menu() {
        assert!(MenuAction::available(true).contains(&MenuAction::Play));
        assert!(!MenuAction::available(true).contains(&MenuAction::Network));
        assert!(MenuAction::available(false).contains(&MenuAction::Network));
        assert_eq!(MenuAction::Network.label(false), "Сетевая игра");
        assert_eq!(MenuAction::available(true).len(), 4);
        assert_eq!(MenuAction::available(false).len(), 5);
    }

    #[test]
    fn world_creator_stores_the_multiplayer_choice() {
        let mut creator = WorldCreator::default();
        creator.name.insert("Друзья");
        assert!(!creator.settings().unwrap().multiplayer);
        creator.multiplayer = true;
        assert!(creator.settings().unwrap().multiplayer);
    }
}
