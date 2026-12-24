use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::Duration,
};

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn path_error(action: &str, path: &Path, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("{action} {}: {error}", path.display()),
    )
}

pub fn validate_name(input: &str) -> io::Result<String> {
    // Whitespace around a name is trimmed, but Windows-ambiguous endings are rejected.
    if input.chars().any(char::is_control) {
        return Err(invalid("Profile names cannot contain control characters."));
    }
    if input.ends_with(['.', ' ']) {
        return Err(invalid("Profile names cannot end in a dot or space."));
    }
    let name = input.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.starts_with(".qswitch-txn-")
        || name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
    {
        return Err(invalid(
            "Use a nonempty profile name without control characters or <>:\"/\\|?*.",
        ));
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || ["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|s| {
                matches!(
                    s,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
    {
        return Err(invalid("That profile name is reserved by Windows."));
    }
    if name.encode_utf16().count() > 100 {
        return Err(invalid("Use at most 100 characters for a profile name."));
    }
    Ok(name.to_owned())
}

pub fn retry<T>(mut action: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for attempt in 0..10 {
        match action() {
            Ok(value) => return Ok(value),
            Err(error)
                if attempt < 9
                    && (matches!(
                        error.kind(),
                        io::ErrorKind::PermissionDenied | io::ErrorKind::WouldBlock
                    ) || matches!(error.raw_os_error(), Some(32 | 33))) =>
            {
                log::debug!("filesystem.retry attempt={} error={error}", attempt + 1);
                thread::sleep(Duration::from_millis(200))
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}

fn metadata(path: &Path) -> io::Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path).map_err(|e| path_error("Cannot inspect", path, e))?;
    use std::os::windows::fs::MetadataExt;
    if meta.file_attributes() & 0x400 != 0 {
        return Err(invalid(format!(
            "Refusing a reparse point: {}",
            path.display()
        )));
    }
    Ok(meta)
}

fn check_tree(path: &Path) -> io::Result<()> {
    if !metadata(path)?.is_dir() {
        return Err(invalid(format!("Not a session folder: {}", path.display())));
    }
    for entry in fs::read_dir(path).map_err(|e| path_error("Cannot list", path, e))? {
        let entry = entry?;
        let meta = metadata(&entry.path())?;
        if meta.is_dir() {
            check_tree(&entry.path())?;
        } else if !meta.is_file() {
            return Err(invalid("Session contains an unsupported file type."));
        }
    }
    Ok(())
}

fn copy_tree(source: &Path, target: &Path) -> io::Result<()> {
    for entry in fs::read_dir(source).map_err(|e| path_error("Cannot list", source, e))? {
        let entry = entry?;
        let from = entry.path();
        let to = target.join(entry.file_name());
        if metadata(&from)?.is_dir() {
            fs::create_dir(&to)
                .map_err(|e| path_error("Cannot create session directory", &to, e))?;
            copy_tree(&from, &to)?;
        } else {
            retry(|| fs::copy(&from, &to)).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!("Cannot copy {} to {}: {e}", from.display(), to.display()),
                )
            })?;
        }
    }
    Ok(())
}

pub fn remove_tree(path: &Path) -> io::Result<()> {
    log::debug!("filesystem.remove.begin path={}", path.display());
    if !path.try_exists()? {
        return Ok(());
    }
    check_tree(path)?;
    retry(|| fs::remove_dir_all(path))
        .map_err(|e| path_error("Cannot remove session directory", path, e))?;
    log::debug!("filesystem.remove.complete path={}", path.display());
    Ok(())
}

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temporary(parent: &Path) -> io::Result<PathBuf> {
    loop {
        // The reserved prefix keeps interrupted transactions out of the profile list.
        let name = format!(
            ".qswitch-txn-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = parent.join(name);
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(path_error(
                    "Cannot create temporary session directory",
                    &path,
                    e,
                ));
            }
        }
    }
}

fn replace_tree(source: &Path, target: &Path) -> io::Result<()> {
    log::debug!(
        "session.validate source={} target={}",
        source.display(),
        target.display()
    );
    check_tree(source).map_err(|e| io::Error::new(e.kind(), format!("Cannot read session {}: {e}. Run Riot Client and log in with Stay signed in checked.", source.display())))?;
    let parent = target
        .parent()
        .ok_or_else(|| invalid("Missing target parent."))?;
    fs::create_dir_all(parent)
        .map_err(|e| path_error("Cannot create session storage", parent, e))?;
    // Canonical paths also catch roots supplied through junctions.
    let source_real = fs::canonicalize(source)
        .map_err(|e| path_error("Cannot resolve session directory", source, e))?;
    let target_real = fs::canonicalize(parent)
        .map_err(|e| path_error("Cannot resolve session storage", parent, e))?
        .join(
            target
                .file_name()
                .ok_or_else(|| invalid("Missing target name."))?,
        );
    if source_real.starts_with(&target_real) || target_real.starts_with(&source_real) {
        return Err(invalid("Session source and target must not overlap."));
    }
    let staging = temporary(parent)?;
    log::debug!(
        "session.copy.begin source={} staging={}",
        source.display(),
        staging.display()
    );
    if let Err(error) = copy_tree(source, &staging) {
        log::error!("session.copy.failed error={error}");
        let cleanup = remove_tree(&staging);
        return Err(io::Error::new(
            error.kind(),
            format!("Session copy failed: {error}; staging cleanup: {cleanup:?}"),
        ));
    }
    log::debug!("session.copy.complete target={}", target.display());
    let old = if target.try_exists()? {
        check_tree(target)?;
        let old = temporary(parent)?;
        fs::remove_dir(&old)?;
        if let Err(error) = retry(|| fs::rename(target, &old)) {
            log::error!(
                "session.replace.failed target={} error={error}",
                target.display()
            );
            let _ = remove_tree(&staging);
            return Err(path_error(
                "Cannot move previous session aside",
                target,
                error,
            ));
        }
        log::debug!("session.previous.retained path={}", old.display());
        Some(old)
    } else {
        None
    };
    if let Err(error) = retry(|| fs::rename(&staging, target)) {
        log::error!(
            "session.install.failed target={} error={error}",
            target.display()
        );
        let rollback = old.as_ref().map(|old| retry(|| fs::rename(old, target)));
        log::warn!("session.rollback result={rollback:?}");
        let _ = remove_tree(&staging);
        return Err(io::Error::new(
            error.kind(),
            format!(
                "Could not replace session: {error}. Restore result: {rollback:?}. Previous data retained at {old:?}."
            ),
        ));
    }
    log::debug!("session.install.complete target={}", target.display());
    if let Some(old) = old {
        remove_tree(&old).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "Session saved, but old session cleanup failed at {}: {e}",
                    old.display()
                ),
            )
        })?;
    }
    log::debug!("session.replace.complete target={}", target.display());
    Ok(())
}

#[derive(Clone)]
pub struct Store {
    pub root: PathBuf,
    pub active: PathBuf,
}

impl Store {
    pub fn new(root: PathBuf, active: PathBuf) -> Self {
        Self { root, active }
    }
    pub fn list(&self) -> io::Result<Vec<String>> {
        if !self.root.try_exists()? {
            return Ok(vec![]);
        }
        metadata(&self.root)?;
        let mut names = vec![];
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(".qswitch-txn-") {
                continue;
            }
            if metadata(&entry.path())?.is_dir() {
                validate_name(&name)?;
                names.push(name);
            }
        }
        names.sort_by_key(|s| s.to_lowercase());
        Ok(names)
    }
    pub fn existing(&self, name: &str) -> io::Result<Option<String>> {
        let name = validate_name(name)?;
        Ok(self
            .list()?
            .into_iter()
            .find(|n| n.to_uppercase() == name.to_uppercase()))
    }
    pub fn profile(&self, name: &str) -> io::Result<PathBuf> {
        let name = self.existing(name)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Saved profile is missing. Refresh the profile list.",
            )
        })?;
        let path = self.root.join(name);
        check_tree(&path)?;
        Ok(path)
    }
    pub fn save(&self, name: &str, overwrite: bool) -> io::Result<()> {
        let name = validate_name(name)?;
        let existing = self.existing(&name)?;
        if existing.is_some() && !overwrite {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Profile already exists; confirm before overwriting.",
            ));
        }
        replace_tree(&self.active, &self.root.join(existing.unwrap_or(name)))
    }
    pub fn swap_in(&self, name: &str) -> io::Result<()> {
        replace_tree(&self.profile(name)?, &self.active)
    }
    pub fn backup(&self, name: &str) -> io::Result<()> {
        replace_tree(&self.active, &self.profile(name)?)
    }
    pub fn delete(&self, name: &str) -> io::Result<()> {
        remove_tree(&self.profile(name)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (tempfile::TempDir, Store) {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().join("Profiles"), temp.path().join("Data"));
        fs::create_dir_all(store.active.join("nested")).unwrap();
        fs::write(store.active.join("nested/session"), "fixture-a").unwrap();
        (temp, store)
    }
    #[test]
    fn names() {
        for name in ["Main", " account", "Account B", "名前", "COM10"] {
            assert!(validate_name(name).is_ok(), "{name}");
        }
        for name in [
            "", " ", ".", "..", "a/b", "a\\b", "a:b", "a*", "a?", "a\"", "a<", "a>", "a|", "a\n",
            "a.", "a ", "CON", "prn.txt", "AUX", "NUL", "COM1", "com9.dat", "LPT1", "LPT9", "COM¹",
        ] {
            assert!(validate_name(name).is_err(), "{name}");
        }
        assert_eq!(validate_name("  Main").unwrap(), "Main");
    }
    #[test]
    fn session_lifecycle() {
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        assert_eq!(store.existing("MAIN").unwrap(), Some("Main".into()));
        fs::write(store.active.join("nested/session"), "fixture-b").unwrap();
        assert!(store.save("main", false).is_err());
        assert_eq!(
            fs::read_to_string(store.root.join("Main/nested/session")).unwrap(),
            "fixture-a"
        );
        store.save("MAIN", true).unwrap();
        assert_eq!(store.list().unwrap(), vec!["Main"]);
        fs::write(store.active.join("stale"), "stale").unwrap();
        store.swap_in("main").unwrap();
        assert!(!store.active.join("stale").exists());
        fs::write(store.active.join("nested/session"), "fixture-c").unwrap();
        store.backup("Main").unwrap();
        assert_eq!(
            fs::read_to_string(store.root.join("Main/nested/session")).unwrap(),
            "fixture-c"
        );
        store.delete("Main").unwrap();
        assert!(store.active.join("nested/session").exists());
        assert!(store.list().unwrap().is_empty());
    }
    #[test]
    fn missing_source_preserves_data() {
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        assert!(store.swap_in("missing").is_err());
        assert!(store.active.join("nested/session").exists());
        remove_tree(&store.active).unwrap();
        let error = store.save("Main", true).unwrap_err().to_string();
        assert!(error.contains("Cannot read session"));
        assert!(error.contains(&store.active.display().to_string()));
        assert!(store.backup("Main").is_err());
        assert!(store.root.join("Main/nested/session").exists());
        assert!(store.save("Other", false).is_err());
        assert!(!store.root.join("Other").exists());
    }
    #[test]
    fn overlapping_roots_are_refused() {
        let (_temp, store) = setup();
        assert!(replace_tree(&store.active, &store.active.join("child")).is_err());
        assert!(store.active.join("nested/session").exists());
    }

    #[test]
    fn backup_updates_only_the_selected_profile() {
        let (_temp, store) = setup();
        store.save("A", false).unwrap();
        store.save("B", false).unwrap();
        fs::write(store.active.join("nested/session"), "updated-a").unwrap();
        store.backup("A").unwrap();
        assert_eq!(
            fs::read_to_string(store.root.join("B/nested/session")).unwrap(),
            "fixture-a"
        );
        remove_tree(&store.active).unwrap();
        assert_eq!(store.list().unwrap(), vec!["A", "B"]);
        assert_eq!(
            fs::read_to_string(store.root.join("A/nested/session")).unwrap(),
            "updated-a"
        );
    }

    #[test]
    fn locked_source_preserves_backup_and_active_session() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        fs::write(store.active.join("nested/session"), "new-session").unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(store.active.join("nested/session"))
            .unwrap();
        let error = store.save("Main", true).unwrap_err().to_string();
        assert!(error.contains("Cannot copy"));
        assert!(
            error.contains(
                &store
                    .active
                    .join("nested")
                    .join("session")
                    .display()
                    .to_string()
            )
        );
        assert_eq!(
            fs::read_to_string(store.root.join("Main/nested/session")).unwrap(),
            "fixture-a"
        );
        drop(lock);
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(store.root.join("Main/nested/session"))
            .unwrap();
        assert!(store.swap_in("Main").is_err());
        assert_eq!(
            fs::read_to_string(store.active.join("nested/session")).unwrap(),
            "new-session"
        );
        drop(lock);
        assert_eq!(fs::read_dir(&store.root).unwrap().count(), 1);
    }

    #[test]
    fn locked_target_refuses_replacement_without_losing_backup() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        fs::write(store.active.join("nested/session"), "new-session").unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .custom_flags(0x02000000)
            .open(store.root.join("Main"))
            .unwrap();
        assert!(store.save("Main", true).is_err());
        drop(lock);
        assert_eq!(
            fs::read_to_string(store.root.join("Main/nested/session")).unwrap(),
            "fixture-a"
        );
    }
}
