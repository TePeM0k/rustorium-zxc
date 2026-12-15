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
}

impl Slider {
    const ALL: [Self; 4] = [
        Self::Master,
        Self::Effects,
        Self::Ambience,
        Self::Sensitivity,
    ];

    pub const SOUND: [Self; 3] = [Self::Master, Self::Effects, Self::Ambience];

    pub fn label(self) -> &'static str {
        match self {
            Self::Master => "Общая громкость",
            Self::Effects => "Звуковые эффекты",
            Self::Ambience => "Звуки окружения",
            Self::Sensitivity => "Чувствительность мыши",
        }
    }

    fn range(self) -> (u16, u16) {
        match self {
            Self::Sensitivity => (20, 250),
            _ => (0, 100),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Volume {
    pub effects: f32,
    pub ambience: f32,
}

pub struct Settings {
    values: [u16; Slider::ALL.len()],
    pub bindings: Bindings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            values: [100; Slider::ALL.len()],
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
    }
}
