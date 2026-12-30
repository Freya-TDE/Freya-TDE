//! The Firebird runtime for embedded databases (pack `firebird`): Freya TDE
//! downloads the official Firebird 5 package of the build system itself
//! (version and SHA-256 pinned in `components/firebird/runtime.toml`), keeps
//! it unpacked in its cache and puts the embedded part next to the built
//! program (`<target>/<profile>/firebird`), where the generated code loads
//! it.
//!
//! - Cache: `<cache>/freya-tde/firebird/<version>/<system>/` (Linux
//!   `~/.cache`, macOS `~/Library/Caches`, Windows `%LOCALAPPDATA%`).
//! - Packages: Linux `tar.gz` (with `buildroot.tar.gz` → `opt/firebird`),
//!   Windows `zip` (flat, x64 only), macOS `pkg` (xar → `Firebird.pkg/Payload`,
//!   gzip + cpio → `Versions/A/Resources`).
//! - Installed: client library, engine plugin, ICU (Windows/macOS), messages,
//!   `intl/`, `tzdata/`, the licence texts (IPL, IDPL) and an own
//!   `firebird.conf` with `ServerMode = SuperClassic` (several processes may
//!   open the same file, e.g. Freya TDE's schema browser and the program).
//!   Linux: `libtommath` is not in the official package; it is taken from the
//!   build system.
//!
//! *Firebird-Laufzeit für Embedded-Datenbanken: Freya TDE lädt das offizielle
//! Paket selbst (Version und SHA-256 fest), packt es im Cache aus und legt den
//! Embedded-Teil neben das gebaute Programm.*

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The table of runtimes in the pack folder.
pub const TABLE_FILE: &str = "runtime.toml";
/// Name of the installed folder next to the program.
pub const DIR: &str = "firebird";
/// Marker in an installed or cached runtime (its version).
const MARKER: &str = ".freya-firebird";
/// How Freya TDE prepares a cached runtime; a higher number unpacks it again
/// (2: macOS libraries relocated; 3: own firebird.conf in the cache too).
const LAYOUT: u32 = 3;

/// Stable error codes.
pub mod codes {
    pub const TABLE_INVALID: &str = "firebird_table_invalid";
    pub const SYSTEM_UNSUPPORTED: &str = "firebird_system_unsupported";
    pub const DOWNLOAD_FAILED: &str = "firebird_download_failed";
    pub const CHECKSUM_MISMATCH: &str = "firebird_checksum_mismatch";
    pub const UNPACK_FAILED: &str = "firebird_unpack_failed";
    pub const INSTALL_FAILED: &str = "firebird_install_failed";
    /// Warning: Linux without a libtommath to ship.
    pub const LIBTOMMATH_MISSING: &str = "firebird_libtommath_missing";
}

/// An error with a stable `code`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, thiserror::Error)]
#[error("{code}: {detail}")]
pub struct FirebirdError {
    pub code: &'static str,
    pub detail: String,
}

impl FirebirdError {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

/// How a package is unpacked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArchiveKind {
    LinuxTar,
    WindowsZip,
    MacosPkg,
}

/// One official package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
    pub kind: ArchiveKind,
}

/// `runtime.toml`: the pinned version and a package per system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeTable {
    pub version: String,
    #[serde(default)]
    pub systems: BTreeMap<String, Asset>,
}

impl RuntimeTable {
    /// Reads `runtime.toml` of the pack in `pack_dir`.
    pub fn load(pack_dir: &Path) -> Result<Self, FirebirdError> {
        let file = pack_dir.join(TABLE_FILE);
        let text = std::fs::read_to_string(&file).map_err(|e| {
            FirebirdError::new(codes::TABLE_INVALID, format!("{}: {e}", file.display()))
        })?;
        toml::from_str(&text).map_err(|e| {
            FirebirdError::new(codes::TABLE_INVALID, format!("{}: {e}", file.display()))
        })
    }

    /// The package for `system`.
    pub fn asset(&self, system: &str) -> Result<&Asset, FirebirdError> {
        self.systems.get(system).ok_or_else(|| {
            FirebirdError::new(
                codes::SYSTEM_UNSUPPORTED,
                format!(
                    "no Firebird {} runtime for {system} (available: {})",
                    self.version,
                    self.systems.keys().cloned().collect::<Vec<_>>().join(", ")
                ),
            )
        })
    }
}

/// The system Freya TDE runs on as named in the table (`linux-x64` …).
pub fn system() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux-x64"),
        ("linux", "aarch64") => Some("linux-arm64"),
        ("windows", "x86_64") => Some("windows-x64"),
        ("macos", "aarch64") => Some("macos-arm64"),
        ("macos", "x86_64") => Some("macos-x64"),
        _ => None,
    }
}

/// `<cache>/freya-tde/firebird` (`FREYA_TDE_CACHE` instead of `<cache>/freya-tde`).
pub fn cache_root() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("FREYA_TDE_CACHE") {
        return Some(PathBuf::from(dir).join("firebird"));
    }
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library/Caches"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".cache")))
    }?;
    Some(base.join("freya-tde").join("firebird"))
}

/// The unpacked runtime of `asset` in the cache (downloaded with `fetch`
/// and checked against its SHA-256 first, if not there yet). Returns the
/// runtime's root (the folder with `firebird.msg`).
pub fn ensure(
    table: &RuntimeTable,
    system: &str,
    cache: &Path,
    fetch: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<PathBuf, FirebirdError> {
    let asset = table.asset(system)?;
    let dir = cache.join(&table.version).join(system);
    let marker = format!("{}:{LAYOUT}", asset.sha256);
    if read_marker(&dir).as_deref() == Some(marker.as_str()) {
        return Ok(dir);
    }
    let bytes = fetch(&asset.url)
        .map_err(|e| FirebirdError::new(codes::DOWNLOAD_FAILED, format!("{}: {e}", asset.url)))?;
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !digest.eq_ignore_ascii_case(&asset.sha256) {
        return Err(FirebirdError::new(
            codes::CHECKSUM_MISMATCH,
            format!("{}: SHA-256 {digest}, expected {}", asset.url, asset.sha256),
        ));
    }
    // Erst in einen Nachbarordner, dann umbenennen: ein abgebrochenes
    // Auspacken hinterlässt keinen halben Cache.
    let tmp = dir.with_extension("partial");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| unpack_failed(&tmp, &e))?;
    match asset.kind {
        ArchiveKind::LinuxTar => unpack_linux(&bytes, &tmp),
        ArchiveKind::WindowsZip => unpack_zip(&bytes, &tmp),
        ArchiveKind::MacosPkg => unpack_pkg(&bytes, &tmp),
    }?;
    if asset.kind == ArchiveKind::MacosPkg && cfg!(target_os = "macos") {
        relocate_macos(&tmp)?;
    }
    if !tmp.join("firebird.msg").is_file() {
        return Err(FirebirdError::new(
            codes::UNPACK_FAILED,
            format!("{}: no firebird.msg in the package", asset.url),
        ));
    }
    // Auch im Cache SuperClassic: der Datenbank-Helfer von Freya TDE öffnet
    // Embedded-Dateien mit dieser Laufzeit, während das Programm sie offen hat.
    std::fs::write(tmp.join("firebird.conf"), FIREBIRD_CONF)
        .map_err(|e| unpack_failed(&tmp, &e))?;
    std::fs::write(tmp.join(MARKER), &marker).map_err(|e| unpack_failed(&tmp, &e))?;
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&tmp, &dir).map_err(|e| unpack_failed(&dir, &e))?;
    Ok(dir)
}

/// macOS: the libraries name their neighbours `@rpath/lib/<name>`, which
/// only resolves inside `/Library/Frameworks/Firebird.framework`. Each such
/// reference becomes `@loader_path/<name>` (fits the existing load command),
/// libraries outside `lib/` get a link `<name>` → `../lib/<name>` next to
/// them, and every changed library is signed again (ad hoc). Needs the Xcode
/// command line tools (`install_name_tool`, `codesign`, `otool`).
fn relocate_macos(root: &Path) -> Result<(), FirebirdError> {
    let tool = |program: &str, args: &[&std::ffi::OsStr]| -> Result<String, FirebirdError> {
        let out = std::process::Command::new(program)
            .args(args)
            .output()
            .map_err(|e| {
                FirebirdError::new(
                    codes::UNPACK_FAILED,
                    format!("{program}: {e} (install the Xcode command line tools)"),
                )
            })?;
        if !out.status.success() {
            return Err(FirebirdError::new(
                codes::UNPACK_FAILED,
                format!("{program}: {}", String::from_utf8_lossy(&out.stderr).trim()),
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    for sub in ["lib", "plugins", "intl"] {
        let Ok(entries) = std::fs::read_dir(root.join(sub)) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_lib = entry.file_type().is_ok_and(|t| t.is_file())
                && path.extension().is_some_and(|e| e == "dylib");
            if !is_lib {
                continue;
            }
            let id = tool("otool", &["-D".as_ref(), path.as_os_str()])?;
            let id = id.lines().nth(1).unwrap_or_default().trim().to_owned();
            let deps = tool("otool", &["-L".as_ref(), path.as_os_str()])?;
            let mut changed = false;
            for dep in deps.lines().skip(1) {
                let dep = dep.split_whitespace().next().unwrap_or_default();
                let Some(name) = dep.strip_prefix("@rpath/lib/") else {
                    continue;
                };
                if dep == id {
                    continue;
                }
                let new = format!("@loader_path/{name}");
                tool(
                    "install_name_tool",
                    &[
                        "-change".as_ref(),
                        dep.as_ref(),
                        new.as_ref(),
                        path.as_os_str(),
                    ],
                )?;
                if sub != "lib" {
                    symlink(&Path::new("../lib").join(name), &root.join(sub).join(name))?;
                }
                changed = true;
            }
            if changed {
                tool(
                    "codesign",
                    &[
                        "--force".as_ref(),
                        "-s".as_ref(),
                        "-".as_ref(),
                        path.as_os_str(),
                    ],
                )?;
            }
        }
    }
    Ok(())
}

fn read_marker(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join(MARKER))
        .ok()
        .map(|s| s.trim().to_owned())
}

fn unpack_failed(path: &Path, e: &dyn std::fmt::Display) -> FirebirdError {
    FirebirdError::new(codes::UNPACK_FAILED, format!("{}: {e}", path.display()))
}

/// A relative path inside `dest` (no `..`, no absolute parts).
fn inside(dest: &Path, relative: &Path) -> Option<PathBuf> {
    let mut path = dest.to_path_buf();
    let mut any = false;
    for c in relative.components() {
        match c {
            Component::Normal(p) => {
                path.push(p);
                any = true;
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    any.then_some(path)
}

/// Linux: the outer tar.gz holds `buildroot.tar.gz`, whose `opt/firebird`
/// is the runtime.
fn unpack_linux(bytes: &[u8], dest: &Path) -> Result<(), FirebirdError> {
    let mut outer = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    let mut inner = None;
    for entry in outer.entries().map_err(|e| unpack_failed(dest, &e))? {
        let mut entry = entry.map_err(|e| unpack_failed(dest, &e))?;
        let path = entry.path().map_err(|e| unpack_failed(dest, &e))?;
        if path.file_name().is_some_and(|n| n == "buildroot.tar.gz") {
            let mut data = Vec::new();
            entry
                .read_to_end(&mut data)
                .map_err(|e| unpack_failed(dest, &e))?;
            inner = Some(data);
            break;
        }
    }
    let inner = inner.ok_or_else(|| {
        FirebirdError::new(codes::UNPACK_FAILED, "no buildroot.tar.gz in the package")
    })?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(inner.as_slice()));
    for entry in archive.entries().map_err(|e| unpack_failed(dest, &e))? {
        let mut entry = entry.map_err(|e| unpack_failed(dest, &e))?;
        let path = entry
            .path()
            .map_err(|e| unpack_failed(dest, &e))?
            .into_owned();
        let Ok(relative) = path
            .strip_prefix("./opt/firebird")
            .or_else(|_| path.strip_prefix("opt/firebird"))
        else {
            continue;
        };
        let Some(target) = inside(dest, relative) else {
            continue;
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| unpack_failed(parent, &e))?;
        }
        let kind = entry.header().entry_type();
        if kind.is_symlink() {
            let link = entry
                .link_name()
                .map_err(|e| unpack_failed(&target, &e))?
                .ok_or_else(|| unpack_failed(&target, &"symlink without target"))?
                .into_owned();
            symlink(&link, &target)?;
        } else if kind.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| unpack_failed(&target, &e))?;
        } else if kind.is_file() {
            let mode = entry.header().mode().unwrap_or(0o644);
            let mut data = Vec::new();
            entry
                .read_to_end(&mut data)
                .map_err(|e| unpack_failed(&target, &e))?;
            write_file(&target, &data, mode)?;
        }
    }
    Ok(())
}

/// Windows: a flat zip.
fn unpack_zip(bytes: &[u8], dest: &Path) -> Result<(), FirebirdError> {
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| unpack_failed(dest, &e))?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| unpack_failed(dest, &e))?;
        let Some(relative) = file.enclosed_name() else {
            continue;
        };
        let Some(target) = inside(dest, &relative) else {
            continue;
        };
        if file.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| unpack_failed(&target, &e))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| unpack_failed(parent, &e))?;
        }
        let mut data = Vec::new();
        file.read_to_end(&mut data)
            .map_err(|e| unpack_failed(&target, &e))?;
        write_file(&target, &data, 0o644)?;
    }
    Ok(())
}

/// macOS: a xar archive; its `Firebird.pkg/Payload` is a gzip-compressed
/// cpio (odc) of the framework, `Versions/A/Resources` is the runtime.
fn unpack_pkg(bytes: &[u8], dest: &Path) -> Result<(), FirebirdError> {
    let payload = xar_file(bytes, "Payload")?;
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(payload)
        .read_to_end(&mut raw)
        .map_err(|e| unpack_failed(dest, &e))?;
    for entry in cpio_odc(&raw)? {
        let Some(relative) = entry
            .name
            .strip_prefix("./Versions/A/Resources/")
            .map(Path::new)
        else {
            continue;
        };
        let Some(target) = inside(dest, relative) else {
            continue;
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| unpack_failed(parent, &e))?;
        }
        match entry.mode & 0o170000 {
            0o040000 => {
                std::fs::create_dir_all(&target).map_err(|e| unpack_failed(&target, &e))?;
            }
            0o120000 => {
                let link = String::from_utf8_lossy(entry.data).into_owned();
                symlink(Path::new(&link), &target)?;
            }
            0o100000 => write_file(&target, entry.data, entry.mode & 0o777)?,
            _ => {}
        }
    }
    Ok(())
}

/// The data of the file `name` in a xar archive (uncompressed or gzip).
fn xar_file<'a>(bytes: &'a [u8], name: &str) -> Result<&'a [u8], FirebirdError> {
    let bad = |what: &str| FirebirdError::new(codes::UNPACK_FAILED, format!("pkg: {what}"));
    if bytes.len() < 28 || &bytes[..4] != b"xar!" {
        return Err(bad("not a xar archive"));
    }
    let header = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    let toc_len = u64::from_be_bytes(bytes[8..16].try_into().expect("8 bytes")) as usize;
    let toc_end = header.checked_add(toc_len).filter(|e| *e <= bytes.len());
    let toc_end = toc_end.ok_or_else(|| bad("table of contents out of range"))?;
    let mut toc = String::new();
    flate2::read::ZlibDecoder::new(&bytes[header..toc_end])
        .read_to_string(&mut toc)
        .map_err(|e| bad(&e.to_string()))?;
    let heap = toc_end;
    // Der Eintrag mit <name>…</name>: dessen <data> steht vor dem Namen.
    let marker = format!("<name>{name}</name>");
    let at = toc
        .find(&marker)
        .ok_or_else(|| bad(&format!("no {name}")))?;
    let start = toc[..at]
        .rfind("<file ")
        .ok_or_else(|| bad("broken table of contents"))?;
    let entry = &toc[start..at];
    let number = |tag: &str| -> Option<usize> {
        let open = format!("<{tag}>");
        let i = entry.find(&open)? + open.len();
        let j = entry[i..].find('<')? + i;
        entry[i..j].trim().parse().ok()
    };
    let offset = number("offset").ok_or_else(|| bad("no offset"))?;
    let length = number("length").ok_or_else(|| bad("no length"))?;
    let from = heap.checked_add(offset).ok_or_else(|| bad("offset"))?;
    let to = from
        .checked_add(length)
        .filter(|t| *t <= bytes.len())
        .ok_or_else(|| bad("data out of range"))?;
    let data = &bytes[from..to];
    if entry.contains("application/x-gzip") {
        return Err(bad(&format!(
            "{name} is compressed inside the xar (not expected)"
        )));
    }
    Ok(data)
}

struct CpioEntry<'a> {
    name: String,
    mode: u32,
    data: &'a [u8],
}

/// Entries of a cpio archive in the portable ASCII format (`070707`).
fn cpio_odc(raw: &[u8]) -> Result<Vec<CpioEntry<'_>>, FirebirdError> {
    let bad = |what: &str| FirebirdError::new(codes::UNPACK_FAILED, format!("cpio: {what}"));
    let octal = |field: &[u8]| -> Result<usize, FirebirdError> {
        let text = std::str::from_utf8(field).map_err(|_| bad("header"))?;
        usize::from_str_radix(text, 8).map_err(|_| bad("header"))
    };
    let mut entries = Vec::new();
    let mut pos = 0;
    while pos + 76 <= raw.len() {
        let header = &raw[pos..pos + 76];
        if &header[..6] != b"070707" {
            return Err(bad("unknown format"));
        }
        let mode = octal(&header[18..24])? as u32;
        let name_len = octal(&header[59..65])?;
        let size = octal(&header[65..76])?;
        let name_end = pos + 76 + name_len;
        let data_end = name_end + size;
        if name_len == 0 || data_end > raw.len() {
            return Err(bad("entry out of range"));
        }
        let name = String::from_utf8_lossy(&raw[pos + 76..name_end - 1]).into_owned();
        if name == "TRAILER!!!" {
            break;
        }
        entries.push(CpioEntry {
            name,
            mode,
            data: &raw[name_end..data_end],
        });
        pos = data_end;
    }
    Ok(entries)
}

fn write_file(target: &Path, data: &[u8], mode: u32) -> Result<(), FirebirdError> {
    let _ = std::fs::remove_file(target);
    let mut file = std::fs::File::create(target).map_err(|e| unpack_failed(target, &e))?;
    file.write_all(data)
        .map_err(|e| unpack_failed(target, &e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(target, std::fs::Permissions::from_mode(mode | 0o600));
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

fn symlink(link: &Path, target: &Path) -> Result<(), FirebirdError> {
    let _ = std::fs::remove_file(target);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(link, target).map_err(|e| unpack_failed(target, &e))
    }
    #[cfg(not(unix))]
    {
        // Unter Windows gibt es in den Paketen keine Links; sonst die Datei kopieren
        // (fehlt das Ziel noch, bleibt der Link weg).
        let source = target.parent().map(|p| p.join(link)).unwrap_or_default();
        if !source.is_file() {
            return Ok(());
        }
        std::fs::copy(&source, target)
            .map(drop)
            .map_err(|e| unpack_failed(target, &e))
    }
}

/// Folders of the package that embedded databases do not need.
const SKIPPED_DIRS: &[&str] = &[
    "bin",
    "doc",
    "examples",
    "include",
    "misc",
    "help",
    "system32",
    "udr",
    "English.lproj",
];

/// Is `relative` (inside the runtime) part of the embedded runtime?
fn embedded_part(relative: &Path) -> bool {
    let mut components = relative.components();
    let Some(Component::Normal(first)) = components.next() else {
        return false;
    };
    let first = first.to_string_lossy();
    if SKIPPED_DIRS.iter().any(|d| first.eq_ignore_ascii_case(d)) {
        return false;
    }
    let name = relative
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if name == MARKER {
        return false;
    }
    // Werkzeuge, Importbibliotheken, Sicherheitsdatenbank, Server-Dateien.
    let skipped_ext = ["exe", "bat", "pdb", "lib", "plist", "sh", "a"];
    if relative
        .extension()
        .is_some_and(|e| skipped_ext.iter().any(|s| e.eq_ignore_ascii_case(s)))
    {
        return false;
    }
    // Windows: lib/ enthält nur Importbibliotheken (fbclient_ms.lib …).
    if cfg!(windows) && first.eq_ignore_ascii_case("lib") {
        return false;
    }
    !matches!(
        name.as_str(),
        "security5.fdb"
            | "superserver"
            | "firebird.conf"
            | "fbtrace.conf"
            | "replication.conf"
            | "install.sh"
            | "readme.txt"
            | "name"
    )
}

/// The configuration of the installed runtime.
const FIREBIRD_CONF: &str = "# Written by Freya TDE (embedded runtime). / Von Freya TDE geschrieben.\n\
# SuperClassic: several processes may open the same database file\n\
# (e.g. Freya TDE's schema browser and the program).\n\
ServerMode = SuperClassic\n";

/// What [`install`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Installed {
    /// Files copied (relative to the installed folder); empty = was current.
    pub files: Vec<String>,
    /// Warnings (code, detail), e.g. `firebird_libtommath_missing`.
    pub warnings: Vec<(String, String)>,
}

/// Puts the embedded part of the runtime in `root` into `dest` (the
/// `firebird` folder next to the program), unless it is current already.
pub fn install(root: &Path, dest: &Path) -> Result<Installed, FirebirdError> {
    let version = read_marker(root).unwrap_or_default();
    let mut installed = Installed::default();
    if !version.is_empty() && read_marker(dest).as_deref() == Some(version.as_str()) {
        return Ok(installed);
    }
    let fail = |path: &Path, e: &dyn std::fmt::Display| {
        FirebirdError::new(codes::INSTALL_FAILED, format!("{}: {e}", path.display()))
    };
    let _ = std::fs::remove_dir_all(dest);
    std::fs::create_dir_all(dest).map_err(|e| fail(dest, &e))?;
    copy_tree(root, root, dest, &mut installed.files).map_err(|e| fail(dest, &e))?;
    std::fs::write(dest.join("firebird.conf"), FIREBIRD_CONF).map_err(|e| fail(dest, &e))?;
    installed.files.push("firebird.conf".into());
    if cfg!(target_os = "linux") {
        match libtommath() {
            Some(lib) => {
                let target = dest.join("lib").join("libtommath.so.1");
                std::fs::create_dir_all(dest.join("lib")).map_err(|e| fail(dest, &e))?;
                std::fs::copy(&lib, &target).map_err(|e| fail(&target, &e))?;
                installed.files.push("lib/libtommath.so.1".into());
            }
            None => installed.warnings.push((
                codes::LIBTOMMATH_MISSING.into(),
                "libtommath.so.1 not found on this system (install libtommath); the Firebird engine needs it"
                    .into(),
            )),
        }
    }
    std::fs::write(dest.join(MARKER), &version).map_err(|e| fail(dest, &e))?;
    installed.files.sort();
    Ok(installed)
}

fn copy_tree(root: &Path, dir: &Path, dest: &Path, files: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
        if !embedded_part(&relative) {
            continue;
        }
        let target = dest.join(&relative);
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            #[cfg(unix)]
            {
                let link = std::fs::read_link(&path)?;
                let _ = std::fs::remove_file(&target);
                std::os::unix::fs::symlink(link, &target)?;
            }
            #[cfg(not(unix))]
            std::fs::copy(&path, &target).map(drop)?;
        } else if kind.is_dir() {
            std::fs::create_dir_all(&target)?;
            copy_tree(root, &path, dest, files)?;
            continue;
        } else {
            std::fs::copy(&path, &target)?;
        }
        files.push(relative.to_string_lossy().replace('\\', "/"));
    }
    Ok(())
}

/// The system's `libtommath.so.1` (Linux; the official package lacks it).
fn libtommath() -> Option<PathBuf> {
    [
        "/usr/lib/libtommath.so.1",
        "/usr/lib64/libtommath.so.1",
        "/usr/lib/x86_64-linux-gnu/libtommath.so.1",
        "/usr/lib/aarch64-linux-gnu/libtommath.so.1",
        "/lib/x86_64-linux-gnu/libtommath.so.1",
        "/lib/aarch64-linux-gnu/libtommath.so.1",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
    .and_then(|p| p.canonicalize().ok())
}

/// Does the project open an embedded Firebird database (a `firebird`
/// `Connection` with `mode = Embedded`)?
pub fn needs_embedded(forms: &[tdr_core::Form]) -> bool {
    let connection = tdr_core::TypeRef::pack("firebird", "Connection");
    forms.iter().any(|form| {
        form.components.iter().any(|c| {
            c.type_ref == connection
                && c.get("mode").map(|v| &v.value)
                    == Some(&tdr_core::Value::Enum("Embedded".into()))
        })
    })
}

/// Downloads `url` (for [`ensure`]; Freya TDE's HTTP client, rustls).
pub fn download(url: &str) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(600)))
        .user_agent(concat!("freya-tde/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
    response
        .body_mut()
        .with_config()
        .limit(200 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

/// The runtime for the program `executable`: ensured in the cache and
/// installed next to it (`<folder of executable>/firebird`).
pub fn provide(
    table: &RuntimeTable,
    executable: &Path,
    fetch: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Installed, FirebirdError> {
    let system = system().ok_or_else(|| {
        FirebirdError::new(
            codes::SYSTEM_UNSUPPORTED,
            format!(
                "{}-{} has no official Firebird package",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
        )
    })?;
    let cache = cache_root().ok_or_else(|| {
        FirebirdError::new(codes::INSTALL_FAILED, "no cache folder (HOME/LOCALAPPDATA)")
    })?;
    let root = ensure(table, system, &cache, fetch)?;
    let dest = executable
        .parent()
        .map(|p| p.join(DIR))
        .unwrap_or_else(|| PathBuf::from(DIR));
    install(&root, &dest)
}

/// If started as `freya-tde --firebird-runtime <program>`: provides the
/// runtime next to `<program>` (for own scripts and release builds) and
/// returns the exit code; else `None`.
pub fn helper_main() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let i = args.iter().position(|a| a == "--firebird-runtime")?;
    let Some(program) = args.get(i + 1).map(PathBuf::from) else {
        eprintln!("freya-tde --firebird-runtime <program>");
        return Some(2);
    };
    let pack = pack_dir();
    let result = pack
        .ok_or_else(|| FirebirdError::new(codes::TABLE_INVALID, "the firebird pack was not found"))
        .and_then(|dir| RuntimeTable::load(&dir))
        .and_then(|table| provide(&table, &program, &mut download));
    Some(match result {
        Ok(installed) => {
            for (code, detail) in &installed.warnings {
                eprintln!("warning: {code}: {detail}");
            }
            println!(
                "{}: {} files",
                program.parent().unwrap_or(&program).join(DIR).display(),
                installed.files.len()
            );
            0
        }
        Err(e) => {
            eprintln!("freya-tde --firebird-runtime: {e}");
            1
        }
    })
}

/// The `firebird` pack next to the program or in the repository.
fn pack_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [
        Some(dir.join("components")),
        dir.parent().map(|p| p.join("components")),
        dir.parent().map(|p| p.join("share/freya-tde/components")),
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../components")),
    ]
    .into_iter()
    .flatten()
    .map(|d| d.join("firebird"))
    .find(|d| d.join(TABLE_FILE).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("freya-fb-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sha(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn table(kind: ArchiveKind, bytes: &[u8]) -> RuntimeTable {
        let mut systems = BTreeMap::new();
        systems.insert(
            "test".to_owned(),
            Asset {
                url: "https://example.invalid/fb".into(),
                sha256: sha(bytes),
                size: bytes.len() as u64,
                kind,
            },
        );
        RuntimeTable {
            version: "5.0.4.1812".into(),
            systems,
        }
    }

    /// A Linux-like package: tar.gz with buildroot.tar.gz → opt/firebird.
    fn linux_package() -> Vec<u8> {
        let mut inner = tar::Builder::new(Vec::new());
        let mut add = |path: &str, data: &[u8]| {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            inner.append_data(&mut header, path, data).unwrap();
        };
        add("./opt/firebird/firebird.msg", b"msg");
        add("./opt/firebird/lib/libfbclient.so.5.0.4", b"client");
        add("./opt/firebird/plugins/libEngine13.so", b"engine");
        add("./opt/firebird/bin/isql", b"tool");
        add("./opt/firebird/security5.fdb", b"secret");
        add("./opt/firebird/IPLicense.txt", b"IPL");
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_cksum();
        inner
            .append_link(
                &mut header,
                "./opt/firebird/lib/libfbclient.so",
                "libfbclient.so.5.0.4",
            )
            .unwrap();
        let inner = inner.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&inner).unwrap();
        let inner = gz.finish().unwrap();
        let mut outer = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(inner.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        outer
            .append_data(&mut header, "Firebird-5/buildroot.tar.gz", inner.as_slice())
            .unwrap();
        let outer = outer.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&outer).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn linux_package_is_checked_unpacked_and_installed() {
        let dir = temp("linux");
        let bytes = linux_package();
        let table = table(ArchiveKind::LinuxTar, &bytes);
        let mut calls = 0;
        let mut fetch = |_: &str| {
            calls += 1;
            Ok(bytes.clone())
        };
        let root = ensure(&table, "test", &dir.join("cache"), &mut fetch).unwrap();
        assert!(root.join("firebird.msg").is_file());
        assert!(
            std::fs::read_to_string(root.join("firebird.conf"))
                .unwrap()
                .contains("SuperClassic"),
            "the cache is shared by the helper and the program"
        );
        // Zweites Mal aus dem Cache, ohne Laden.
        let again = ensure(&table, "test", &dir.join("cache"), &mut fetch).unwrap();
        assert_eq!(root, again);
        assert_eq!(calls, 1);
        let dest = dir.join("target/debug/firebird");
        let installed = install(&root, &dest).unwrap();
        assert!(
            installed.files.contains(&"firebird.msg".to_owned()),
            "{installed:?}"
        );
        assert!(
            installed
                .files
                .contains(&"plugins/libEngine13.so".to_owned())
        );
        assert!(installed.files.contains(&"IPLicense.txt".to_owned()));
        assert!(!dest.join("bin/isql").exists(), "Werkzeuge nicht");
        assert!(
            !dest.join("security5.fdb").exists(),
            "Sicherheitsdatenbank nicht"
        );
        let conf = std::fs::read_to_string(dest.join("firebird.conf")).unwrap();
        assert!(conf.contains("ServerMode = SuperClassic"));
        #[cfg(unix)]
        assert_eq!(
            std::fs::read_link(dest.join("lib/libfbclient.so")).unwrap(),
            PathBuf::from("libfbclient.so.5.0.4")
        );
        // Aktuell: nichts zu tun.
        assert!(install(&root, &dest).unwrap().files.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrong_checksum_is_refused() {
        let dir = temp("checksum");
        let bytes = linux_package();
        let mut table = table(ArchiveKind::LinuxTar, &bytes);
        table.systems.get_mut("test").unwrap().sha256 = "00".repeat(32);
        let error = ensure(&table, "test", &dir, &mut |_| Ok(bytes.clone())).unwrap_err();
        assert_eq!(error.code, codes::CHECKSUM_MISMATCH);
        assert!(!dir.join("5.0.4.1812/test").exists(), "nichts im Cache");
        let error = ensure(&table, "other", &dir, &mut |_| Ok(Vec::new())).unwrap_err();
        assert_eq!(error.code, codes::SYSTEM_UNSUPPORTED);
        let error = ensure(&table, "test", &dir, &mut |_| Err("offline".into())).unwrap_err();
        assert_eq!(error.code, codes::DOWNLOAD_FAILED);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_zip_is_unpacked() {
        let dir = temp("zip");
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in [
            ("fbclient.dll", "client"),
            ("firebird.msg", "msg"),
            ("plugins/engine13.dll", "engine"),
            ("isql.exe", "tool"),
            ("icuuc63.dll", "icu"),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(data.as_bytes()).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let table = table(ArchiveKind::WindowsZip, &bytes);
        let root = ensure(&table, "test", &dir, &mut |_| Ok(bytes.clone())).unwrap();
        let dest = dir.join("out");
        install(&root, &dest).unwrap();
        assert!(dest.join("fbclient.dll").is_file());
        assert!(dest.join("icuuc63.dll").is_file());
        assert!(dest.join("plugins/engine13.dll").is_file());
        assert!(!dest.join("isql.exe").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A macOS-like pkg: xar with Firebird.pkg/Payload (gzip + cpio odc).
    #[cfg(unix)]
    fn pkg_package() -> Vec<u8> {
        let mut cpio = Vec::new();
        let mut add = |name: &str, mode: u32, data: &[u8]| {
            let name = format!("{name}\0");
            cpio.extend_from_slice(
                format!(
                    "070707{:06o}{:06o}{:06o}{:06o}{:06o}{:06o}{:06o}{:011o}{:06o}{:011o}",
                    0,
                    0,
                    mode,
                    0,
                    0,
                    1,
                    0,
                    0,
                    name.len(),
                    data.len()
                )
                .as_bytes(),
            );
            cpio.extend_from_slice(name.as_bytes());
            cpio.extend_from_slice(data);
        };
        add("./Versions/A/Resources", 0o040755, b"");
        add("./Versions/A/Resources/firebird.msg", 0o100644, b"msg");
        add(
            "./Versions/A/Resources/lib/libfbclient.dylib",
            0o100755,
            b"client",
        );
        add(
            "./Versions/A/Resources/lib/libicuuc.dylib",
            0o120755,
            b"libicuuc.71.dylib",
        );
        add("./Versions/A/Headers/ibase.h", 0o100644, b"header");
        add("TRAILER!!!", 0, b"");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&cpio).unwrap();
        let payload = gz.finish().unwrap();
        let toc = format!(
            "<?xml version=\"1.0\"?><xar><toc><file id=\"1\"><name>Firebird.pkg</name>\
             <file id=\"2\"><data><length>{0}</length><offset>0</offset><size>{0}</size>\
             <encoding style=\"application/octet-stream\"/></data><name>Payload</name></file>\
             </file></toc></xar>",
            payload.len()
        );
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(toc.as_bytes()).unwrap();
        let toc = z.finish().unwrap();
        let mut xar = Vec::new();
        xar.extend_from_slice(b"xar!");
        xar.extend_from_slice(&28u16.to_be_bytes());
        xar.extend_from_slice(&1u16.to_be_bytes());
        xar.extend_from_slice(&(toc.len() as u64).to_be_bytes());
        xar.extend_from_slice(&(toc.len() as u64 * 4).to_be_bytes());
        xar.extend_from_slice(&1u32.to_be_bytes());
        xar.extend_from_slice(&toc);
        xar.extend_from_slice(&payload);
        xar
    }

    #[test]
    #[cfg(unix)]
    fn macos_pkg_is_unpacked() {
        let dir = temp("pkg");
        let bytes = pkg_package();
        let table = table(ArchiveKind::MacosPkg, &bytes);
        let root = ensure(&table, "test", &dir, &mut |_| Ok(bytes.clone())).unwrap();
        assert!(root.join("firebird.msg").is_file());
        assert!(root.join("lib/libfbclient.dylib").is_file());
        assert!(!root.join("Headers").exists(), "nur Versions/A/Resources");
        #[cfg(unix)]
        assert_eq!(
            std::fs::read_link(root.join("lib/libicuuc.dylib")).unwrap(),
            PathBuf::from("libicuuc.71.dylib")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn table_of_the_pack() {
        let pack = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../components/firebird");
        let table = RuntimeTable::load(&pack).unwrap();
        assert!(table.version.starts_with("5."), "nur Firebird 5 und neuer");
        for system in [
            "linux-x64",
            "linux-arm64",
            "windows-x64",
            "macos-arm64",
            "macos-x64",
        ] {
            let asset = table.asset(system).unwrap();
            assert_eq!(asset.sha256.len(), 64, "{system}");
            assert!(
                asset.url.starts_with("https://github.com/FirebirdSQL/"),
                "{system}"
            );
        }
        assert!(system().is_some_and(|s| table.systems.contains_key(s)));
    }

    #[test]
    fn paths_stay_inside() {
        let dest = Path::new("/x");
        assert_eq!(
            inside(dest, Path::new("./a/b")),
            Some(PathBuf::from("/x/a/b"))
        );
        assert_eq!(inside(dest, Path::new("../etc")), None);
        assert_eq!(inside(dest, Path::new("/etc/passwd")), None);
        assert_eq!(inside(dest, Path::new(".")), None);
    }

    /// The real package of this system (`FREYA_TDE_TEST_FIREBIRD_DOWNLOAD=1`):
    /// downloaded, checked, unpacked and installed.
    #[test]
    fn real_download() {
        if std::env::var_os("FREYA_TDE_TEST_FIREBIRD_DOWNLOAD").is_none() {
            eprintln!("FREYA_TDE_TEST_FIREBIRD_DOWNLOAD not set, skipped");
            return;
        }
        let pack = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../components/firebird");
        let table = RuntimeTable::load(&pack).unwrap();
        let dir = temp("real");
        let exe = dir.join("target/debug/app");
        let cache = cache_root().unwrap();
        let root = ensure(&table, system().unwrap(), &cache, &mut download).unwrap();
        let installed = install(&root, &exe.parent().unwrap().join(DIR)).unwrap();
        let client = if cfg!(windows) {
            "fbclient.dll"
        } else if cfg!(target_os = "macos") {
            "lib/libfbclient.dylib"
        } else {
            "lib/libfbclient.so"
        };
        assert!(
            dir.join("target/debug/firebird").join(client).exists(),
            "{installed:?}"
        );
        println!(
            "installed {} files, warnings {:?}",
            installed.files.len(),
            installed.warnings
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
