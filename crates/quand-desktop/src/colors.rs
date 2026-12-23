//! Colors with a meaning. Everything else comes from the component theme.

use gpui_kit::component::ActiveTheme;
use gpui_kit::{App, Hsla, rgb};

/// Assets are colored by class: a rotation strategy can hold a dozen of them,
/// more than can be told apart by hue. Names are always written next to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Stocks,
    Bonds,
    Commodities,
    Cash,
}

impl Class {
    pub const ALL: [Class; 4] = [Class::Stocks, Class::Bonds, Class::Commodities, Class::Cash];

    pub fn of(symbol: &str) -> Self {
        match symbol {
            "BND" | "IEF" | "TLT" | "LQD" | "TIP" | "SHY" => Class::Bonds,
            "DBC" | "PDBC" | "GLD" => Class::Commodities,
            "BIL" => Class::Cash,
            _ => Class::Stocks,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Class::Stocks => "주식",
            Class::Bonds => "채권",
            Class::Commodities => "금·원자재",
            Class::Cash => "현금·초단기채",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub background: Hsla,
    pub ink: Hsla,
    pub muted: Hsla,
    pub grid: Hsla,
    pub benchmark: Hsla,
    pub up: Hsla,
    pub down: Hsla,
    pub overlays: [Hsla; 2],
    /// The one line or row picked out of many.
    pub accent: Hsla,
    /// From bad to good. The low end is closest to the background.
    ramp: [Hsla; 7],
    classes: [Hsla; 4],
}

impl Palette {
    pub fn of(cx: &App) -> Self {
        let theme = cx.theme();
        let pick = |light: u32, dark: u32| Hsla::from(rgb(if theme.is_dark() { dark } else { light }));
        Palette {
            background: theme.background,
            ink: theme.foreground,
            muted: theme.muted_foreground,
            grid: pick(0xe7e7e7, 0x303030),
            benchmark: pick(0x9a9a9a, 0x7a7a7a),
            // Korean convention: red rises, blue falls.
            up: pick(0xdc3c3d, 0xf04452),
            down: pick(0x257de0, 0x3182f6),
            overlays: [pick(0xf47230, 0xe76624), pick(0x00b894, 0x00a888)],
            accent: pick(0x257de0, 0x338ced),
            ramp: [
                pick(0xcce3fd, 0x0e3d7e),
                pick(0x9dc8f7, 0x1757ac),
                pick(0x6aabf1, 0x2370cd),
                pick(0x338ced, 0x338ced),
                pick(0x2370cd, 0x6aabf1),
                pick(0x1757ac, 0x9dc8f7),
                pick(0x0e3d7e, 0xcce3fd),
            ],
            // Checked for color blindness against both backgrounds.
            classes: [
                pick(0x257de0, 0x338ced),
                pick(0xf47230, 0xe76624),
                pick(0x00b894, 0x00a888),
                pick(0xc2c2c2, 0x474747),
            ],
        }
    }

    /// `t` from 0 (worst) to 1 (best).
    pub fn ramp(&self, t: f64) -> Hsla {
        self.ramp[((t * 7.0) as usize).min(6)]
    }

    pub fn class(&self, class: Class) -> Hsla {
        self.classes[class as usize]
    }
}
