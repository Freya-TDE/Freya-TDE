# 2 Installing and building

[Contents](README.md) · back: [1 What is what?](01-overview.md) · next: [3 First steps](03-first-steps.md)

## Installing

- **Linux and Windows:** with the DS-Launcher (Dragon Software's program catalog). It installs the
  CT-Editor along if it is missing and keeps both up to date.
- **macOS (Apple Silicon):** `brew install freya-tde/tap/freya-tde` – the CT-Editor comes as a dependency.
- **By hand:** unpack the archives of the [GitHub releases](https://github.com/Freya-TDE/Freya-TDE/releases)
  (`bin/`, `share/`; Windows with the GTK runtime). Since 0.1.1 the archive no longer contains the CT-Editor
  – get it from the [CT-E releases](https://github.com/Freya-TDE/CT-E/releases) and put it in the `PATH` (or
  set `FREYA_TDE_CT_EDITOR`). Without it `Cargo.toml` cannot be opened from the project window.

Freya TDE looks for the CT-Editor in this order: `FREYA_TDE_CT_EDITOR`, next to `freya-tde`, as its own
program next to Freya's folder (that is how the DS-Launcher installs both), in the `PATH`.

### Prerequisites with the DS-Launcher

The DS-Launcher itself is available at [catalog.dragon-software.net](https://catalog.dragon-software.net)
(one command in a terminal or in PowerShell). Its “Voraussetzungen” (prerequisites) tab shows what Freya
TDE needs and sets up what is missing: rust-analyzer with one click, the debugger (lldb-dap from LLVM)
through the system's package manager – the command is shown to copy or run. It spots hidden dependencies,
too: lldb-dap only starts with Python on Windows, so it offers Python next. Since DS-Launcher 0.4 the page has
a tab per program (what Freya TDE or the CT-Editor needs) and a tab "Optional" for useful tools such as Git
and the GitHub CLI (`gh`); which program needs what comes from the catalog. Taken on a fresh Windows 11
(the first two pictures still without the tabs; the launcher's own interface is German for now):

![DS-Launcher, prerequisites before: rust-analyzer and debugger missing](../images/launcher-prerequisites-before.png)

![lldb-dap is there, Python still missing](../images/launcher-prerequisites-python.png)

![After: everything set up, tab "Freya TDE"](../images/launcher-prerequisites-after.png)

![Tab "Optional": Git and GitHub CLI still missing](../images/launcher-prerequisites-optional.png)

## Building from source

It is built with Cargo – on the system the program is meant for (GTK needs the target system's libraries;
cross builds are not intended).

### Requirements

| What | For | Required? |
|---|---|---|
| Rust ≥ 1.99 (edition 2024) | everything | yes |
| GTK 4 (≥ 4.12) and GtkSourceView 5 with development files, `pkg-config` | the IDE's UI | yes |
| `git` | submodules, source control | yes |
| `rust-analyzer` | completion, live errors, go to definition, code completion | recommended |
| `lldb-dap` (LLVM) or `gdb` ≥ 14 | debugger | recommended |
| `rustfmt`, `clippy` | tool bar "Format", "Clippy" | recommended (`rustup component add rustfmt clippy`) |
| `gh` (GitHub CLI) | "Commit & Create Pull Request" | optional |
| WebKitGTK 4.1 | target projects with the WebView backend (Linux) | optional |
| Flutter (current stable, Dart ≥ 3.9) | target projects with the Flutter backend | optional |
| `sqlx-cli` | tool bar "SQLx" (`cargo sqlx prepare`) | optional |

#### Linux

```bash
# Arch / CachyOS
sudo pacman -S gtk4 gtksourceview5 rust-analyzer lldb git
# Debian / Ubuntu (≥ 24.04)
sudo apt install libgtk-4-dev libgtksourceview-5-dev pkg-config git lldb
# Fedora
sudo dnf install gtk4-devel gtksourceview5-devel git lldb
```

#### Windows

In the MSYS2 shell "UCRT64" (<https://www.msys2.org>):

```bash
pacman -S --needed mingw-w64-ucrt-x86_64-gtk4 mingw-w64-ucrt-x86_64-gtksourceview5 \
                   mingw-w64-ucrt-x86_64-pkgconf mingw-w64-ucrt-x86_64-gcc git
rustup target add x86_64-pc-windows-gnu
```

#### macOS

```bash
xcode-select --install
brew install gtk4 gtksourceview5
```

### Getting the sources and building

RUF and the CT-Editor are submodules – fetch them while cloning:

```bash
git clone --recurse-submodules https://github.com/Freya-TDE/Freya-TDE.git
cd Freya-TDE
cargo build --release -p freya-tde        # the IDE
cargo build --release -p freya-tde-db     # database helper (for the "Database" window)
(cd CT-Editor && cargo build --release)   # CT-Editor (for Cargo.toml)
cargo run --release -p freya-tde          # start
```

Cloned without submodules: `git submodule update --init`.

Freya TDE looks for its helpers next to its own program, in the repository (`target/…`) and in `PATH`;
other locations are set with environment variables:

| Variable | Program |
|---|---|
| `FREYA_TDE_CT_EDITOR` | CT-Editor |
| `FREYA_TDE_DB` | database helper |
| `FREYA_TDE_DAP` | debug adapter |
| `FREYA_TDE_GIT`, `FREYA_TDE_GH` | `git`, `gh` |
| `FREYA_TDE_FLUTTER` | `flutter` |
| `RUST_ANALYZER` | rust-analyzer |
| `FREYA_TDE_PACKS` | further pack folders (path list) |

## Linux: X11 instead of Wayland

Freya TDE consists of free-floating windows and restores their arrangement on start. Wayland does not let
programs position their windows – so on Linux Freya TDE starts through X11/XWayland (`GDK_BACKEND=x11`)
unless something else is set. The CT-Editor runs natively on Wayland.

## Tests

```bash
cargo test --workspace                                                     # with a display
env -u WAYLAND_DISPLAY xvfb-run -a -s "-screen 0 1920x1080x24" cargo test   # Linux without a display
```

Without options, the screen of `xvfb-run` is only 640 × 480 – too small for the UI tests. More on tests
under Xvfb in [chapter 16](16-problems.md#tests-without-a-display-xvfb).
