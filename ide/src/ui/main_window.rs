//! Main window: menu bar, component palette (one tab per category, like
//! Delphi) and status line.

use crate::tr;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rncl::prelude::*;
use tdr_core::TypeRef;
use tdr_designer::palette;

use super::{Ide, icons, with, with0};
use crate::desktop::window;

const MARGIN: i32 = 6;
const ROW: i32 = 34;
const STATUS: i32 = 24;
const BRANCH: i32 = 200;
const TOOL_W: i32 = 96;
const TOOL_H: i32 = ROW;
/// Height of the palette's tab row (differs between systems; on Windows it
/// is higher than on Linux and macOS).
const TAB_HEADER: i32 = if cfg!(windows) { 36 } else { 30 };
/// Least height of the window's content: tools, tab row, one row of palette
/// buttons, status line. Below it the palette page gets no size at all, so
/// its own growing (`build_palette`) never starts – seen on Windows.
const MIN_HEIGHT: i32 = MARGIN + TOOL_H + 4 + TAB_HEADER + PALETTE_PAGE + MARGIN + STATUS;
/// Height of a palette page: one row of buttons with 8 px above and below
/// (with 4 px they touched the frame of the page in KDE's Breeze theme).
const PALETTE_PAGE: i32 = ROW + 16;

/// The palette tab "Snippets": drop-down with all snippets, buttons, and the
/// snippets the user put on the tab.
struct SnippetTab {
    combo: RnclComboBox,
}

pub struct MainWindow {
    pub window: RnclWindow,
    pointer: RnclButton,
    /// Rust tools (check, clippy …), always visible above the tabs.
    tools: Vec<(RnclButton, crate::tools::Tool)>,
    snippet_tab: RefCell<Option<SnippetTab>>,
    tabs: RnclTabView,
    status: RnclLabel,
    /// Git branch (right of the status line).
    branch: RnclLabel,
    /// Palette buttons with their type, per tab; rebuilt when the types change.
    buttons: RefCell<Vec<(RnclButton, TypeRef)>>,
    /// Types the palette was built from (rebuilt only when they change).
    built_for: RefCell<Vec<TypeRef>>,
    /// The window's height was fitted to the palette (once after the start
    /// and after the standard arrangement; afterwards only grown if needed).
    fitted: Rc<Cell<bool>>,
}

pub(super) fn menu_bar() -> MenuBar {
    vec![
        (
            tr!("menu.title.file"),
            Menu::new()
                .item("file.new", &tr!("menu.file.new"), Some("Ctrl+N"))
                .item("file.open", &tr!("menu.file.open"), Some("Ctrl+O"))
                .item("file.save", &tr!("menu.file.save"), Some("Ctrl+S"))
                .separator()
                .item("file.projects", &tr!("menu.file.projects"), None)
                .item("file.from_cargo", &tr!("menu.file.from_cargo"), None)
                .separator()
                .item("file.settings", &tr!("menu.file.settings"), Some("Ctrl+,"))
                .separator()
                .item("file.quit", &tr!("menu.file.quit"), Some("Ctrl+Q")),
        ),
        (
            tr!("menu.title.edit"),
            Menu::new()
                .item("edit.undo", &tr!("menu.edit.undo"), Some("Ctrl+Z"))
                .item("edit.redo", &tr!("menu.edit.redo"), Some("Ctrl+Shift+Z"))
                .separator()
                .item("edit.delete", &tr!("menu.edit.delete"), None),
        ),
        (
            tr!("menu.title.project"),
            Menu::new()
                .item("project.add_form", &tr!("menu.project.add_form"), None)
                .item("project.add_data", &tr!("menu.project.add_data"), None)
                .separator()
                .item(
                    "project.generate",
                    &tr!("menu.project.generate"),
                    Some("Ctrl+G"),
                )
                .item("project.build", &tr!("menu.project.build"), Some("Ctrl+F9")),
        ),
        (
            // Wie Delphi/Lazarus: Start, Schritte, Haltepunkte.
            tr!("menu.title.start"),
            Menu::new()
                .item("start.run", &tr!("menu.start.run"), Some("F9"))
                .item(
                    "start.run_plain",
                    &tr!("menu.start.run_plain"),
                    Some("Ctrl+Shift+F9"),
                )
                .item("start.pause", &tr!("menu.start.pause"), None)
                .item("start.stop", &tr!("menu.start.stop"), Some("Ctrl+F2"))
                .separator()
                .item("start.step_into", &tr!("menu.start.step_into"), Some("F7"))
                .item("start.step_over", &tr!("menu.start.step_over"), Some("F8"))
                .item(
                    "start.step_out",
                    &tr!("menu.start.step_out"),
                    Some("Shift+F8"),
                )
                .item("start.run_to", &tr!("menu.start.run_to"), Some("F4"))
                .separator()
                .item("start.toggle_bp", &tr!("menu.start.toggle_bp"), Some("F5"))
                .item(
                    "start.add_watch",
                    &tr!("menu.start.add_watch"),
                    Some("Ctrl+F5"),
                )
                .item(
                    "start.remove_all_bp",
                    &tr!("menu.start.remove_all_bp"),
                    None,
                ),
        ),
        (
            tr!("menu.title.window"),
            Menu::new()
                .item("window.designer", &tr!("menu.window.designer"), Some("F12"))
                .item(
                    "window.inspector",
                    &tr!("menu.window.inspector"),
                    Some("F11"),
                )
                .item("window.structure", &tr!("menu.window.structure"), None)
                .item("window.messages", &tr!("menu.window.messages"), None)
                .item(
                    "window.problems",
                    &tr!("menu.window.problems"),
                    Some("Ctrl+Shift+M"),
                )
                .item(
                    "window.output",
                    &tr!("menu.window.output"),
                    Some("Ctrl+Shift+U"),
                )
                .item(
                    "window.terminal",
                    &tr!("menu.window.terminal"),
                    Some("Ctrl+Shift+T"),
                )
                .item("window.code", &tr!("menu.window.code"), None)
                .item("window.project", &tr!("menu.window.project"), None)
                .item(
                    "window.project_manager",
                    &tr!("menu.window.project_manager"),
                    None,
                )
                .item("window.git", &tr!("menu.window.git"), Some("Ctrl+Shift+G"))
                .item(
                    "window.debugger",
                    &tr!("menu.window.debugger"),
                    Some("Ctrl+Shift+D"),
                )
                .item(
                    "window.database",
                    &tr!("menu.window.database"),
                    Some("Ctrl+Shift+B"),
                )
                .item("window.ai", &tr!("menu.window.ai"), Some("Ctrl+Shift+K"))
                .item(
                    "window.debug_console",
                    &tr!("menu.window.debug_console"),
                    Some("Ctrl+Shift+Y"),
                )
                .separator()
                .item("window.reset", &tr!("menu.window.reset"), None),
        ),
        (
            tr!("menu.title.help"),
            Menu::new()
                .item("help.shortcuts", &tr!("menu.help.shortcuts"), None)
                .separator()
                .item("help.about", &tr!("menu.help.about"), None),
        ),
    ]
}

impl MainWindow {
    pub fn build() -> Self {
        let window = RnclWindow::new("Freya TDE");
        window.set_menu_bar(menu_bar());
        let pointer = RnclButton::new(&window, &tr!("main.pointer"));
        pointer.widget().set_tool_tip(&tr!("main.pointer_tip"));
        pointer.widget().set_image(icons::icon("pointer").as_ref());
        let tools = crate::tools::Tool::ALL
            .iter()
            .map(|tool| {
                let button = RnclButton::new(&window, &tool.label());
                button.widget().set_tool_tip(&tool.description());
                button.widget().set_image(icons::icon(tool.icon()).as_ref());
                (button, *tool)
            })
            .collect();
        let tabs = RnclTabView::new(&window);
        let status = RnclLabel::new(&window, "");
        let branch = RnclLabel::new(&window, "");
        Self {
            window,
            pointer,
            tools,
            snippet_tab: RefCell::new(None),
            tabs,
            status,
            branch,
            buttons: RefCell::new(Vec::new()),
            built_for: RefCell::new(Vec::new()),
            fitted: Rc::new(Cell::new(false)),
        }
    }

    /// Fit the window's height to the palette again (standard arrangement).
    pub(super) fn refit(&self) {
        self.fitted.set(false);
    }

    fn layout(&self, width: i32, height: i32) {
        // Werkzeuge in einer Zeile über den Reitern, immer sichtbar.
        let mut x = MARGIN + 102;
        for (button, _) in &self.tools {
            button.set_geometry(x, MARGIN, TOOL_W, TOOL_H);
            x += TOOL_W + 4;
        }
        let top = MARGIN + TOOL_H + 4;
        self.pointer.set_geometry(MARGIN, top + 22, 96, ROW);
        self.tabs.set_geometry(
            MARGIN + 102,
            top,
            width - 2 * MARGIN - 102,
            height - top - MARGIN - STATUS,
        );
        self.status.set_geometry(
            MARGIN,
            height - MARGIN - STATUS,
            width - 2 * MARGIN - BRANCH,
            STATUS,
        );
        self.branch.set_geometry(
            width - MARGIN - BRANCH,
            height - MARGIN - STATUS,
            BRANCH,
            STATUS,
        );
    }

    /// Git branch in the status line (empty = no repository).
    pub fn set_branch(&self, text: &str) {
        self.branch.set_text(text);
    }

    pub fn set_status(&self, text: &str) {
        self.status.set_text(text);
    }

    /// Fills the palette: one tab per category, a button per type.
    pub(super) fn build_palette(&self, ide: &Rc<Ide>) {
        let (backend, items) = {
            let session = ide.session();
            let backend = session.document().project().backend.clone();
            let mut items = palette(session.document().registry(), &backend);
            // Wie bei Delphi: die Standard-Steuerelemente zuerst, dann die
            // Palette des UI-Backends, dann die Komponenten-Packs.
            items.sort_by_key(|i| {
                (
                    i.category != "Standard",
                    !matches!(i.type_ref.origin, tdr_core::Origin::Backend(_)),
                )
            });
            (backend, items)
        };
        let _ = backend;
        let types: Vec<TypeRef> = items.iter().map(|i| i.type_ref.clone()).collect();
        if *self.built_for.borrow() == types {
            return;
        }
        while self.tabs.tab_count() > 0 {
            self.tabs.remove_tab(0);
        }
        let mut buttons = Vec::new();
        let mut category = String::new();
        let mut page: Option<RnclPanel> = None;
        let mut on_page: Rc<RefCell<Vec<RnclButton>>> = Rc::default();
        let mut x = 4;
        for item in &items {
            if item.category != category || page.is_none() {
                category = item.category.clone();
                let new_page = self.tabs.add_tab(&category);
                // Knöpfe mittig in der Seite. Ist die Seite zu niedrig (die
                // Reiter sind je nach System verschieden hoch), wächst das
                // Hauptfenster um das Fehlende.
                on_page = Rc::default();
                let page_buttons = on_page.clone();
                let weak = Rc::downgrade(ide);
                let fitted = self.fitted.clone();
                new_page.widget().on_resized(move |_, height| {
                    let y = ((height - ROW) / 2).max(2);
                    for button in page_buttons.borrow().iter() {
                        let g = button.geometry();
                        if g.y != y {
                            button.set_geometry(g.x, y, g.width, g.height);
                        }
                    }
                    // Einmal nach dem Start genau einpassen (auch kleiner: eine
                    // gespeicherte Höhe kann von Reitern anderer Höhe stammen,
                    // unter macOS stand dann viel Luft um die Knöpfe), danach nur
                    // noch wachsen, wenn es nicht reicht.
                    let first = height > 0 && !fitted.replace(true);
                    let missing = PALETTE_PAGE - height;
                    if (missing > 0 || (first && missing != 0))
                        && let Some(ide) = weak.upgrade()
                    {
                        let size = ide.main.window.size();
                        ide.main.window.set_size(size.width, size.height + missing);
                    }
                });
                page = Some(new_page);
                x = 4;
            }
            let page = page.as_ref().expect("page");
            // Wie Lazarus: Symbol, der Name steht im Tooltip.
            let button = RnclButton::new(page, "");
            button
                .widget()
                .set_image(Some(&icons::icon_or_fallback(item.icon.as_deref())));
            let width = ROW + 6;
            button.set_geometry(x, 6, width, ROW);
            on_page.borrow_mut().push(button.clone());
            x += width + 4;
            // Typen aus Komponenten-Packs mit dem Pack: „Runtime (tokio)“.
            let title = match &item.type_ref.origin {
                tdr_core::Origin::Pack(pack) => format!("{} ({pack})", item.type_ref.name),
                _ => item.type_ref.name.clone(),
            };
            let mut tip = if item.description.is_empty() {
                title
            } else {
                format!("{title} – {}", item.description)
            };
            // Bindbar an ein DataSet (Felder, Grids): steht im Tooltip.
            if item.bindable {
                tip.push_str(&tr!("main.palette_bindable"));
            }
            button.widget().set_tool_tip(&tip);
            let type_ref = item.type_ref.clone();
            button.on_clicked(with0(ide, move |ide| ide.arm(Some(type_ref.clone()))));
            // Auch ziehen und im Designer ablegen.
            button.widget().set_drag_text(&item.type_ref.to_string());
            buttons.push((button, item.type_ref.clone()));
        }
        *self.buttons.borrow_mut() = buttons;
        *self.built_for.borrow_mut() = types;
        self.snippet_tab.replace(None);
        self.build_snippets(ide);
    }

    /// (Re)builds the tab "Snippets" at the end of the palette.
    pub(super) fn build_snippets(&self, ide: &Rc<Ide>) {
        const TITLE: &str = "Snippets";
        if let Some(index) = self.tabs.tab_titles().iter().position(|t| t == TITLE) {
            let current = self.tabs.current_index();
            self.tabs.remove_tab(index as i32);
            let page = self.tabs.add_tab(TITLE);
            self.fill_snippets(ide, &page);
            if current == index as i32 {
                self.tabs.set_current_index(self.tabs.tab_count() - 1);
            }
        } else {
            let page = self.tabs.add_tab(TITLE);
            self.fill_snippets(ide, &page);
        }
    }

    fn fill_snippets(&self, ide: &Rc<Ide>, page: &RnclPanel) {
        let store = ide.snippets.borrow().clone();
        let names: Vec<String> = store.snippets.iter().map(|s| s.name.clone()).collect();
        // Erster Eintrag als Aufforderung: jede Wahl fügt ein, danach zurück.
        // Erster Eintrag der Drop-down.
        let mut items = vec![tr!("main.snippets.pick")];
        items.extend(names.iter().cloned());
        let mut tips = vec![String::new()];
        tips.extend(store.snippets.iter().map(|s| s.description.clone()));
        let y = 6;
        let combo = RnclComboBox::new(page);
        combo.set_items(&items);
        combo.set_item_tooltips(&tips);
        combo.set_current_index(0);
        combo.set_geometry(4, y, 220, ROW);
        combo.widget().set_tool_tip(&tr!("main.snippets.combo_tip"));
        let mut x = 236;
        for (index, snippet) in store.snippets.iter().enumerate() {
            if !store.pinned.contains(&snippet.name) {
                continue;
            }
            let button = RnclButton::new(page, &snippet.name);
            button.widget().adjust_size();
            let width = button.size().width.max(60) + 8;
            button.set_geometry(x, y, width, ROW);
            x += width + 4;
            let tip = if snippet.description.is_empty() {
                tr!("main.snippets.button_tip")
            } else {
                tr!(
                    "main.snippets.button_tip_with",
                    description = snippet.description
                )
            };
            button.widget().set_tool_tip(&tip);
            let name = snippet.name.clone();
            button.on_clicked(with0(ide, move |ide| ide.insert_snippet_reported(&name)));
            let widget = button.widget().clone();
            button.widget().on_context_menu(move |x, y| {
                let menu = Menu::new()
                    .item(
                        &format!("snip.unpin.{index}"),
                        &tr!("main.snippets.unpin"),
                        None,
                    )
                    .item(
                        &format!("snip.edit.{index}"),
                        &tr!("main.snippets.edit"),
                        None,
                    );
                widget.popup_menu(&menu, x, y);
            });
        }
        combo.on_current_index_changed(with(ide, |ide, index: i32| {
            if index <= 0 {
                return;
            }
            let name = ide
                .snippets
                .borrow()
                .snippets
                .get(index as usize - 1)
                .map(|s| s.name.clone());
            if let Some(name) = name {
                ide.insert_snippet_reported(&name);
            }
            // Zurück auf die Aufforderung (später, nicht mitten im Signal).
            let weak = Rc::downgrade(ide);
            ruf::Timer::single_shot(0, move || {
                if let Some(ide) = weak.upgrade()
                    && let Some(tab) = ide.main.snippet_tab.borrow().as_ref()
                {
                    tab.combo.set_current_index(0);
                }
            });
        }));
        // Rechtsklick auf die Drop-Down: je Eintrag bearbeiten, löschen, ablegen.
        let combo_widget = combo.widget().clone();
        let entries: Vec<(usize, String, bool)> = store
            .snippets
            .iter()
            .enumerate()
            .map(|(i, s)| (i, s.name.clone(), store.pinned.contains(&s.name)))
            .collect();
        combo.widget().on_context_menu(move |x, y| {
            let submenu = |what: &str, only_unpinned: bool| {
                entries
                    .iter()
                    .filter(|(_, _, pinned)| !(only_unpinned && *pinned))
                    .fold(Menu::new(), |menu, (i, name, _)| {
                        menu.item(&format!("snip.{what}.{i}"), name, None)
                    })
            };
            let menu = Menu::new()
                .submenu(&tr!("main.snippets.edit_menu"), submenu("edit", false))
                .submenu(&tr!("main.snippets.delete_menu"), submenu("delete", false))
                .submenu(&tr!("main.snippets.pin_menu"), submenu("pin", true))
                .separator()
                .item("snip.new", &tr!("main.snippets.new"), None);
            combo_widget.popup_menu(&menu, x, y);
        });
        // Rechtsklick auf die freie Fläche des Reiters.
        let page_widget = page.widget().clone();
        page.widget().on_context_menu(move |x, y| {
            let menu = Menu::new().item("snip.new", &tr!("main.snippets.new"), None);
            page_widget.popup_menu(&menu, x, y);
        });
        *self.snippet_tab.borrow_mut() = Some(SnippetTab { combo });
    }

    /// A menu entry of the palette tab "Snippets" (`snip.<action>.<index>`).
    pub(super) fn snippet_menu(&self, ide: &Rc<Ide>, id: &str) {
        if id == "snip.new" {
            ide.show_snippet_editor(None);
            return;
        }
        let mut parts = id.splitn(3, '.').skip(1);
        let (Some(action), Some(index)) = (
            parts.next(),
            parts.next().and_then(|i| i.parse::<usize>().ok()),
        ) else {
            return;
        };
        let Some(name) = ide
            .snippets
            .borrow()
            .snippets
            .get(index)
            .map(|s| s.name.clone())
        else {
            return;
        };
        match action {
            "edit" => ide.show_snippet_editor(Some(&name)),
            "pin" | "unpin" => ide.toggle_snippet_pinned(&name),
            "delete"
                if ruf::dialog::confirm(
                    Some(self.window.widget()),
                    &tr!("main.snippets.delete_title"),
                    &tr!("main.snippets.delete_question", name = name),
                ) =>
            {
                ide.remove_snippet(&name);
            }
            _ => {}
        }
    }

    pub fn refresh(&self, ide: &Ide) {
        self.window.set_title(&ide.title());
        let session = ide.session();
        let armed = session.armed().cloned();
        drop(session);
        for (button, type_ref) in self.buttons.borrow().iter() {
            // Der gewählte Typ ist hinterlegt (wie ein gedrückter Knopf).
            let css = if Some(type_ref) == armed.as_ref() {
                "background: #9ec3f0"
            } else {
                ""
            };
            if button.widget().style_sheet() != css {
                button.widget().set_style_sheet(css);
            }
        }
        if let Some(armed) = armed {
            self.set_status(&tr!("main.place_hint", name = armed.name));
        }
    }
}

pub fn connect(ide: &Rc<Ide>) {
    let main = &ide.main;
    main.build_palette(ide);
    for (button, tool) in &main.tools {
        let tool = *tool;
        button.on_clicked(with0(ide, move |ide| ide.run_tool(tool)));
    }
    main.pointer.on_clicked(with0(ide, |ide| {
        ide.arm(None);
        ide.main.set_status("");
    }));
    let weak = Rc::downgrade(ide);
    main.window.on_resized(move |w, h| {
        if let Some(ide) = weak.upgrade() {
            ide.main.layout(w, h);
            if h < MIN_HEIGHT {
                // Nach dem Ereignis wachsen (nicht mitten in der Größenänderung).
                let weak = Rc::downgrade(&ide);
                ruf::Timer::single_shot(0, move || {
                    if let Some(ide) = weak.upgrade() {
                        let size = ide.main.window.size();
                        ide.main
                            .window
                            .set_size(size.width, size.height + MIN_HEIGHT - h);
                    }
                });
            }
        }
    });
    main.window
        .on_menu(with(ide, |ide, id: String| match id.as_str() {
            "file.new" => ide.show_wizard(),
            "file.open" => {
                ide.open_dialog();
                ide.main.build_palette(ide);
            }
            "file.projects" => {
                ide.show_window(window::PROJECT_MANAGER);
            }
            "file.from_cargo" => {
                ide.show_window(window::PROJECT_MANAGER);
                ide.project.menu_from_main(ide, "pm.cargo");
            }
            id if id.starts_with("snip.") => ide.main.snippet_menu(ide, id),
            "file.settings" => ide.show_settings(),
            "file.save" => {
                ide.save();
            }
            "file.quit" => {
                ide.quit();
            }
            "edit.undo" => ide.undo(),
            "edit.redo" => ide.redo(),
            "edit.delete" => ide.delete_selection(),
            "project.add_form" => ide.add_form(false),
            "project.add_data" => ide.add_form(true),
            "project.generate" => {
                ide.generate_code();
            }
            "project.build" => ide.build(false),
            id if id.starts_with("start.") => ide.debug_menu(id),
            "window.debugger" => ide.debug_menu("dbg.show"),
            "window.debug_console" => ide.debug_menu("dbg.console"),
            "help.shortcuts" => ide.show_shortcuts(),
            "help.about" => ide.show_about(),
            "window.designer" => ide.show_window(window::DESIGNER),
            "window.inspector" => ide.show_window(window::INSPECTOR),
            "window.structure" => ide.show_window(window::STRUCTURE),
            "window.messages" => ide.show_window(window::MESSAGES),
            "window.problems" => ide.show_panel(super::panel::Tab::Problems),
            "window.output" => ide.show_panel(super::panel::Tab::Output),
            "window.terminal" => ide.show_terminal(),
            "window.code" => ide.show_code(),
            "window.project" => ide.show_window(window::PROJECT),
            "window.project_manager" => ide.show_window(window::PROJECT_MANAGER),
            "window.git" => {
                ide.git_refresh(true);
                ide.show_window(window::GIT);
            }
            "window.database" => ide.show_database(),
            "window.ai" => ide.show_ai(),
            "window.reset" => ide.reset_desktop(),
            _ => {}
        }));
    // Schließen des Hauptfensters beendet Freya TDE.
    let weak = Rc::downgrade(ide);
    main.window
        .on_close_requested(move || weak.upgrade().is_none_or(|ide| ide.quit()));
}
