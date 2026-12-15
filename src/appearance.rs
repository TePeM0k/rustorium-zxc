use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct Appearance {
    choices: [usize; AppearancePart::ALL.len()],
}

#[derive(Clone, Copy)]
pub enum AppearancePart {
    Hair,
    Trousers,
    Shoes,
    Shirt,
    Skin,
}

#[derive(Clone, Copy)]
pub enum Hairstyle {
    Fringe,
    Spiky,
    Bob,
    Shaved,
}

const HAIRSTYLES: [(&str, Hairstyle); 4] = [
    ("С чёлкой", Hairstyle::Fringe),
    ("Ёжик", Hairstyle::Spiky),
    ("Каре", Hairstyle::Bob),
    ("Бритая", Hairstyle::Shaved),
];

// Trousers and shirts pair a color with a shorter cut. Shoe options specify height.
const TROUSERS: [(&str, (u32, bool)); 4] = [
    ("Кожаные", (0x674937, false)),
    ("Джинсы", (0x355472, false)),
    ("Карго", (0x606544, false)),
    ("Шорты", (0x85593f, true)),
];
const SHOES: [(&str, (u32, f32)); 4] = [
    ("Походные", (0x442f25, 0.118)),
    ("Кеды", (0xdad2b8, 0.083)),
    ("Ботинки", (0x36383c, 0.155)),
    ("Мокасины", (0x875435, 0.070)),
];
const SHIRTS: [(&str, (u32, bool)); 4] = [
    ("Походная", (0x966847, false)),
    ("Синяя", (0x395b85, true)),
    ("Зелёная", (0x44705a, true)),
    ("Бордовая", (0x8d414f, true)),
];
const SKIN_TONES: [(&str, u32); 5] = [
    ("Тёплая", 0xdaa47e),
    ("Светлая", 0xefc2a1),
    ("Золотистая", 0xc88c5d),
    ("Смуглая", 0xa66d49),
    ("Тёмная", 0x714736),
];

impl AppearancePart {
    pub const ALL: [Self; 5] = [
        Self::Hair,
        Self::Trousers,
        Self::Shoes,
        Self::Shirt,
        Self::Skin,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hair => "Стрижка",
            Self::Trousers => "Штаны",
            Self::Shoes => "Обувь",
            Self::Shirt => "Футболка",
            Self::Skin => "Цвет кожи",
        }
    }

    fn option_count(self) -> usize {
        match self {
            Self::Hair => HAIRSTYLES.len(),
            Self::Trousers => TROUSERS.len(),
            Self::Shoes => SHOES.len(),
            Self::Shirt => SHIRTS.len(),
            Self::Skin => SKIN_TONES.len(),
        }
    }
}

impl Appearance {
    pub fn is_valid(self) -> bool {
        AppearancePart::ALL
            .into_iter()
            .all(|part| self.choices[part as usize] < part.option_count())
    }

    pub fn cycle(&mut self, part: AppearancePart, step: isize) {
        let choice = &mut self.choices[part as usize];
        *choice = (*choice as isize + step).rem_euclid(part.option_count() as isize) as usize;
    }

    pub fn option_label(self, part: AppearancePart) -> &'static str {
        let index = self.choices[part as usize];
        match part {
            AppearancePart::Hair => HAIRSTYLES[index].0,
            AppearancePart::Trousers => TROUSERS[index].0,
            AppearancePart::Shoes => SHOES[index].0,
            AppearancePart::Shirt => SHIRTS[index].0,
            AppearancePart::Skin => SKIN_TONES[index].0,
        }
    }

    pub fn hair(self) -> Hairstyle {
        HAIRSTYLES[self.choices[AppearancePart::Hair as usize]].1
    }

    pub fn trousers(self) -> (u32, bool) {
        TROUSERS[self.choices[AppearancePart::Trousers as usize]].1
    }

    pub fn shoes(self) -> (u32, f32) {
        SHOES[self.choices[AppearancePart::Shoes as usize]].1
    }

    pub fn shirt(self) -> (u32, bool) {
        SHIRTS[self.choices[AppearancePart::Shirt as usize]].1
    }

    pub fn skin(self) -> u32 {
        SKIN_TONES[self.choices[AppearancePart::Skin as usize]].1
    }
}
