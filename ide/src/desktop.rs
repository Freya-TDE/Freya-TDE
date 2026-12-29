//! The window arrangement (like Delphi's desktop): position, size and
//! visibility of every IDE window, saved per user and restored on start.
//!
//! Stored as TOML in the user's configuration directory:
//! Linux `$XDG_CONFIG_HOME/freya-tde/desktop.toml` (or `~/.config/…`),
//! macOS `~/Library/Application Support/freya-tde/…`, Windows `%APPDATA%\freya-tde\…`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::files::ScanOptions;

/// Where a window sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// Screen position; `None` = the system decides (e.g. under Wayland).
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: i32,
    pub height: i32,
    pub visible: bool,
}

impl Place {
    pub const fn at(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x: Some(x),
            y: Some(y),
            width,
            height,
            visible: true,
        }
    }
}

/// Names of the IDE windows.
pub mod window {
    pub const MAIN: &str = "main";
    pub const DESIGNER: &str = "designer";
    pub const INSPECTOR: &str = "inspector";
    pub const STRUCTURE: &str = "structure";
    pub const MESSAGES: &str = "messages";
    pub const CODE: &str = "code";
    pub const PROJECT: &str = "project";
    pub const GIT: &str = "git";
    pub const DEBUGGER: &str = "debugger";
    pub const SHORTCUTS: &str = "shortcuts";
    pub const DATABASE: &str = "database";
    pub const AI: &str = "ai";
    /// Project manager (since 20.11.2026 a window of its own, docked into
    /// [`PROJECT`] by default).
    pub const PROJECT_MANAGER: &str = "project_manager";
}

/// All window places.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Desktop {
    #[serde(default)]
    pub windows: BTreeMap<String, Place>,
    /// What the project window shows.
    #[serde(default)]
    pub files: ScanOptions,
    /// Tool windows docked as tabs into another one (`window → host`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub docked: BTreeMap<String, String>,
    /// The main screen (x, y, width, height) the standard places go on; not
    /// saved, set at start ([`Desktop::load_on`]).
    #[serde(skip)]
    pub screen: Option<Screen>,
}

/// A screen rectangle in desktop coordinates: x, y, width, height.
pub type Screen = (i32, i32, i32, i32);

/// Room for title bar and frame below a window's content.
const FRAME: i32 = 40;

/// `place` (relative to the top left of a screen) put on `screen`: shifted to
/// its origin and moved in – or made smaller – where it would stick out. The
/// standard places are laid out for a 1920×1080 main screen at (0, 0); under
/// Linux with several monitors (0, 0) is the top left of the whole desktop,
/// often a smaller monitor next to the main one – the windows went there and
/// partly off screen (found 08.12.2026, KDE with three monitors).
fn on_screen(place: Place, (sx, sy, sw, sh): Screen) -> Place {
    let (Some(x), Some(y)) = (place.x, place.y) else {
        return place;
    };
    // Der unsichtbare Schatten darf über den Rand ragen (Windows), der
    // sichtbare Rahmen nicht.
    let (dx, dy) = SHADOW;
    let width = place.width.min(sw);
    let (mut x, mut y) = (sx + x, sy + y);
    if x + width > sx + sw {
        x = (sx + sw - width).max(sx - dx);
    }
    let mut height = place.height;
    if y + height + FRAME > sy + sh {
        y = y.min((sy + sh - height - FRAME).max(sy - dy));
        height = height.min(sy + sh - y - FRAME).max(120);
    }
    Place {
        x: Some(x),
        y: Some(y),
        width,
        height,
        ..place
    }
}

/// A standard place given by where the visible frame of the window sits.
/// Windows: GTK draws the frame itself and the window position includes its
/// invisible shadow (14 px left, 12 px top) – without subtracting it the main
/// window would not sit flush in the top left corner.
fn visible_at(x: i32, y: i32, width: i32, height: i32) -> Place {
    let (dx, dy) = SHADOW;
    Place::at(x - dx, y - dy, width, height)
}

/// The invisible shadow GTK draws around a window (left, top): Windows only.
const SHADOW: (i32, i32) = if cfg!(windows) { (14, 12) } else { (0, 0) };

/// The configuration directory of Freya TDE for this user. A folder of the
/// old name (`freya-td`, before 02.11.2026) is taken over.
pub fn config_dir() -> Option<PathBuf> {
    let dir = config_base()?;
    let new = dir.join("freya-tde");
    let old = dir.join("freya-td");
    if !new.exists() && old.is_dir() {
        let _ = std::fs::rename(&old, &new);
    }
    Some(new)
}

fn config_base() -> Option<PathBuf> {
    let env = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_os = "windows") {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))
    }
}

impl Desktop {
    /// The arrangement on a first start: main window across the top, object
    /// inspector and structure left, designer in the middle, messages below,
    /// project right.
    ///
    /// Sizes are content sizes; title bar and menu bar come on top (under
    /// Windows the title bar alone is 39 px). The rows leave room for that, so
    /// nothing covers the palette of the main window and everything fits on a
    /// 1920×1080 screen with a task bar (arrangement chosen by the user on
    /// Windows 11, 05.12.2026). Positions are where the visible frame sits;
    /// see [`visible_at`].
    pub fn standard() -> Self {
        let windows = [
            (window::MAIN, visible_at(0, 0, 1423, 155)),
            (window::STRUCTURE, visible_at(0, 223, 280, 220)),
            (window::INSPECTOR, visible_at(0, 487, 280, 320)),
            (window::DESIGNER, visible_at(320, 287, 800, 400)),
            (window::MESSAGES, visible_at(282, 762, 1145, 243)),
            (window::CODE, visible_at(283, 222, 820, 400)),
            (window::PROJECT, visible_at(1123, 222, 300, 330)),
            (window::PROJECT_MANAGER, visible_at(1143, 242, 300, 330)),
            // Die Fenster, die erst auf Wunsch erscheinen, im freien Streifen
            // rechts neben allem (Hauptfenster bis x = 1423).
            // Erst auf Wunsch sichtbar (Fenster → Quellcodeverwaltung).
            (
                window::GIT,
                Place {
                    visible: false,
                    ..visible_at(1440, 0, 420, 720)
                },
            ),
            // Erscheint beim Debuggen (Start → Starten).
            (
                window::DEBUGGER,
                Place {
                    visible: false,
                    ..visible_at(1440, 0, 420, 700)
                },
            ),
            (
                window::SHORTCUTS,
                Place {
                    visible: false,
                    ..Place::at(300, 120, 720, 640)
                },
            ),
            // Fenster → Datenbank.
            (
                window::DATABASE,
                Place {
                    visible: false,
                    ..visible_at(1440, 0, 380, 600)
                },
            ),
            // Fenster → KI (oder per Einstellung beim Start).
            (
                window::AI,
                Place {
                    visible: false,
                    ..visible_at(1440, 0, 440, 720)
                },
            ),
        ];
        Self {
            windows: windows
                .into_iter()
                .map(|(n, p)| (n.to_owned(), p))
                .collect(),
            files: ScanOptions::default(),
            // Wie früher: Dateien und Projekt-Manager als Reiter eines Fensters.
            docked: BTreeMap::from([(
                window::PROJECT_MANAGER.to_owned(),
                window::PROJECT.to_owned(),
            )]),
            screen: None,
        }
    }

    /// The standard arrangement on `screen` (the main screen; `None` = as
    /// laid out, from the desktop's top left).
    pub fn standard_on(screen: Option<Screen>) -> Self {
        let mut desktop = Self::standard();
        if let Some(screen) = screen {
            for place in desktop.windows.values_mut() {
                *place = on_screen(*place, screen);
            }
        }
        desktop.screen = screen;
        desktop
    }

    /// Place of a window (standard place if none is stored). A stored place
    /// without a position – a window that was never shown is saved with its
    /// size only – takes the standard position; otherwise Windows put it
    /// anywhere, e.g. over the main window (debugger, found 05.12.2026).
    pub fn place(&self, name: &str) -> Place {
        let standard = Self::standard_on(self.screen)
            .windows
            .get(name)
            .copied()
            .unwrap_or(Place::at(100, 100, 600, 400));
        match self.windows.get(name).copied() {
            Some(place) if place.x.is_none() || place.y.is_none() => Place {
                x: standard.x,
                y: standard.y,
                ..place
            },
            Some(place) => place,
            None => standard,
        }
    }

    pub fn set(&mut self, name: &str, place: Place) {
        self.windows.insert(name.to_owned(), place);
    }

    fn path() -> Option<PathBuf> {
        config_dir().map(|d| d.join("desktop.toml"))
    }

    /// The saved arrangement, or the standard one on `screen` (the main
    /// screen, see [`Desktop::standard_on`]).
    pub fn load_on(screen: Option<Screen>) -> Self {
        let mut desktop = Self::load_saved().unwrap_or_else(|| Self::standard_on(screen));
        desktop.screen = screen;
        desktop
    }

    /// The saved arrangement, or the standard one.
    pub fn load() -> Self {
        Self::load_saved().unwrap_or_else(Self::standard)
    }

    fn load_saved() -> Option<Self> {
        Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| toml::from_str::<Self>(&text).ok())
            .map(|mut desktop| {
                // Ältere Anordnung ohne eigenen Projekt-Manager: wie bisher als
                // Reiter im Projektfenster.
                if !desktop.windows.contains_key(window::PROJECT_MANAGER)
                    && !desktop.docked.contains_key(window::PROJECT_MANAGER)
                {
                    desktop.docked.insert(
                        window::PROJECT_MANAGER.to_owned(),
                        window::PROJECT.to_owned(),
                    );
                }
                desktop
            })
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = Self::path() else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_places_go_on_the_main_screen() {
        // Hauptbildschirm rechts neben einem kleineren Monitor.
        let screen = (1280, 0, 2560, 1440);
        let desktop = Desktop::standard_on(Some(screen));
        let plain = Desktop::standard();
        for name in [window::MAIN, window::DESIGNER, window::INSPECTOR] {
            let (a, b) = (plain.place(name), desktop.place(name));
            assert_eq!(b.x, a.x.map(|x| x + 1280), "{name}");
            assert_eq!((b.y, b.width, b.height), (a.y, a.width, a.height), "{name}");
        }
        // Gespeichert wird der Bildschirm nicht.
        assert!(!toml::to_string(&desktop).unwrap().contains("screen"));

        // Ein kleiner Hauptbildschirm: alles bleibt drauf.
        let small = (0, 0, 1280, 720);
        let desktop = Desktop::standard_on(Some(small));
        for (name, place) in &desktop.windows {
            let (x, y) = (place.x.unwrap(), place.y.unwrap());
            assert!(x + place.width <= 1280, "{name}: {place:?}");
            assert!(
                y + place.height + FRAME <= 720 || place.height == 120,
                "{name}: {place:?}"
            );
            // Nur der unsichtbare Schatten darf über den Rand ragen.
            assert!(x >= -SHADOW.0 && y >= -SHADOW.1, "{name}: {place:?}");
        }
    }

    #[test]
    fn round_trip_and_defaults() {
        let mut desktop = Desktop::standard();
        desktop.set(window::DESIGNER, Place::at(1, 2, 3, 4));
        let text = toml::to_string_pretty(&desktop).unwrap();
        let back: Desktop = toml::from_str(&text).unwrap();
        assert_eq!(back, desktop);
        assert_eq!(back.place(window::DESIGNER), Place::at(1, 2, 3, 4));
        let main = Desktop::default().place(window::MAIN);
        assert_eq!((main.width, main.height), (1423, 155));
        // Visible frame in the top left corner (Windows: minus GTK's shadow).
        let corner = if cfg!(windows) { (-14, -12) } else { (0, 0) };
        assert_eq!((main.x, main.y), (Some(corner.0), Some(corner.1)));
    }

    #[test]
    fn stored_size_without_position_takes_the_standard_position() {
        let mut desktop = Desktop::default();
        desktop.set(
            window::DEBUGGER,
            Place {
                x: None,
                y: None,
                width: 420,
                height: 700,
                visible: false,
            },
        );
        let standard = Desktop::standard().place(window::DEBUGGER);
        let place = desktop.place(window::DEBUGGER);
        assert_eq!((place.x, place.y), (standard.x, standard.y));
        assert_eq!(
            (place.width, place.height, place.visible),
            (420, 700, false)
        );
    }
}
