//! Maximizing the main window as an arrangement of all windows, which
//! windows may be maximized at all, and snapping designer and code editor
//! between the main window and the messages (logic in [`crate::arrange`]).
//!
//! *Hauptfenster maximieren = alle Fenster anordnen; Maximieren der übrigen
//! Fenster; Designer und Code-Editor einrasten.*

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rncl::prelude::*;
use ruf::{Rect, Timer};

use super::Ide;
use crate::arrange::{self, Screen};
use crate::desktop::window;

/// Terminal lines the messages window shows when it is arranged.
const MESSAGE_LINES: i32 = 7;

pub struct State {
    /// Frames of all windows before the main window was "maximized".
    saved: RefCell<Option<Vec<(&'static str, Rect)>>>,
    /// Checks whether designer and code editor changed screens.
    timer: Timer,
    /// Last maximizable state of designer and code editor.
    maximizable: RefCell<HashMap<&'static str, bool>>,
}

impl State {
    pub fn new() -> Self {
        Self {
            saved: RefCell::new(None),
            timer: Timer::new(),
            maximizable: RefCell::new(HashMap::new()),
        }
    }
}

/// Windows that are never maximized (all tool windows and the messages).
const NOT_MAXIMIZABLE: [&str; 10] = [
    window::STRUCTURE,
    window::INSPECTOR,
    window::MESSAGES,
    window::PROJECT,
    window::PROJECT_MANAGER,
    window::GIT,
    window::DEBUGGER,
    window::DATABASE,
    window::AI,
    window::SHORTCUTS,
];

pub fn connect(ide: &Rc<Ide>) {
    for (name, win) in ide.windows() {
        if NOT_MAXIMIZABLE.contains(&name) {
            win.set_maximizable(false);
        }
    }
    let weak = Rc::downgrade(ide);
    ide.main.window.on_maximize_requested(move || {
        if let Some(ide) = weak.upgrade() {
            ide.toggle_main_maximized();
        }
        true
    });
    let weak = Rc::downgrade(ide);
    ide.arranging.timer.on_timeout(move || {
        if let Some(ide) = weak.upgrade() {
            ide.update_center_maximizable();
        }
    });
    ide.arranging.timer.start(1000);
}

impl Ide {
    /// The windows on the main window's screen, as [`arrange`] needs them.
    fn screen(&self) -> Option<Screen> {
        let main = self.main.window.frame()?;
        let work = self.main.window.work_area()?;
        let mut screen = Screen {
            work,
            main,
            center: Vec::new(),
            messages: None,
            messages_height: 0,
            tools: Vec::new(),
        };
        for (name, win) in self.windows() {
            if name == window::MAIN || name == window::SHORTCUTS || !win.widget().is_visible() {
                continue;
            }
            let (Some(frame), Some(area)) = (win.frame(), win.work_area()) else {
                continue;
            };
            if area != work {
                continue;
            }
            match name {
                window::DESIGNER | window::CODE => screen.center.push((name.to_owned(), frame)),
                window::MESSAGES => {
                    // Rahmen (Titelleiste) plus der Inhalt für die Terminalzeilen.
                    let content = self.panel.window.size().height;
                    screen.messages_height =
                        frame.height - content + self.panel.content_height_for_rows(MESSAGE_LINES);
                    screen.messages = Some(frame);
                }
                _ => screen.tools.push((name.to_owned(), frame)),
            }
        }
        Some(screen)
    }

    fn apply_places(&self, places: &arrange::Places) {
        for (name, frame) in places {
            if let Some((_, win)) = self.windows().into_iter().find(|(n, _)| n == name) {
                win.set_frame(*frame);
            }
        }
    }

    /// Maximize button of the main window: full width with all windows
    /// arranged around it, or (second click) everything back where it was.
    pub fn toggle_main_maximized(&self) {
        // Windows: GTK lässt ein Fenster samt unsichtbarem Schattenrand nicht
        // breiter als den Bildschirm werden – über die volle Breite also ohne
        // Schatten. Er wirkt erst nach dem nächsten Zeichnen, daher kurz warten.
        let weak = self.me.clone();
        if let Some(saved) = self.arranging.saved.take() {
            self.main.window.set_shadow(true);
            ruf::Timer::single_shot(80, move || {
                let Some(ide) = weak.upgrade() else {
                    return;
                };
                for (name, frame) in saved {
                    if let Some((_, win)) = ide.windows().into_iter().find(|(n, _)| *n == name) {
                        win.set_frame(frame);
                    }
                }
            });
            return;
        }
        let Some(screen) = self.screen() else {
            return;
        };
        let places = arrange::maximize_main(&screen);
        if std::env::var_os("FREYA_TDE_DEBUG_WINDOWS").is_some() {
            eprintln!("freya-tde: Anordnung von {screen:?}\nfreya-tde: nach {places:?}");
        }
        let saved = self
            .windows()
            .into_iter()
            .filter(|(name, _)| places.iter().any(|(n, _)| n == name))
            .filter_map(|(name, win)| Some((name, win.frame()?)))
            .collect();
        *self.arranging.saved.borrow_mut() = Some(saved);
        self.main.window.set_shadow(false);
        ruf::Timer::single_shot(80, move || {
            if let Some(ide) = weak.upgrade() {
                ide.apply_places(&places);
            }
        });
    }

    /// Designer and code editor between the main window and the messages
    /// (start, standard arrangement) – if they are on the main window's
    /// screen.
    pub fn snap_center(&self) {
        if let Some(screen) = self.screen()
            && !screen.center.is_empty()
        {
            self.apply_places(&arrange::snap(&screen));
        }
        self.update_center_maximizable();
    }

    /// Designer and code editor may be maximized only on a screen of their
    /// own (on the main window's screen their place is the arrangement).
    fn update_center_maximizable(&self) {
        let Some(main_area) = self.main.window.work_area() else {
            return;
        };
        for (name, win) in [
            (window::DESIGNER, &self.designer.window),
            (window::CODE, &self.code.window),
        ] {
            let Some(area) = win.work_area() else {
                continue;
            };
            let maximizable = area != main_area;
            let changed = self.arranging.maximizable.borrow().get(name) != Some(&maximizable);
            if changed {
                win.set_maximizable(maximizable);
                self.arranging
                    .maximizable
                    .borrow_mut()
                    .insert(name, maximizable);
            }
        }
    }
}
