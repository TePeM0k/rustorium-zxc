use std::{env, fs, io, path::PathBuf};

use winit::{event::MouseButton, keyboard::KeyCode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Button {
    Key(KeyCode),
    Mouse(MouseButton),
}

impl Button {
    fn normalized(self) -> Self {
        match self {
            Self::Key(KeyCode::ShiftRight) => Self::Key(KeyCode::ShiftLeft),
            _ => self,
        }
    }

    fn code(self) -> String {
        match self {
            Self::Key(key) => format!("{key:?}"),
            Self::Mouse(MouseButton::Other(index)) => format!("MouseOther{index}"),
            Self::Mouse(button) => format!("Mouse{button:?}"),
        }
    }

    pub fn name(self) -> String {
        match self {
            Self::Mouse(MouseButton::Left) => "ЛКМ".into(),
            Self::Mouse(MouseButton::Right) => "ПКМ".into(),
            Self::Mouse(MouseButton::Middle) => "СКМ".into(),
            Self::Mouse(MouseButton::Back) => "Мышь 4".into(),
            Self::Mouse(MouseButton::Forward) => "Мышь 5".into(),
            Self::Mouse(MouseButton::Other(index)) => format!("Мышь {index}"),
            Self::Key(key) => match key {
                KeyCode::ShiftLeft | KeyCode::ShiftRight => "Shift".into(),
                KeyCode::ControlLeft => "Левый Ctrl".into(),
                KeyCode::ControlRight => "Правый Ctrl".into(),
                KeyCode::AltLeft => "Левый Alt".into(),
                KeyCode::AltRight => "Правый Alt".into(),
                KeyCode::ArrowUp => "Стрелка вверх".into(),
                KeyCode::ArrowDown => "Стрелка вниз".into(),
                KeyCode::ArrowLeft => "Стрелка влево".into(),
                KeyCode::ArrowRight => "Стрелка вправо".into(),
                KeyCode::Space => "Пробел".into(),
                KeyCode::Slash => "/".into(),
                _ => {
                    let code = self.code();
                    if let Some(label) = code
                        .strip_prefix("Key")
                        .or_else(|| code.strip_prefix("Digit"))
                    {
                        label.to_owned()
                    } else {
                        code
                    }
                }
            },
        }
    }

    pub fn assignable(self) -> bool {
        match self {
            Self::Key(key) => KEYS.contains(&key),
            Self::Mouse(_) => true,
        }
    }

    fn parse(value: &str) -> Option<Self> {
        if let Some(rest) = value.strip_prefix("Mouse") {
            return Some(Self::Mouse(match rest {
                "Left" => MouseButton::Left,
                "Right" => MouseButton::Right,
                "Middle" => MouseButton::Middle,
                "Back" => MouseButton::Back,
                "Forward" => MouseButton::Forward,
                _ => MouseButton::Other(rest.strip_prefix("Other")?.parse().ok()?),
            }));
        }
        KEYS.iter()
            .copied()
            .map(Self::Key)
            .find(|key| key.code() == value)
    }
}

use Button::{Key, Mouse};
use KeyCode::*;

const KEYS: &[KeyCode] = &[
    KeyA,
    KeyB,
    KeyC,
    KeyD,
    KeyE,
    KeyF,
    KeyG,
    KeyH,
    KeyI,
    KeyJ,
    KeyK,
    KeyL,
    KeyM,
    KeyN,
    KeyO,
    KeyP,
    KeyQ,
    KeyR,
    KeyS,
    KeyT,
    KeyU,
    KeyV,
    KeyW,
    KeyX,
    KeyY,
    KeyZ,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Space,
    Tab,
    Enter,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    ShiftLeft,
    ShiftRight,
    ControlLeft,
    ControlRight,
    AltLeft,
    AltRight,
    Backquote,
    Backslash,
    BracketLeft,
    BracketRight,
    Comma,
    Equal,
    IntlBackslash,
    IntlRo,
    IntlYen,
    Minus,
    Period,
    Quote,
    Semicolon,
    Slash,
    Numpad0,
    Numpad1,
    Numpad2,
    Numpad3,
    Numpad4,
    Numpad5,
    Numpad6,
    Numpad7,
    Numpad8,
    Numpad9,
    NumpadAdd,
    NumpadSubtract,
    NumpadMultiply,
    NumpadDivide,
    NumpadDecimal,
    NumpadEnter,
];

macro_rules! actions {
    ($($action:ident: $label:literal => $default:expr),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Action { $($action),+ }

        impl Action {
            pub const ALL: [Self; [$(stringify!($action)),+].len()] = [$(Self::$action),+];

            pub fn label(self) -> &'static str {
                match self { $(Self::$action => $label),+ }
            }

            fn id(self) -> &'static str {
                match self { $(Self::$action => stringify!($action)),+ }
            }
        }

        impl Default for Bindings {
            fn default() -> Self {
                Self { buttons: [$($default),+] }
            }
        }
    };
}

actions! {
    Forward: "Вперёд" => Key(KeyW),
    Back: "Назад" => Key(KeyS),
    Left: "Влево" => Key(KeyA),
    Right: "Вправо" => Key(KeyD),
    Jump: "Прыжок" => Key(Space),
    Sprint: "Бег" => Key(ShiftLeft),
    Attack: "Удар / добыча" => Mouse(MouseButton::Left),
    Place: "Поставить блок" => Mouse(MouseButton::Right),
    Drop: "Выбросить предмет" => Key(KeyQ),
    Inventory: "Инвентарь" => Key(Tab),
    Chat: "Чат" => Key(KeyT),
    Perspective: "Сменить вид" => Key(F5),
    Zoom: "Плавный зум" => Key(KeyC),
    Spawn: "Вернуться на старт" => Key(KeyR),
    Debug: "Отладка" => Key(F3),
    Descend: "Спуск в полёте" => Key(ControlLeft),
    Slot1: "Слот 1" => Key(Digit1),
    Slot2: "Слот 2" => Key(Digit2),
    Slot3: "Слот 3" => Key(Digit3),
    Slot4: "Слот 4" => Key(Digit4),
    Slot5: "Слот 5" => Key(Digit5),
    Slot6: "Слот 6" => Key(Digit6),
    Slot7: "Слот 7" => Key(Digit7),
    Slot8: "Слот 8" => Key(Digit8),
    Slot9: "Слот 9" => Key(Digit9),
}

impl Action {
    pub fn hotbar_index(self) -> Option<usize> {
        (self as usize).checked_sub(Self::Slot1 as usize)
    }
}

#[derive(Clone)]
pub struct Bindings {
    buttons: [Button; Action::ALL.len()],
}

impl Bindings {
    pub fn button(&self, action: Action) -> Button {
        self.buttons[action as usize]
    }

    pub fn action(&self, button: Button) -> Option<Action> {
        self.buttons
            .iter()
            .position(|&key| key == button.normalized())
            .map(|index| Action::ALL[index])
    }

    pub fn assign(&mut self, action: Action, button: Button) {
        let button = button.normalized();
        if let Some(other) = self.action(button) {
            self.buttons.swap(action as usize, other as usize);
        } else {
            self.buttons[action as usize] = button;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slider {
    Master,
    Effects,
    Ambience,
    Sensitivity,
    FpsLimit,
    CloudDistance,
    CloudQuality,
    CloudAmount,
    ShadowQuality,
}

impl Slider {
    const ALL: [Self; 9] = [
        Self::Master,
        Self::Effects,
        Self::Ambience,
        Self::Sensitivity,
        Self::FpsLimit,
        Self::CloudDistance,
        Self::CloudQuality,
        Self::CloudAmount,
        Self::ShadowQuality,
    ];

    pub const SOUND: [Self; 3] = [Self::Master, Self::Effects, Self::Ambience];

    pub fn label(self) -> &'static str {
        match self {
            Self::Master => "Общая громкость",
            Self::Effects => "Звуковые эффекты",
            Self::Ambience => "Звуки окружения",
            Self::Sensitivity => "Чувствительность мыши",
            Self::FpsLimit => "Лимит FPS",
            Self::CloudDistance => "Дальность облаков",
            Self::CloudQuality => "Качество облаков",
            Self::CloudAmount => "Количество облаков",
            Self::ShadowQuality => "Качество теней",
        }
    }

    pub fn format_value(self, value: u16) -> String {
        match self {
            Self::FpsLimit if value == 0 => "Без ограничения".into(),
            Self::FpsLimit => format!("{value} FPS"),
            Self::CloudDistance => format!("{value} м"),
            Self::CloudQuality => match value {
                0 => "Низкое".into(),
                1 => "Среднее".into(),
                _ => "Высокое".into(),
            },
            Self::CloudAmount => format!("{value}%"),
            Self::ShadowQuality => match value {
                0 => "Выключены".into(),
                1 => "Низкое".into(),
                2 => "Среднее".into(),
                _ => "Высокое".into(),
            },
            _ => format!("{value}%"),
        }
    }

    fn range(self) -> (u16, u16) {
        match self {
            Self::Sensitivity => (20, 250),
            Self::FpsLimit => (0, 300),
            Self::CloudDistance => (60, 320),
            Self::CloudQuality => (0, 2),
            Self::ShadowQuality => (0, 3),
            _ => (0, 100),
        }
    }

    fn default_value(self) -> u16 {
        match self {
            Self::Master | Self::Effects | Self::Ambience | Self::Sensitivity => 100,
            Self::FpsLimit => 0,
            Self::CloudDistance => 220,
            Self::CloudQuality => 2,
            Self::CloudAmount => 50,
            Self::ShadowQuality => 2,
        }
    }

    pub fn compact(self) -> bool {
        matches!(
            self,
            Self::FpsLimit
                | Self::CloudDistance
                | Self::CloudQuality
                | Self::CloudAmount
                | Self::ShadowQuality
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowMode {
    Fullscreen,
    #[default]
    Windowed,
    Borderless,
}

impl WindowMode {
    pub const ALL: [Self; 3] = [Self::Fullscreen, Self::Windowed, Self::Borderless];

    pub fn label(self) -> &'static str {
        match self {
            Self::Fullscreen => "Полноэкранный",
            Self::Windowed => "Оконный",
            Self::Borderless => "Окно без рамки",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Fullscreen => "Fullscreen",
            Self::Windowed => "Windowed",
            Self::Borderless => "Borderless",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.id() == value)
    }
}

#[derive(Clone, Copy)]
pub struct Volume {
    pub effects: f32,
    pub ambience: f32,
}

pub struct Settings {
    values: [u16; Slider::ALL.len()],
    pub window_mode: WindowMode,
    pub vsync: bool,
    pub clouds: bool,
    pub player_shadows: bool,
    pub bindings: Bindings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            values: Slider::ALL.map(Slider::default_value),
            window_mode: WindowMode::default(),
            vsync: true,
            clouds: true,
            player_shadows: true,
            bindings: Bindings::default(),
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let Some(path) = path() else {
            return Self::default();
        };
        match fs::read_to_string(path) {
            Ok(contents) => Self::decode(&contents),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                eprintln!("Rustorium settings: {error}");
                Self::default()
            }
        }
    }

    pub fn save(&self) -> io::Result<()> {
        if let Some(path) = path() {
            fs::create_dir_all(path.parent().expect("settings directory"))?;
            let pending = path.with_extension(format!("{}.tmp", std::process::id()));
            fs::write(&pending, self.encode())?;
            fs::rename(pending, path)?;
        }
        Ok(())
    }

    fn encode(&self) -> String {
        let mut contents = String::new();
        for slider in Slider::ALL {
            contents.push_str(&format!("{slider:?}={}\n", self.value(slider)));
        }
        contents.push_str(&format!("WindowMode={}\n", self.window_mode.id()));
        contents.push_str(&format!("VSync={}\n", self.vsync));
        contents.push_str(&format!("Clouds={}\n", self.clouds));
        contents.push_str(&format!("PlayerShadows={}\n", self.player_shadows));
        for action in Action::ALL {
            let button = self.bindings.button(action);
            contents.push_str(&format!("{}={}\n", action.id(), button.code()));
        }
        contents
    }

    fn decode(contents: &str) -> Self {
        let mut settings = Self::default();
        for (id, value) in contents.lines().filter_map(|line| line.split_once('=')) {
            if let Some(slider) = Slider::ALL
                .into_iter()
                .find(|slider| format!("{slider:?}") == id)
            {
                if let Ok(value) = value.parse::<u16>() {
                    let (min, max) = slider.range();
                    settings.values[slider as usize] = value.clamp(min, max);
                }
            } else if id == "WindowMode" {
                if let Some(mode) = WindowMode::parse(value) {
                    settings.window_mode = mode;
                }
            } else if id == "VSync" {
                settings.vsync = value != "false";
            } else if id == "Clouds" {
                settings.clouds = value != "false";
            } else if id == "PlayerShadows" {
                settings.player_shadows = value != "false";
            } else if let Some(action) = Action::ALL.into_iter().find(|&action| action.id() == id)
                && let Some(button) = Button::parse(value)
            {
                settings.bindings.assign(action, button);
            }
        }
        settings
    }

    pub fn value(&self, slider: Slider) -> u16 {
        self.values[slider as usize]
    }

    pub fn fraction(&self, slider: Slider) -> f32 {
        let (min, max) = slider.range();
        (self.value(slider) - min) as f32 / (max - min) as f32
    }

    pub fn set_fraction(&mut self, slider: Slider, fraction: f32) {
        let (min, max) = slider.range();
        self.values[slider as usize] =
            min + (fraction.clamp(0.0, 1.0) * f32::from(max - min)).round() as u16;
    }

    pub fn volume(&self) -> Volume {
        let master = self.fraction(Slider::Master);
        Volume {
            effects: self.fraction(Slider::Effects) * master,
            ambience: self.fraction(Slider::Ambience) * master,
        }
    }

    pub fn sensitivity(&self) -> f32 {
        f32::from(self.value(Slider::Sensitivity)) * 0.01
    }

    pub fn fps_limit(&self) -> u16 {
        self.value(Slider::FpsLimit)
    }

    pub fn cloud_distance(&self) -> f32 {
        f32::from(self.value(Slider::CloudDistance))
    }

    pub fn cloud_amount(&self) -> f32 {
        self.fraction(Slider::CloudAmount)
    }

    pub fn cloud_quality(&self) -> f32 {
        f32::from(self.value(Slider::CloudQuality))
    }

    pub fn shadow_quality(&self) -> u16 {
        self.value(Slider::ShadowQuality)
    }
}

fn path() -> Option<PathBuf> {
    Some(data_dir()?.join("settings.cfg"))
}

pub fn data_dir() -> Option<PathBuf> {
    let root = if cfg!(windows) {
        PathBuf::from(env::var_os("LOCALAPPDATA")?).join("Rustorium")
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?
            .join("rustorium")
    };
    Some(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_keep_remapped_buttons_and_slider_values_on_reload() {
        let mut settings = Settings::default();
        settings.bindings.assign(Action::Attack, Key(KeyR));
        settings
            .bindings
            .assign(Action::Inventory, Mouse(MouseButton::Other(7)));
        settings.set_fraction(Slider::Master, 0.60);
        settings.set_fraction(Slider::Sensitivity, 0.65);
        settings.set_fraction(Slider::FpsLimit, 0.48);
        settings.set_fraction(Slider::CloudDistance, 0.5);
        settings.set_fraction(Slider::CloudQuality, 0.5);
        settings.set_fraction(Slider::CloudAmount, 0.75);
        settings.set_fraction(Slider::ShadowQuality, 2.0 / 3.0);
        settings.window_mode = WindowMode::Borderless;
        settings.vsync = false;
        settings.clouds = false;
        settings.player_shadows = false;

        let restored = Settings::decode(&settings.encode());
        assert_eq!(restored.bindings.button(Action::Zoom), Key(KeyC));
        assert_eq!(Action::Slot1.hotbar_index(), Some(0));
        assert_eq!(Action::Zoom.hotbar_index(), None);
        assert_eq!(restored.bindings.button(Action::Attack), Key(KeyR));
        assert_eq!(
            restored.bindings.button(Action::Spawn),
            Mouse(MouseButton::Left)
        );
        assert_eq!(
            restored.bindings.button(Action::Inventory),
            Mouse(MouseButton::Other(7))
        );
        assert_eq!(
            restored.bindings.action(Key(ShiftRight)),
            Some(Action::Sprint)
        );
        assert_eq!(restored.value(Slider::Master), 60);
        assert_eq!(
            restored.value(Slider::Sensitivity),
            settings.value(Slider::Sensitivity)
        );
        assert_eq!(restored.window_mode, WindowMode::Borderless);
        assert!(!restored.vsync);
        assert!(!restored.clouds);
        assert!(!restored.player_shadows);
        assert_eq!(restored.fps_limit(), 144);
        assert_eq!(
            restored.value(Slider::CloudDistance),
            settings.value(Slider::CloudDistance)
        );
        assert_eq!(restored.value(Slider::CloudQuality), 1);
        assert_eq!(restored.value(Slider::CloudAmount), 75);
        assert_eq!(restored.shadow_quality(), 2);
        assert_eq!(Slider::FpsLimit.format_value(0), "Без ограничения");
        assert_eq!(Slider::FpsLimit.format_value(144), "144 FPS");
        assert_eq!(Slider::CloudDistance.format_value(220), "220 м");
        assert_eq!(Slider::CloudQuality.format_value(0), "Низкое");
        assert_eq!(Slider::CloudQuality.format_value(1), "Среднее");
        assert_eq!(Slider::CloudQuality.format_value(2), "Высокое");
        assert_eq!(Slider::CloudAmount.format_value(50), "50%");
        assert_eq!(Slider::ShadowQuality.format_value(0), "Выключены");
        assert_eq!(Slider::ShadowQuality.format_value(1), "Низкое");
        assert_eq!(Slider::ShadowQuality.format_value(2), "Среднее");
        assert_eq!(Slider::ShadowQuality.format_value(3), "Высокое");
    }

    #[test]
    fn graphics_defaults_keep_windowed_output_with_vsync() {
        let settings = Settings::default();
        assert_eq!(settings.window_mode, WindowMode::Windowed);
        assert!(settings.vsync);
        assert!(settings.clouds);
        assert!(settings.player_shadows);
        assert_eq!(settings.fps_limit(), 0);
        assert_eq!(Slider::FpsLimit.range(), (0, 300));
        assert_eq!(Slider::CloudDistance.range(), (60, 320));
        assert_eq!(Slider::CloudQuality.range(), (0, 2));
        assert_eq!(Slider::CloudAmount.range(), (0, 100));
        assert_eq!(Slider::ShadowQuality.range(), (0, 3));
        let restored = Settings::decode("FpsLimit=144\n");
        assert!(restored.clouds);
        assert!(restored.player_shadows);
        assert_eq!(restored.value(Slider::CloudDistance), 220);
        assert_eq!(restored.value(Slider::CloudQuality), 2);
        assert_eq!(restored.value(Slider::CloudAmount), 50);
        assert_eq!(restored.shadow_quality(), 2);
        let clamped = Settings::decode(
            "CloudDistance=9999\nCloudQuality=999\nCloudAmount=9999\nShadowQuality=9999\n",
        );
        assert_eq!(clamped.value(Slider::CloudDistance), 320);
        assert_eq!(clamped.value(Slider::CloudQuality), 2);
        assert_eq!(clamped.value(Slider::CloudAmount), 100);
        assert_eq!(clamped.shadow_quality(), 3);
        assert!(!Settings::decode("PlayerShadows=false\n").player_shadows);
    }
}
