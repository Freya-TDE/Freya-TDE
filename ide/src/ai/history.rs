//! Conversations of the AI kept between sessions: one per AI profile and
//! project, like `claude --resume`, so every AI goes on with its context.
//!
//! The files live only locally in the project: `<project>/.freya-tde/`
//! carries its own `.gitignore` with `*`, so nothing of it is ever committed
//! (no change to the developer's `.gitignore` needed). Files are written
//! atomically and, on Unix, readable only by the owner (they hold code and
//! internals of the project).
//!
//! ```text
//! .freya-tde/
//!   .gitignore                      *
//!   ai/<profile-key>.json           the running conversation of a profile
//!   ai/archive/<profile-key>/<n>.json   earlier ones ("Neues Gespräch")
//! ```
//!
//! *Gespräche der KI je Profil und Projekt, nur lokal im Projekt gespeichert
//! (`.freya-tde/` mit eigener `.gitignore`), damit jede KI beim nächsten
//! Öffnen mit ihrem Kontext weitermacht.*

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::message::{Message, Usage};
use super::{AiError, codes};

/// Folder of Freya TDE's local project data.
pub const DIR: &str = ".freya-tde";
/// Version of the file format.
pub const FORMAT: u32 = 1;

/// A stored conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedConversation {
    pub format: u32,
    /// Name of the AI profile it belongs to.
    pub profile: String,
    /// Seconds since 1970 (UTC).
    pub created: u64,
    pub updated: u64,
    /// Short title (the first message of the developer).
    #[serde(default)]
    pub title: String,
    /// The messages as sent to the provider.
    #[serde(default)]
    pub messages: Vec<Message>,
    #[serde(default)]
    pub usage: Usage,
    /// The text of the AI window (also tool lines), shown again on load.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub transcript: String,
    /// Session of an AI command line tool (e.g. `claude --resume <id>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_session: Option<String>,
}

impl SavedConversation {
    /// An empty conversation of `profile`, created now.
    pub fn new(profile: &str) -> Self {
        let now = now();
        Self {
            format: FORMAT,
            profile: profile.to_owned(),
            created: now,
            updated: now,
            title: String::new(),
            messages: Vec::new(),
            usage: Usage::default(),
            transcript: String::new(),
            cli_session: None,
        }
    }

    /// Nothing said yet.
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.cli_session.is_none()
    }
}

/// An earlier conversation in the archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Archived {
    pub path: PathBuf,
    pub title: String,
    pub created: u64,
    pub updated: u64,
}

/// The conversations of one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History {
    project_dir: PathBuf,
}

impl History {
    /// Conversations of the project in `project_dir` (folder of the `.ptdr`).
    pub fn new(project_dir: impl Into<PathBuf>) -> Self {
        Self {
            project_dir: project_dir.into(),
        }
    }

    /// `<project>/.freya-tde/ai`.
    pub fn dir(&self) -> PathBuf {
        self.project_dir.join(DIR).join("ai")
    }

    /// File of the running conversation of `profile`.
    pub fn file(&self, profile: &str) -> PathBuf {
        self.dir().join(format!("{}.json", profile_key(profile)))
    }

    fn archive_dir(&self, profile: &str) -> PathBuf {
        self.dir().join("archive").join(profile_key(profile))
    }

    /// The running conversation of `profile`, if one was stored.
    pub fn load(&self, profile: &str) -> Result<Option<SavedConversation>, AiError> {
        read(&self.file(profile))
    }

    /// Stores the running conversation of its profile (sets `updated`).
    pub fn save(&self, conversation: &SavedConversation) -> Result<(), AiError> {
        self.ensure()?;
        let mut conversation = conversation.clone();
        conversation.format = FORMAT;
        conversation.updated = now().max(conversation.created);
        write(&self.file(&conversation.profile), &conversation)
    }

    /// Moves the running conversation of `profile` into the archive (an
    /// empty one is just removed). Returns the archived file.
    pub fn archive(&self, profile: &str) -> Result<Option<PathBuf>, AiError> {
        let file = self.file(profile);
        let Some(saved) = read(&file)? else {
            return Ok(None);
        };
        if saved.is_empty() {
            std::fs::remove_file(&file).map_err(|e| write_failed(&file, &e))?;
            return Ok(None);
        }
        let dir = self.archive_dir(profile);
        std::fs::create_dir_all(&dir).map_err(|e| write_failed(&dir, &e))?;
        let mut target = dir.join(format!("{}.json", saved.updated));
        let mut n = 1;
        while target.exists() {
            target = dir.join(format!("{}-{n}.json", saved.updated));
            n += 1;
        }
        std::fs::rename(&file, &target).map_err(|e| write_failed(&target, &e))?;
        Ok(Some(target))
    }

    /// The archived conversations of `profile`, newest first (unreadable
    /// files are skipped).
    pub fn archived(&self, profile: &str) -> Vec<Archived> {
        let Ok(entries) = std::fs::read_dir(self.archive_dir(profile)) else {
            return Vec::new();
        };
        let mut list: Vec<Archived> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .filter_map(|path| {
                let saved = read(&path).ok().flatten()?;
                Some(Archived {
                    path,
                    title: saved.title,
                    created: saved.created,
                    updated: saved.updated,
                })
            })
            .collect();
        list.sort_by(|a, b| b.updated.cmp(&a.updated).then(b.path.cmp(&a.path)));
        list
    }

    /// Makes the archived conversation at `path` the running one of
    /// `profile`; the running one goes into the archive.
    pub fn restore(&self, profile: &str, path: &Path) -> Result<SavedConversation, AiError> {
        if path.parent() != Some(self.archive_dir(profile).as_path()) {
            return Err(AiError::new(
                codes::HISTORY_NOT_FOUND,
                format!(
                    "{} is not an archived conversation of {profile}",
                    path.display()
                ),
            ));
        }
        let mut saved = read(path)?
            .ok_or_else(|| AiError::new(codes::HISTORY_NOT_FOUND, path.display().to_string()))?;
        self.archive(profile)?;
        saved.profile = profile.to_owned();
        self.save(&saved)?;
        std::fs::remove_file(path).map_err(|e| write_failed(path, &e))?;
        Ok(saved)
    }

    /// Deletes an archived conversation of `profile`.
    pub fn delete_archived(&self, profile: &str, path: &Path) -> Result<(), AiError> {
        if path.parent() != Some(self.archive_dir(profile).as_path()) {
            return Err(AiError::new(
                codes::HISTORY_NOT_FOUND,
                path.display().to_string(),
            ));
        }
        std::fs::remove_file(path).map_err(|e| write_failed(path, &e))
    }

    /// Creates `.freya-tde/` with its `.gitignore` and the `ai` folder.
    pub fn ensure(&self) -> Result<(), AiError> {
        ensure_local_dir(&self.project_dir)?;
        let dir = self.dir();
        std::fs::create_dir_all(&dir).map_err(|e| write_failed(&dir, &e))?;
        Ok(())
    }
}

/// Creates `<project>/.freya-tde/` (owner only on Unix) with a `.gitignore`
/// that ignores everything in it; returns the folder.
pub fn ensure_local_dir(project_dir: &Path) -> Result<PathBuf, AiError> {
    let dir = project_dir.join(DIR);
    std::fs::create_dir_all(&dir).map_err(|e| write_failed(&dir, &e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let ignore = dir.join(".gitignore");
    if !ignore.exists() {
        std::fs::write(
            &ignore,
            "# Local data of Freya TDE (AI conversations); never committed.\n*\n",
        )
        .map_err(|e| write_failed(&ignore, &e))?;
    }
    Ok(dir)
}

/// File name of a profile: readable part plus a short checksum of the exact
/// name (two profiles never share a file, any name is a valid file name).
pub fn profile_key(profile: &str) -> String {
    let mut readable: String = profile
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    readable = readable
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    readable.truncate(40);
    let hash = Sha256::digest(profile.as_bytes());
    let short: String = hash[..4].iter().map(|b| format!("{b:02x}")).collect();
    if readable.is_empty() {
        short
    } else {
        format!("{readable}-{short}")
    }
}

/// Title of a conversation from the developer's first message.
pub fn title_of(text: &str) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    let mut title: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        title.push('…');
    }
    title
}

/// Seconds since 1970 (UTC).
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `YYYY-MM-DD HH:MM` (UTC) of a time from [`now`].
pub fn format_time(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    // Tage seit 1970 in ein Datum (Howard Hinnant, civil_from_days).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60
    )
}

fn read(file: &Path) -> Result<Option<SavedConversation>, AiError> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(AiError::new(
                codes::HISTORY_UNREADABLE,
                format!("{}: {e}", file.display()),
            ));
        }
    };
    let saved: SavedConversation = serde_json::from_str(&text).map_err(|e| {
        AiError::new(
            codes::HISTORY_UNREADABLE,
            format!("{}: {e}", file.display()),
        )
    })?;
    if saved.format > FORMAT {
        return Err(AiError::new(
            codes::HISTORY_UNREADABLE,
            format!(
                "{}: format {} is newer than this Freya TDE ({FORMAT})",
                file.display(),
                saved.format
            ),
        ));
    }
    Ok(Some(saved))
}

/// Writes atomically (temporary file, then rename), owner only on Unix.
fn write(file: &Path, saved: &SavedConversation) -> Result<(), AiError> {
    let text = serde_json::to_string_pretty(saved).map_err(|e| write_failed(file, &e))?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| write_failed(&tmp, &e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| write_failed(&tmp, &e))?;
    }
    std::fs::rename(&tmp, file).map_err(|e| write_failed(file, &e))
}

fn write_failed(path: &Path, e: &dyn std::fmt::Display) -> AiError {
    AiError::new(
        codes::HISTORY_WRITE_FAILED,
        format!("{}: {e}", path.display()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("freya-history-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn talk(profile: &str, text: &str) -> SavedConversation {
        let mut saved = SavedConversation::new(profile);
        saved.title = title_of(text);
        saved.messages = vec![Message::user(text), Message::assistant("Gern.")];
        saved.transcript = format!("Du: {text}\nKI: Gern.");
        saved
    }

    #[test]
    fn save_and_load_per_profile() {
        let dir = temp("save");
        let history = History::new(&dir);
        assert_eq!(history.load("Claude").unwrap(), None);
        history.save(&talk("Claude", "Hallo Claude")).unwrap();
        history.save(&talk("Ollama lokal", "Hallo Ollama")).unwrap();
        let claude = history.load("Claude").unwrap().unwrap();
        assert_eq!(claude.title, "Hallo Claude");
        assert_eq!(claude.messages.len(), 2);
        assert_eq!(
            history.load("Ollama lokal").unwrap().unwrap().title,
            "Hallo Ollama"
        );
        assert_ne!(history.file("Claude"), history.file("claude"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_folder_is_ignored_by_git() {
        let dir = temp("ignore");
        History::new(&dir).save(&talk("Claude", "x")).unwrap();
        let ignore = std::fs::read_to_string(dir.join(DIR).join(".gitignore")).unwrap();
        assert!(ignore.lines().any(|l| l == "*"), "{ignore}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(History::new(&dir).file("Claude"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // git sieht nichts davon (wenn git da ist).
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(&dir)
                .output()
        };
        if git(&["init", "-q"]).is_ok_and(|o| o.status.success()) {
            let status = git(&["status", "--porcelain", "--untracked-files=all"]).unwrap();
            assert_eq!(String::from_utf8_lossy(&status.stdout), "");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn archive_and_restore() {
        let dir = temp("archive");
        let history = History::new(&dir);
        history.save(&talk("Claude", "erstes Gespräch")).unwrap();
        let first = history.archive("Claude").unwrap().unwrap();
        assert_eq!(history.load("Claude").unwrap(), None);
        history.save(&talk("Claude", "zweites Gespräch")).unwrap();
        let list = history.archived("Claude");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "erstes Gespräch");
        assert_eq!(list[0].path, first);
        let restored = history.restore("Claude", &first).unwrap();
        assert_eq!(restored.title, "erstes Gespräch");
        assert_eq!(
            history.load("Claude").unwrap().unwrap().title,
            "erstes Gespräch"
        );
        let list = history.archived("Claude");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "zweites Gespräch");
        // Fremde Pfade werden nicht angefasst.
        assert_eq!(
            history
                .restore("Claude", &dir.join("anything.json"))
                .unwrap_err()
                .code,
            codes::HISTORY_NOT_FOUND
        );
        history.delete_archived("Claude", &list[0].path).unwrap();
        assert!(history.archived("Claude").is_empty());
        // Ein leeres Gespräch landet nicht im Archiv.
        history.save(&SavedConversation::new("Leer")).unwrap();
        assert_eq!(history.archive("Leer").unwrap(), None);
        assert!(!history.file("Leer").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_or_newer_files_are_errors() {
        let dir = temp("broken");
        let history = History::new(&dir);
        history.ensure().unwrap();
        std::fs::write(history.file("A"), "{ kaputt").unwrap();
        assert_eq!(
            history.load("A").unwrap_err().code,
            codes::HISTORY_UNREADABLE
        );
        let mut newer = talk("B", "x");
        newer.format = FORMAT + 1;
        std::fs::write(history.file("B"), serde_json::to_string(&newer).unwrap()).unwrap();
        assert_eq!(
            history.load("B").unwrap_err().code,
            codes::HISTORY_UNREADABLE
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keys_titles_and_times() {
        assert!(profile_key("Claude Opus").starts_with("claude-opus-"));
        assert_eq!(profile_key("Ü ö").len(), 8, "{}", profile_key("Ü ö"));
        assert_eq!(
            title_of("\n  Füge einen Knopf hinzu\nmehr"),
            "Füge einen Knopf hinzu"
        );
        assert_eq!(title_of(&"x".repeat(80)).chars().count(), 61);
        assert_eq!(format_time(0), "1970-01-01 00:00");
        assert_eq!(format_time(1_798_502_400 + 3_661), "2026-12-29 01:01");
    }
}
