use glam::{Vec2, vec2};
use winit::{dpi::PhysicalSize, event::MouseScrollDelta};

use crate::{
    appearance::AppearancePart,
    chat::Chat,
    inventory::{SLOT_COUNT, Slot},
    item::Item,
    menu::{CharacterCreator, Credits, MainMenu, MenuAction, NetworkMenu, WorldCreator, WorldMenu},
    scene::{GameMode, Terrain},
    settings::{Action, Slider, WindowMode},
};

pub const EQUIPMENT_ROWS: usize = 4;

const HOTBAR_SLOT: f32 = 44.0;
const HOTBAR_STEP: f32 = HOTBAR_SLOT + 4.0;
const HOTBAR_WIDTH: f32 = (SLOT_COUNT - 1) as f32 * HOTBAR_STEP + HOTBAR_SLOT + 10.0;
const HOTBAR_HEIGHT: f32 = HOTBAR_SLOT + 10.0;
const VITALS_HEIGHT: f32 = 36.0;
const SCROLL_PIXELS_PER_SLOT: f64 = 40.0;
const INVENTORY_WIDTH: f32 = 656.0;
const INVENTORY_HEIGHT: f32 = 404.0;
const INVENTORY_HOTBAR_SLOT: f32 = 60.0;
const INVENTORY_HOTBAR_STEP: f32 = INVENTORY_HOTBAR_SLOT + 10.0;
const INVENTORY_HOTBAR_PADDING: f32 = 9.0;
const INVENTORY_HOTBAR_HEIGHT: f32 = INVENTORY_HOTBAR_SLOT + 2.0 * INVENTORY_HOTBAR_PADDING;
const INVENTORY_HOTBAR_GAP: f32 = 12.0;
const INVENTORY_HOTBAR_LEFT: f32 = (INVENTORY_WIDTH
    - ((SLOT_COUNT - 1) as f32 * INVENTORY_HOTBAR_STEP + INVENTORY_HOTBAR_SLOT))
    * 0.5;
const CATALOG_WIDTH: f32 = 300.0;
const CATALOG_COLUMNS: usize = 2;
const CATALOG_SLOT_WIDTH: f32 = 130.0;
const CATALOG_SLOT_STEP: f32 = 140.0;
const INVENTORY_SIDE_GAP: f32 = 12.0;
const DEATH_WIDTH: f32 = 360.0;
const DEATH_HEIGHT: f32 = 212.0;
const MAIN_MENU_SIZE: Vec2 = Vec2::new(386.0, 384.0);
const CREDITS_SIZE: Vec2 = Vec2::new(530.0, 444.0);
const CREATOR_SIZE: Vec2 = Vec2::new(650.0, 488.0);
const WORLDS_SIZE: Vec2 = Vec2::new(600.0, 424.0);
const NETWORK_SIZE: Vec2 = Vec2::new(600.0, 424.0);
const WORLD_CREATOR_SIZE: Vec2 = Vec2::new(502.0, 426.0);
const SETTINGS_SIZE: Vec2 = Vec2::new(666.0, 496.0);

#[derive(Default)]
pub struct Hud {
    pub active_slot: usize,
    pub cursor: Option<Vec2>,
    pub screen: Screen,
    pub chat: Chat,
    pub save_failed: bool,
    scroll_remainder: f64,
}

impl Hud {
    pub fn inventory(&self) -> Option<&Inventory> {
        match &self.screen {
            Screen::Inventory(inventory) => Some(inventory),
            _ => None,
        }
    }

    pub fn inventory_mut(&mut self) -> Option<&mut Inventory> {
        match &mut self.screen {
            Screen::Inventory(inventory) => Some(inventory),
            _ => None,
        }
    }

    pub fn select_hotbar_slot(&mut self, index: usize) {
        self.active_slot = index;
        self.scroll_remainder = 0.0;
    }

    pub fn scroll_hotbar(&mut self, delta: MouseScrollDelta, scale_factor: f64) -> bool {
        self.scroll_remainder += match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y),
            MouseScrollDelta::PixelDelta(position) => {
                position.to_logical::<f64>(scale_factor).y / SCROLL_PIXELS_PER_SLOT
            }
        };
        let steps = self.scroll_remainder.trunc();
        self.scroll_remainder -= steps;
        let index = (self.active_slot as f64 - steps).rem_euclid(SLOT_COUNT as f64) as usize;
        let changed = index != self.active_slot;
        self.active_slot = index;
        changed
    }
}

pub enum Screen {
    Game,
    Inventory(Inventory),
    Chat { resume_play: bool },
    Menu(MainMenu),
    Credits(Credits),
    Creator(CharacterCreator),
    Worlds(WorldMenu),
    Network(NetworkMenu),
    WorldCreator(WorldCreator),
    Settings(SettingsMenu),
}

impl Default for Screen {
    fn default() -> Self {
        Self::Menu(MainMenu::default())
    }
}

impl Screen {
    pub fn in_game(&self) -> bool {
        match self {
            Self::Menu(menu) => menu.in_game,
            Self::Credits(credits) => credits.menu.in_game,
            Self::Settings(settings) => settings.menu.in_game,
            Self::Creator(_) | Self::Worlds(_) | Self::Network(_) | Self::WorldCreator(_) => false,
            _ => true,
        }
    }

    pub fn accepts_text(&self) -> bool {
        matches!(
            self,
            Self::Chat { .. } | Self::Creator(_) | Self::WorldCreator(_)
        )
    }

    pub fn shows_menu_background(&self) -> bool {
        match self {
            Self::Menu(menu) => !menu.in_game,
            Self::Credits(credits) => !credits.menu.in_game,
            Self::Settings(settings) => !settings.menu.in_game,
            Self::Creator(_) | Self::Worlds(_) | Self::Network(_) => true,
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct SettingsMenu {
    pub menu: MainMenu,
    pub page: SettingsPage,
    pub binding: Option<Action>,
    pub slider: Option<Slider>,
    pub invalid_key: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsPage {
    #[default]
    Sound,
    Mouse,
    Keys,
    Graphics,
}

impl SettingsPage {
    pub const ALL: [Self; 4] = [Self::Sound, Self::Mouse, Self::Keys, Self::Graphics];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sound => "Звук",
            Self::Mouse => "Мышь",
            Self::Keys => "Клавиши",
            Self::Graphics => "Графика",
        }
    }

    pub fn sliders(self) -> &'static [Slider] {
        match self {
            Self::Sound => &Slider::SOUND,
            Self::Mouse => &[Slider::Sensitivity],
            Self::Keys => &[],
            Self::Graphics => &[
                Slider::FpsLimit,
                Slider::CloudDistance,
                Slider::CloudQuality,
                Slider::CloudAmount,
                Slider::ShadowQuality,
            ],
        }
    }
}

pub enum InventoryDrag {
    Preview,
    Slot(Slot),
}

pub struct Inventory {
    pub resume_play: bool,
    pub yaw: f32,
    pub drag: Option<InventoryDrag>,
}

impl Inventory {
    pub fn open(resume_play: bool) -> Self {
        Self {
            resume_play,
            yaw: -0.36,
            drag: None,
        }
    }
}

#[derive(Clone, Copy)]
pub enum DeathAction {
    Respawn,
    Exit,
}

#[derive(Clone, Copy)]
pub struct Rect {
    pub origin: Vec2,
    pub size: Vec2,
}

impl Rect {
    fn part(self, x: f32, y: f32, width: f32, height: f32, scale: f32) -> Self {
        Self {
            origin: self.origin + vec2(x, y) * scale,
            size: vec2(width, height) * scale,
        }
    }

    pub fn inset(self, inset: f32) -> Self {
        Self {
            origin: self.origin + inset,
            size: self.size - 2.0 * inset,
        }
    }

    pub fn center(self) -> Vec2 {
        self.origin + self.size * 0.5
    }

    pub fn contains(self, point: Vec2) -> bool {
        point.cmpge(self.origin).all() && point.cmplt(self.origin + self.size).all()
    }
}

pub struct HudLayout {
    pub screen: Vec2,
    pub hotbar: Rect,
    pub hotbar_scale: f32,
    pub vitals: Rect,
    pub menu: Rect,
    pub menu_scale: f32,
    pub inventory_hotbar: Rect,
    pub catalog: Rect,
    pub death: Rect,
    pub death_scale: f32,
    pub main_menu: (Rect, f32),
    pub credits: Rect,
    pub credits_scale: f32,
    pub creator: Rect,
    pub creator_scale: f32,
    pub worlds: Rect,
    pub worlds_scale: f32,
    pub network: Rect,
    pub network_scale: f32,
    pub world_creator: Rect,
    pub world_creator_scale: f32,
    pub settings: Rect,
    pub settings_scale: f32,
    pub chat_input: Rect,
    pub chat_scale: f32,
}

impl HudLayout {
    pub fn new(size: PhysicalSize<u32>, scale_factor: f64, admin: bool) -> Self {
        let screen = vec2(size.width as f32, size.height as f32);
        let hotbar_scale = (scale_factor as f32)
            .min(screen.x / (HOTBAR_WIDTH + 48.0))
            .min(screen.y / 164.0);
        let hotbar = Rect {
            origin: vec2(
                24.0 * hotbar_scale,
                screen.y - (HOTBAR_HEIGHT + 22.0) * hotbar_scale,
            ),
            size: vec2(HOTBAR_WIDTH, HOTBAR_HEIGHT) * hotbar_scale,
        };

        let vitals = Rect {
            origin: hotbar.origin - vec2(0.0, VITALS_HEIGHT + 6.0) * hotbar_scale,
            size: vec2(HOTBAR_WIDTH, VITALS_HEIGHT) * hotbar_scale,
        };

        let above_vitals = if admin {
            hotbar.origin.y
        } else {
            vitals.origin.y
        } - 8.0 * hotbar_scale;
        let right_extent = INVENTORY_WIDTH * 0.5
            + INVENTORY_SIDE_GAP
            + if admin {
                CATALOG_WIDTH
            } else {
                INVENTORY_HOTBAR_SLOT
            };
        let bottom_extent = INVENTORY_HEIGHT * 0.5 + INVENTORY_HOTBAR_GAP + INVENTORY_HOTBAR_HEIGHT;
        let menu_scale = (scale_factor as f32)
            .min(screen.x * 0.5 / (right_extent + 18.0))
            .min(screen.y * 0.5 / (bottom_extent + 16.0));
        let menu_size = vec2(INVENTORY_WIDTH, INVENTORY_HEIGHT) * menu_scale;
        let menu = Rect {
            origin: (screen - menu_size) * 0.5,
            size: menu_size,
        };
        let inventory_hotbar = Rect {
            origin: menu.origin + vec2(0.0, INVENTORY_HEIGHT + INVENTORY_HOTBAR_GAP) * menu_scale,
            size: vec2(INVENTORY_WIDTH, INVENTORY_HOTBAR_HEIGHT) * menu_scale,
        };
        let catalog = Rect {
            origin: menu.origin + vec2(INVENTORY_WIDTH + INVENTORY_SIDE_GAP, 0.0) * menu_scale,
            size: vec2(CATALOG_WIDTH, INVENTORY_HEIGHT) * menu_scale,
        };

        let death_scale = (scale_factor as f32)
            .min(screen.x / (DEATH_WIDTH + 40.0))
            .min(screen.y / (DEATH_HEIGHT + 40.0));
        let death_size = vec2(DEATH_WIDTH, DEATH_HEIGHT) * death_scale;
        let death = Rect {
            origin: (screen - death_size) * 0.5,
            size: death_size,
        };
        let centered = |size: Vec2| {
            let scale = (scale_factor as f32)
                .min(screen.x / (size.x + 34.0))
                .min(screen.y / (size.y + 30.0));
            let size = size * scale;
            (
                Rect {
                    origin: (screen - size) * 0.5,
                    size,
                },
                scale,
            )
        };
        let main_menu = centered(MAIN_MENU_SIZE);
        let (credits, credits_scale) = centered(CREDITS_SIZE);
        let (creator, creator_scale) = centered(CREATOR_SIZE);
        let (worlds, worlds_scale) = centered(WORLDS_SIZE);
        let (network, network_scale) = centered(NETWORK_SIZE);
        let (world_creator, world_creator_scale) = centered(WORLD_CREATOR_SIZE);
        let (settings, settings_scale) = centered(SETTINGS_SIZE);
        let chat_scale = (scale_factor as f32)
            .min(screen.y / 410.0)
            .min(screen.x / 408.0);
        let chat_input = Rect {
            origin: vec2(hotbar.origin.x, above_vitals - 35.0 * chat_scale),
            size: vec2(
                (screen.x - 48.0 * hotbar_scale).min(550.0 * chat_scale),
                28.0 * chat_scale,
            ),
        };

        Self {
            screen,
            hotbar,
            hotbar_scale,
            vitals,
            menu,
            menu_scale,
            inventory_hotbar,
            catalog,
            death,
            death_scale,
            main_menu,
            credits,
            credits_scale,
            creator,
            creator_scale,
            worlds,
            worlds_scale,
            network,
            network_scale,
            world_creator,
            world_creator_scale,
            settings,
            settings_scale,
            chat_input,
            chat_scale,
        }
    }

    pub fn death_button(&self, action: DeathAction) -> Rect {
        let top = match action {
            DeathAction::Respawn => 89.0,
            DeathAction::Exit => 142.0,
        };
        Rect {
            origin: self.death.origin + vec2(52.0, top) * self.death_scale,
            size: vec2(DEATH_WIDTH - 104.0, 42.0) * self.death_scale,
        }
    }

    pub fn death_action_at(&self, point: Vec2) -> Option<DeathAction> {
        [DeathAction::Respawn, DeathAction::Exit]
            .into_iter()
            .find(|&action| self.death_button(action).contains(point))
    }

    pub fn menu_rect(&self, x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            origin: self.menu_point(x, y),
            size: vec2(width, height) * self.menu_scale,
        }
    }

    pub fn menu_point(&self, x: f32, y: f32) -> Vec2 {
        self.menu.origin + vec2(x, y) * self.menu_scale
    }

    pub fn preview(&self) -> Rect {
        self.menu_rect(166.0, 113.0, 188.0, 230.0)
    }

    pub fn equipment_slot(&self, column: usize, row: usize) -> Rect {
        self.menu_rect(
            26.0 + column as f32 * 60.0,
            113.0 + row as f32 * 60.0,
            50.0,
            50.0,
        )
    }

    pub fn item_slot(&self, slot: Slot) -> Rect {
        match slot {
            Slot::Backpack(index) => {
                let column = (index % 3) as f32;
                let row = (index / 3) as f32;
                self.menu_rect(400.0 + column * 80.0, 113.0 + row * 80.0, 70.0, 70.0)
            }
            Slot::Hotbar(index) => self.inventory_hotbar_slot(
                INVENTORY_HOTBAR_LEFT + index as f32 * INVENTORY_HOTBAR_STEP,
            ),
        }
    }

    fn inventory_hotbar_slot(&self, x: f32) -> Rect {
        self.inventory_hotbar.part(
            x,
            INVENTORY_HOTBAR_PADDING,
            INVENTORY_HOTBAR_SLOT,
            INVENTORY_HOTBAR_SLOT,
            self.menu_scale,
        )
    }

    pub fn trash_slot(&self) -> Rect {
        self.inventory_hotbar_slot(INVENTORY_WIDTH + INVENTORY_SIDE_GAP)
    }

    pub fn item_slot_at(&self, point: Vec2) -> Option<Slot> {
        Slot::all().find(|&slot| self.item_slot(slot).contains(point))
    }

    pub fn catalog_slot(&self, index: usize) -> Rect {
        let column = index % CATALOG_COLUMNS;
        let row = index / CATALOG_COLUMNS;
        Rect {
            origin: self.catalog.origin
                + vec2(
                    15.0 + CATALOG_SLOT_STEP * column as f32,
                    65.0 + 47.0 * row as f32,
                ) * self.menu_scale,
            size: vec2(CATALOG_SLOT_WIDTH, 40.0) * self.menu_scale,
        }
    }

    pub fn catalog_item_at(&self, point: Vec2) -> Option<Item> {
        Item::ALL
            .into_iter()
            .enumerate()
            .find_map(|(index, item)| self.catalog_slot(index).contains(point).then_some(item))
    }

    pub fn main_menu_button(&self, index: usize) -> Rect {
        let (panel, scale) = self.main_menu;
        panel.part(
            44.0,
            96.0 + 53.0 * index as f32,
            MAIN_MENU_SIZE.x - 88.0,
            43.0,
            scale,
        )
    }

    pub fn main_action_at(&self, point: Vec2, in_game: bool) -> Option<MenuAction> {
        MenuAction::available(in_game)
            .iter()
            .enumerate()
            .find_map(|(index, &action)| {
                self.main_menu_button(index)
                    .contains(point)
                    .then_some(action)
            })
    }

    /// The pause menu keeps the main-menu panel width but drops the row reserved for the
    /// main-menu-only "Сетевая игра" button.
    pub fn main_menu_panel(&self, in_game: bool) -> (Rect, f32) {
        let (mut panel, scale) = self.main_menu;
        if in_game {
            panel.size.y -= 53.0 * scale;
        }
        (panel, scale)
    }

    pub fn credits_area(&self) -> Rect {
        self.credits.part(
            28.0,
            78.0,
            CREDITS_SIZE.x - 56.0,
            Credits::VIEW_HEIGHT,
            self.credits_scale,
        )
    }

    pub fn credits_back(&self) -> Rect {
        self.credits
            .part(28.0, 389.0, 104.0, 34.0, self.credits_scale)
    }

    pub fn creator_preview(&self) -> Rect {
        self.creator
            .part(24.0, 94.0, 224.0, 304.0, self.creator_scale)
    }

    pub fn creator_option(&self, part: AppearancePart) -> Rect {
        self.creator.part(
            403.0,
            96.0 + part as usize as f32 * 46.0,
            223.0,
            35.0,
            self.creator_scale,
        )
    }

    pub fn creator_arrow(&self, part: AppearancePart, step: isize) -> Rect {
        self.creator_option(part).part(
            if step < 0 { 0.0 } else { 188.0 },
            0.0,
            35.0,
            35.0,
            self.creator_scale,
        )
    }

    pub fn creator_option_at(&self, point: Vec2) -> Option<(AppearancePart, isize)> {
        AppearancePart::ALL.into_iter().find_map(|part| {
            [-1, 1]
                .into_iter()
                .find(|&step| self.creator_arrow(part, step).contains(point))
                .map(|step| (part, step))
        })
    }

    pub fn creator_name(&self) -> Rect {
        self.creator
            .part(280.0, 359.0, 346.0, 39.0, self.creator_scale)
    }

    pub fn creator_back(&self) -> Rect {
        self.creator
            .part(24.0, 429.0, 104.0, 38.0, self.creator_scale)
    }

    pub fn creator_save(&self) -> Rect {
        self.creator
            .part(444.0, 429.0, 182.0, 38.0, self.creator_scale)
    }

    pub fn worlds_row(&self, row: usize) -> Rect {
        self.worlds.part(
            24.0,
            99.0 + 52.0 * row as f32,
            552.0,
            44.0,
            self.worlds_scale,
        )
    }

    pub fn world_row_at(&self, point: Vec2, menu: &WorldMenu) -> Option<usize> {
        (0..menu.visible_worlds().len())
            .find(|&row| self.worlds_row(row).contains(point))
            .map(|row| menu.page * WorldMenu::PAGE_SIZE + row)
    }

    pub fn worlds_page_button(&self, step: isize) -> Rect {
        let x = if step < 0 { 218.0 } else { 350.0 };
        self.worlds.part(x, 308.0, 32.0, 28.0, self.worlds_scale)
    }

    pub fn worlds_character(&self) -> Rect {
        self.worlds
            .part(444.0, 29.0, 132.0, 33.0, self.worlds_scale)
    }

    pub fn worlds_back(&self) -> Rect {
        self.worlds
            .part(24.0, 370.0, 104.0, 36.0, self.worlds_scale)
    }

    pub fn worlds_new(&self) -> Rect {
        self.worlds
            .part(414.0, 370.0, 162.0, 36.0, self.worlds_scale)
    }

    pub fn network_row(&self, row: usize) -> Rect {
        self.network.part(
            24.0,
            99.0 + 52.0 * row as f32,
            552.0,
            44.0,
            self.network_scale,
        )
    }

    pub fn network_row_at(&self, point: Vec2, menu: &NetworkMenu) -> Option<usize> {
        (0..menu.visible_worlds().len())
            .find(|&row| self.network_row(row).contains(point))
            .map(|row| menu.page * NetworkMenu::PAGE_SIZE + row)
    }

    pub fn network_page_button(&self, step: isize) -> Rect {
        let x = if step < 0 { 218.0 } else { 350.0 };
        self.network.part(x, 308.0, 32.0, 28.0, self.network_scale)
    }

    pub fn network_back(&self) -> Rect {
        self.network
            .part(24.0, 370.0, 104.0, 36.0, self.network_scale)
    }

    pub fn world_creator_name(&self) -> Rect {
        self.world_creator
            .part(24.0, 106.0, 454.0, 37.0, self.world_creator_scale)
    }

    pub fn world_creator_terrain(&self, terrain: Terrain) -> Rect {
        self.world_creator.part(
            24.0 + 232.0 * terrain as usize as f32,
            181.0,
            222.0,
            36.0,
            self.world_creator_scale,
        )
    }

    pub fn world_creator_mode(&self, mode: GameMode) -> Rect {
        self.world_creator.part(
            24.0 + 232.0 * mode as usize as f32,
            249.0,
            222.0,
            36.0,
            self.world_creator_scale,
        )
    }

    pub fn world_creator_multiplayer(&self, enabled: bool) -> Rect {
        self.world_creator.part(
            24.0 + 232.0 * enabled as usize as f32,
            317.0,
            222.0,
            36.0,
            self.world_creator_scale,
        )
    }

    pub fn world_creator_back(&self) -> Rect {
        self.world_creator
            .part(24.0, 374.0, 104.0, 37.0, self.world_creator_scale)
    }

    pub fn world_creator_create(&self) -> Rect {
        self.world_creator
            .part(320.0, 374.0, 158.0, 37.0, self.world_creator_scale)
    }

    pub fn settings_rect(&self, x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            origin: self.settings.origin + vec2(x, y) * self.settings_scale,
            size: vec2(width, height) * self.settings_scale,
        }
    }

    pub fn settings_tab(&self, page: SettingsPage) -> Rect {
        self.settings_rect(24.0 + page as usize as f32 * 154.0, 68.0, 148.0, 35.0)
    }

    pub fn settings_back(&self) -> Rect {
        self.settings_rect(24.0, 448.0, 98.0, 30.0)
    }

    pub fn settings_window_mode(&self, mode: WindowMode) -> Rect {
        self.settings_rect(28.0 + mode as usize as f32 * 204.0, 130.0, 196.0, 34.0)
    }

    pub fn settings_vsync(&self) -> Rect {
        self.settings_rect(28.0, 172.0, 196.0, 34.0)
    }

    pub fn settings_clouds(&self) -> Rect {
        self.settings_rect(232.0, 172.0, 196.0, 34.0)
    }

    pub fn settings_player_shadows(&self) -> Rect {
        self.settings_rect(436.0, 172.0, 196.0, 34.0)
    }

    pub fn slider_row(&self, slider: Slider) -> Rect {
        if slider.compact() {
            let index = SettingsPage::Graphics
                .sliders()
                .iter()
                .position(|&entry| entry == slider)
                .unwrap_or(0) as f32;
            return self.settings_rect(28.0, 212.0 + 44.0 * index, 610.0, 44.0);
        }
        let index = match slider {
            Slider::Master | Slider::Sensitivity => 0.0,
            Slider::Effects => 1.0,
            Slider::Ambience => 2.0,
            _ => 0.0,
        };
        self.settings_rect(28.0, 129.0 + 78.0 * index, 610.0, 64.0)
    }

    pub fn slider_track(&self, slider: Slider) -> Rect {
        let row = self.slider_row(slider);
        let top = if slider.compact() { 30.0 } else { 44.0 };
        Rect {
            origin: row.origin + vec2(18.0, top) * self.settings_scale,
            size: vec2(574.0, 6.0) * self.settings_scale,
        }
    }

    pub fn key_row(&self, action: Action) -> Rect {
        let row = action as usize % 13;
        let column = action as usize / 13;
        self.settings_rect(
            24.0 + column as f32 * 315.0,
            115.0 + row as f32 * 24.0,
            303.0,
            22.0,
        )
    }

    pub fn settings_target_at(&self, point: Vec2, page: SettingsPage) -> bool {
        self.settings_back().contains(point)
            || SettingsPage::ALL
                .into_iter()
                .any(|tab| self.settings_tab(tab).contains(point))
            || page
                .sliders()
                .iter()
                .any(|&slider| self.slider_row(slider).contains(point))
            || page == SettingsPage::Keys
                && Action::ALL
                    .into_iter()
                    .any(|action| self.key_row(action).contains(point))
            || page == SettingsPage::Graphics
                && (self.settings_vsync().contains(point)
                    || self.settings_clouds().contains(point)
                    || self.settings_player_shadows().contains(point)
                    || WindowMode::ALL
                        .into_iter()
                        .any(|mode| self.settings_window_mode(mode).contains(point)))
    }

    pub fn hotbar_slot(&self, index: usize) -> Rect {
        Rect {
            origin: self.hotbar.origin
                + vec2(5.0 + index as f32 * HOTBAR_STEP, 5.0) * self.hotbar_scale,
            size: Vec2::splat(HOTBAR_SLOT * self.hotbar_scale),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_stays_centered_and_accessible_with_the_catalog() {
        for (width, height, scale) in [(480, 320, 1.0), (1120, 700, 1.0), (853, 537, 1.5)] {
            for admin in [false, true] {
                let layout = HudLayout::new(PhysicalSize::new(width, height), scale, admin);
                let center = layout.screen * 0.5;
                assert!(layout.menu.center().abs_diff_eq(center, 0.001));
                assert!((layout.inventory_hotbar.center().x - center.x).abs() < 0.001);

                for rect in [layout.menu, layout.inventory_hotbar, layout.trash_slot()]
                    .into_iter()
                    .chain(admin.then_some(layout.catalog))
                {
                    assert!(rect.origin.cmpge(Vec2::ZERO).all());
                    assert!((rect.origin + rect.size).cmple(layout.screen).all());
                }
                if admin {
                    for index in 0..Item::ALL.len() {
                        let slot = layout.catalog_slot(index);
                        assert!(slot.origin.cmpge(layout.catalog.origin).all());
                        assert!(
                            (slot.origin + slot.size)
                                .cmple(layout.catalog.origin + layout.catalog.size)
                                .all()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn pause_menu_panel_has_no_spare_button_row() {
        let layout = HudLayout::new(PhysicalSize::new(1120, 700), 1.0, false);
        let (main_panel, _) = layout.main_menu;
        let (pause_panel, _) = layout.main_menu_panel(true);
        let last = layout.main_menu_button(3);
        let bottom_margin =
            pause_panel.origin.y + pause_panel.size.y - (last.origin.y + last.size.y);
        assert!(pause_panel.size.y < main_panel.size.y);
        assert!((bottom_margin - 33.0).abs() < 0.01);
    }

    #[test]
    fn graphics_controls_stay_inside_the_settings_panel() {
        let layout = HudLayout::new(PhysicalSize::new(1120, 700), 1.0, false);
        let panel = layout.settings;
        let inside = |rect: Rect| {
            rect.origin.cmpge(panel.origin).all()
                && (rect.origin + rect.size)
                    .cmple(panel.origin + panel.size)
                    .all()
        };
        let tabs = SettingsPage::ALL.map(|page| layout.settings_tab(page));
        assert!(tabs.into_iter().all(inside));
        assert!(
            tabs.windows(2)
                .all(|pair| pair[0].origin.x + pair[0].size.x < pair[1].origin.x)
        );
        for mode in WindowMode::ALL {
            assert!(inside(layout.settings_window_mode(mode)));
        }
        assert!(inside(layout.settings_vsync()));
        assert!(inside(layout.settings_clouds()));
        assert!(inside(layout.settings_player_shadows()));
        assert!(
            layout.settings_vsync().origin.x + layout.settings_vsync().size.x
                < layout.settings_clouds().origin.x
        );
        assert!(
            layout.settings_clouds().origin.x + layout.settings_clouds().size.x
                < layout.settings_player_shadows().origin.x
        );
        let footer = layout.settings.origin.y + 433.0 * layout.settings_scale;
        let mut previous_bottom = 0.0;
        for &slider in SettingsPage::Graphics.sliders() {
            let row = layout.slider_row(slider);
            assert!(inside(row));
            assert!(row.origin.y >= previous_bottom - 0.001);
            assert!(row.origin.y + row.size.y <= footer);
            previous_bottom = row.origin.y + row.size.y;
        }
        assert!(inside(layout.slider_track(Slider::ShadowQuality)));
    }
}
