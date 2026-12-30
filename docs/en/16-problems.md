# 16 Known problems and limits

[Contents](README.md) · back: [15 CT-Editor](15-ct-editor.md) · next: [Appendix A – Glossary](a-glossary.md)

This chapter collects the UI problems we found during development – with cause and solution or
workaround. Some come from the toolkits themselves, some from the environment.

## GTK and the systems

| Problem | Cause | Solution / workaround |
|---|---|---|
| Windows cannot be positioned on Wayland, the arrangement is lost | Wayland does not let programs place their own windows | on Linux Freya TDE starts through X11/XWayland (`GDK_BACKEND=x11`); the CT-Editor does not need that |
| GTK 4 cannot position windows at all | by design (the window manager decides) | RUF sets the position natively: Windows `SetWindowPos`, macOS `setFrameOrigin`, Linux X11 |
| A window does not reach the screen edges on Windows (14 px gap left/right, 12 px at the top) | GTK draws title bar and shadow itself there; the invisible shadow border is part of the window, and GTK does not let the window plus border grow wider than the screen | RUF `set_shadow(false)` removes the shadow (CSS on `decoration`); Freya TDE does so while the main window spans the full width |
| The maximize button cannot be turned off (GTK) | GTK 4 has no such option | RUF `set_maximizable(false)`: on Windows out of the button layout of GTK's title bar, on X11 `_MOTIF_WM_HINTS` (not every window manager obeys, e.g. Openbox), on macOS the green button; maximizing another way is undone by RUF |
| The green button opens a full-screen space on macOS instead of maximizing | macOS default | RUF sets its windows to zoom (`NSWindowCollectionBehaviorFullScreenNone`); GTK reports that as "maximized" |
| Window size set from outside (macOS), GTK puts it back on the next layout | GTK sticks to its default size | RUF `set_frame` also sets the default size on macOS |
| On Windows 10/11 windows come up 39 px lower at every start, the main window is cut off | the content gets smaller than requested with `set_default_size` by the title bar | GTK draws the title bar itself on Windows (`GtkHeaderBar`) and it counts towards the default size: RUF measures it before the window is first shown and adds it to every size request. Learning the offset only after the window appeared was not enough (a visible window does not take a new default size on Windows; windows kept shrinking at every restart). Other differences RUF still learns at the first allocation (Windows and macOS) |
| `Gdk-CRITICAL: gdk_surface_thaw_updates: assertion …` (macOS) | a bug in GTK's macOS part when opening drop-downs (also in `gtk4-demo`) | harmless; RUF hides the message |
| The program gets no focus on macOS: windows grey, the menu bar shows the previous program, no keyboard input (macOS 27) | without `GtkApplication` nobody registers the program fully with AppKit | since 0.4.2 RUF calls `setActivationPolicy`, `finishLaunching` and `activate` after `gtk::init` |
| Menu shortcuts react only to Control on macOS, not to ⌘ | in GTK 4.24 `<Primary>` is Control on macOS too | since 0.4.2 RUF maps `Ctrl+…` explicitly to the Command key (`<Meta>`) on macOS; Control stays free for terminal and code |
| `Gtk-WARNING: GtkGizmo … (slider) reported min width -2` | a bug in KDE's Breeze theme (scroll bars) | harmless; RUF hides the message |
| `MESA-EGL: … failed to create dri2 screen`, `Gdk-WARNING: Vulkan: … Failed to detect any valid GPUs` (NVIDIA) | after a driver update the new driver is not loaded yet | restart the computer |
| A widget does not get smaller than its content (Linux) | GTK never goes below the natural size | shorten the text, turn on wrapping or plan more space |
| Right-click on an entry of an **open** drop-down does not work | GTK's DropDown does not offer it | the closed list's context menu with a submenu per entry (as for the snippets) |
| Dragging one window into another does not exist | GTK and the window managers have no docking | a grip in the window, dragged and dropped onto the other window ([chapter 4](04-windows.md#combining-structure-and-object-inspector)) |
| Empty window in WebView programs (Linux, some drivers) | WebKitGTK's DMA-BUF renderer | the generated program sets `WEBKIT_DISABLE_DMABUF_RENDERER=1` unless set |

## Tools around the code

| Problem | Cause | Solution / workaround |
|---|---|---|
| `cargo fmt` fails or wants to change generated files | `main.rs` includes `app.gen.rs` as a module; `cargo fmt` follows modules into the write-protected `.gen.rs` | "Format" formats each of your own files separately through `rustfmt` (via stdin) |
| rust-analyzer suggests writing a missing field into the generated struct (with type `&mut _`) | it does not know the split between generated and own code | code completion creates the field in the form property `state` and suggests the type itself |
| rust-analyzer generates methods with `-> _` and `todo!()` | that is how its assist works | Freya TDE turns it into `&mut self`, no `-> _`, an empty body |
| In another editor (VS Code) old errors remain although the code builds | the rust-analyzer there saw an intermediate state and did not check again | "rust-analyzer: Restart server" there, or save the file once |

## Tests without a display (Xvfb)

| Problem | Cause | Solution / workaround |
|---|---|---|
| `GTK could not be initialised` | no graphical session | `xvfb-run -a …`; in a Wayland session also `env -u WAYLAND_DISPLAY` |
| A UI test checks a size and fails (the notice should grow with the window) | without options `xvfb-run` has a screen of only 640 × 480; bigger windows are clamped | `xvfb-run -a -s "-screen 0 1920x1080x24" …` |
| A test hangs without CPU load | a modal dialog (e.g. "unsaved changes") waits invisibly | in tests `ruf::dialog::set_automatic(Some(true))`: dialogs are answered at once, the question goes to stderr |
| `MESA-EGL: warning: DRI3 error` when starting under Xvfb | Xvfb has no graphics acceleration | harmless; the tests draw in software (`GSK_RENDERER=cairo`) |
| The window of an egui program appears late under Xvfb | software OpenGL takes longer after a long build | the test waits up to 40 s and shows the program's output |
| Xvfb does not start inside a sandbox (no `/tmp/.X11-unix/X99`) | the sandbox protects `/tmp/.X11-unix` | run the tests outside the sandbox |

## Limits of the UI backends

Each backend does what its toolkit can. The most important limits (complete in
[`widgets/README.md`](../../widgets/README.md)):

| Backend | Limits |
|---|---|
| GTK 4 | no maximum window size (GTK 4 does not have one); the system decides the window position |
| egui | the first form is shown |
| iced | no main menu, spin box or image (iced does not have them); `enabled` on containers has no effect; in the DataGrid **Esc** is not bound (iced does not pass the key on from a text input) – cancel through `<grid>_cancel()` |
| Slint | standard widgets without colour properties; the table (`StandardTableView`) cannot edit – an edit row with one field per column appears below it |
| Flutter | no debugger; the window first appears at the runner's size before `window_manager` changes it; the first `flutter build` compiles the Rust library a second time (cargokit); `window_manager` 0.6/0.7 need Flutter ≥ 3.47/3.50 and a new API, hence 0.5 |
| WebView | the first form is shown; no background pictures; menu shortcuts are not bound |
| freya | the first form is the main window (further ones via `crate::app::show_<form>()`); background pictures only on the form; `position = Center` has no effect; no "centred" anchor; **Esc** is not bound in the data grid; "animate moves" only with a requested size in pixels (freya's Portal needs a fixed size); tray only on the main form; Video downloads ffmpeg if missing; the first build downloads Skia; on Windows only with the MSVC toolchain (`rustup override set stable-x86_64-pc-windows-msvc`, otherwise `host_unsupported`) |

## Shipping

| Problem | Cause | Solution / workaround |
|---|---|---|
| macOS does not open the program ("not verified") | not notarized by Apple | *System Settings → Privacy & Security → "Open Anyway"* or `xattr -dr com.apple.quarantine …` |
| Windows SmartScreen warns | not signed | *More info → Run anyway* |
| The program does not start on Windows/macOS, a DLL/dylib is missing | the GTK runtime was not shipped | bundle it with `RUF/tools/bundle-windows.sh` or `bundle-macos.sh` |
| No keyring available (e.g. Linux without Secret Service) | the API key cannot go into the keyring | Freya TDE stores it in `settings.toml` (readable only by the user) |

More build and runtime problems of RUF:
[RUF – troubleshooting](https://github.com/Freya-TDE/RUF/blob/main/docs/en/troubleshooting.md).
