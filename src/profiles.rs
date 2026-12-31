use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

const AVATAR_LIMIT: u64 = 2 * 1024 * 1024;
const FRIEND_ICON_CACHE_LIMIT: u64 = 256 * 1024;
static FRIEND_ICON_CACHE_LOCK: Mutex<()> = Mutex::new(());

fn validate_avatar(bytes: &[u8]) -> io::Result<()> {
    if bytes.len() as u64 > AVATAR_LIMIT {
        return Err(invalid("Avatar image is too large."));
    }
    let mut reader =
        image::ImageReader::with_format(io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(512);
    limits.max_image_height = Some(512);
    limits.max_alloc = Some(4 * 1024 * 1024);
    reader.limits(limits);
    reader
        .decode()
        .map_err(|_| invalid("Avatar is not a valid, bounded PNG image."))?;
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("Avatar cache has no parent."))?;
    fs::create_dir_all(parent)?;
    let staging = temporary(parent)?;
    let file = staging.join("value");
    let result = (|| {
        fs::write(&file, bytes)?;
        retry(|| fs::rename(&file, path))
    })();
    let cleanup = remove_tree(&staging);
    result?;
    cleanup
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn path_error(action: &str, path: &Path, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("{action} {}: {error}", path.display()),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Favourite {
    pub name: String,
    /// Profile the friend was favourited from; `None` for legacy plain-name lines.
    pub profile: Option<String>,
}

fn validate_friend(input: &str) -> io::Result<String> {
    if input.chars().any(char::is_control) {
        return Err(invalid("Friend names cannot contain control characters."));
    }
    let name = input.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(invalid("Friend names must be 1 to 120 characters."));
    }
    Ok(name.to_owned())
}

pub fn validate_note(input: &str) -> io::Result<String> {
    if input.chars().any(char::is_control) {
        return Err(invalid("Profile notes cannot contain control characters."));
    }
    let note = input.trim();
    if note.chars().count() > 80 {
        return Err(invalid("Profile notes must be 80 characters or fewer."));
    }
    Ok(note.to_owned())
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
const SESSION_TRANSACTION_PREFIX: &str = ".qswitch-txn-replace-";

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

fn session_transaction(target: &Path) -> io::Result<PathBuf> {
    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("Missing session folder name."))?;
    Ok(target.with_file_name(format!("{SESSION_TRANSACTION_PREFIX}{name}")))
}

fn recover_session(
    transaction: &Path,
    target: &Path,
    before_restore: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    match fs::symlink_metadata(transaction) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => {
            result?;
        }
    }
    // Validate the transaction before moving or cleaning any of its contents.
    check_tree(transaction)?;
    for entry in fs::read_dir(transaction)? {
        let entry = entry?;
        if !matches!(entry.file_name().to_str(), Some("new" | "previous"))
            || !entry.file_type()?.is_dir()
        {
            return Err(invalid("Session transaction contains unexpected files."));
        }
    }
    let previous = transaction.join("previous");
    if previous.try_exists()? {
        let staged = transaction.join("new").try_exists()?;
        let installed = match fs::symlink_metadata(target) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            result => {
                result?;
                true
            }
        };
        match (staged, installed) {
            (true, false) => {
                check_tree(&previous)?;
                before_restore()?;
                retry(|| fs::rename(&previous, target))?;
                log::info!("session.recovered target={}", target.display());
            }
            (false, true) => check_tree(target)?,
            _ => {
                return Err(io::Error::other(format!(
                    "Cannot safely recover {}. Previous session retained at {}.",
                    target.display(),
                    previous.display()
                )));
            }
        }
    }
    remove_tree(transaction)
}

pub fn require_saved_login(session: &Path) -> io::Result<()> {
    match crate::chat::has_saved_login(session) {
        Ok(true) => Ok(()),
        Ok(false) => Err(invalid(
            "No saved login found. Tick Stay signed in when signing in to Riot Client, then try again.",
        )),
        Err(error) => Err(io::Error::new(
            error.kind(),
            format!("Could not read the saved Riot login. {error}"),
        )),
    }
}

fn replace_tree(
    source: &Path,
    target: &Path,
    validate: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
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
    let transaction = session_transaction(target)?;
    let staging = transaction.join("new");
    let old = transaction.join("previous");
    if target.try_exists()? {
        check_tree(target)?;
    }
    fs::create_dir(&transaction)
        .map_err(|error| path_error("Cannot begin session transaction", &transaction, error))?;
    log::debug!(
        "session.copy.begin source={} staging={}",
        source.display(),
        staging.display()
    );
    if let Err(error) = fs::create_dir(&staging).and_then(|()| copy_tree(source, &staging)) {
        log::error!("session.copy.failed error={error}");
        let cleanup = remove_tree(&transaction);
        return Err(io::Error::new(
            error.kind(),
            format!("Session copy failed: {error}; staging cleanup: {cleanup:?}"),
        ));
    }
    if let Err(error) = validate(&staging) {
        remove_tree(&transaction)?;
        return Err(error);
    }
    log::debug!("session.copy.complete target={}", target.display());
    let had_previous = target.try_exists()?;
    if had_previous {
        if let Err(error) = retry(|| fs::rename(target, &old)) {
            log::error!(
                "session.replace.failed target={} error={error}",
                target.display()
            );
            let _ = remove_tree(&transaction);
            return Err(path_error(
                "Cannot move previous session aside",
                target,
                error,
            ));
        }
        log::debug!("session.previous.retained path={}", old.display());
    }
    if let Err(error) = retry(|| fs::rename(&staging, target)) {
        log::error!(
            "session.install.failed target={} error={error}",
            target.display()
        );
        let rollback = if had_previous {
            retry(|| fs::rename(&old, target))
        } else {
            Ok(())
        };
        log::warn!("session.rollback result={rollback:?}");
        if rollback.is_ok() {
            let _ = remove_tree(&transaction);
        }
        return Err(io::Error::new(
            error.kind(),
            format!(
                "Could not replace session: {error}. Restore result: {rollback:?}. Previous data retained at {old:?}."
            ),
        ));
    }
    log::debug!("session.install.complete target={}", target.display());
    remove_tree(&transaction).map_err(|e| {
        path_error(
            "Session saved, but transaction cleanup failed at",
            &transaction,
            e,
        )
    })?;
    log::debug!("session.replace.complete target={}", target.display());
    Ok(())
}

#[derive(Clone)]
pub struct Store {
    pub root: PathBuf,
    pub active: PathBuf,
}

impl Store {
    pub fn recover_sessions(
        &self,
        before_active_restore: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        if self.root.try_exists()? {
            metadata(&self.root)?;
            for entry in fs::read_dir(&self.root)? {
                let entry = entry?;
                let file_name = entry.file_name();
                let Some(name) = file_name
                    .to_str()
                    .and_then(|name| name.strip_prefix(SESSION_TRANSACTION_PREFIX))
                else {
                    continue;
                };
                if validate_name(name)? != name {
                    return Err(invalid("Invalid saved profile transaction name."));
                }
                recover_session(&entry.path(), &self.root.join(name), || Ok(()))?;
            }
        }
        recover_session(
            &session_transaction(&self.active)?,
            &self.active,
            before_active_restore,
        )
    }

    pub fn new(root: PathBuf, active: PathBuf) -> Self {
        Self { root, active }
    }

    fn avatar_root(&self) -> io::Result<PathBuf> {
        Ok(self
            .root
            .parent()
            .ok_or_else(|| invalid("Profile storage has no parent."))?
            .join("Avatars"))
    }

    pub fn cached_icon(&self, icon: u32) -> io::Result<Option<Vec<u8>>> {
        let path = self
            .avatar_root()?
            .join("images")
            .join(format!("{icon}.png"));
        if !path.try_exists()? {
            return Ok(None);
        }
        let meta = metadata(&path)?;
        if !meta.is_file() || meta.len() > AVATAR_LIMIT {
            return Ok(None);
        }
        let bytes = fs::read(path)?;
        Ok(validate_avatar(&bytes).is_ok().then_some(bytes))
    }

    pub fn cache_icon(&self, icon: u32, bytes: &[u8]) -> io::Result<()> {
        validate_avatar(bytes)?;
        write_atomic(
            &self
                .avatar_root()?
                .join("images")
                .join(format!("{icon}.png")),
            bytes,
        )
    }

    pub fn friend_icons(&self) -> io::Result<HashMap<(String, String), u32>> {
        let path = self.avatar_root()?.join("friends.txt");
        if !path.try_exists()? {
            return Ok(HashMap::new());
        }
        let meta = metadata(&path)?;
        if !meta.is_file() || meta.len() > FRIEND_ICON_CACHE_LIMIT {
            return Err(invalid("Invalid favourite icon cache."));
        }
        let mut icons = HashMap::new();
        for line in fs::read_to_string(path)?
            .lines()
            .filter(|line| !line.is_empty())
        {
            let fields = line.split('\t').collect::<Vec<_>>();
            if fields.len() != 3 {
                return Err(invalid("Invalid favourite icon cache."));
            }
            let source = validate_name(fields[0])?.to_lowercase();
            let friend = validate_friend(fields[1])?.to_lowercase();
            let id = fields[2]
                .parse::<u32>()
                .map_err(|_| invalid("Invalid cached friend icon ID."))?;
            icons.insert((source, friend), id);
        }
        Ok(icons)
    }

    pub fn cache_friend_icons(&self, updates: &HashMap<(String, String), u32>) -> io::Result<()> {
        // Image downloads can finish on different workers; merge without losing other completions.
        let _guard = FRIEND_ICON_CACHE_LOCK
            .lock()
            .map_err(|_| invalid("Favourite icon cache is unavailable."))?;
        let mut icons = self.friend_icons()?;
        for ((source, friend), id) in updates {
            icons.insert(
                (
                    validate_name(source)?.to_lowercase(),
                    validate_friend(friend)?.to_lowercase(),
                ),
                *id,
            );
        }
        let mut lines = icons
            .into_iter()
            .map(|((source, friend), id)| format!("{source}\t{friend}\t{id}"))
            .collect::<Vec<_>>();
        lines.sort();
        let bytes = lines.join("\n");
        if bytes.len() as u64 > FRIEND_ICON_CACHE_LIMIT {
            return Err(invalid("Favourite icon cache is too large."));
        }
        write_atomic(&self.avatar_root()?.join("friends.txt"), bytes.as_bytes())
    }

    pub fn set_avatar(&self, name: &str, icon: u32, bytes: &[u8]) -> io::Result<()> {
        let name = self
            .existing(name)?
            .ok_or_else(|| invalid("Cannot attach an avatar to a missing profile."))?;
        self.cache_icon(icon, bytes)?;
        let root = self.avatar_root()?;
        write_atomic(
            &root.join(format!("{name}.icon")),
            icon.to_string().as_bytes(),
        )
    }

    pub fn clear_avatar(&self, name: &str) -> io::Result<()> {
        let name = validate_name(name)?;
        let path = self.avatar_root()?.join(format!("{name}.icon"));
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub fn avatar_path(&self, name: &str) -> io::Result<Option<PathBuf>> {
        let name = validate_name(name)?;
        let root = self.avatar_root()?;
        let mapping = root.join(format!("{name}.icon"));
        if !mapping.try_exists()? {
            return Ok(None);
        }
        if metadata(&mapping)?.len() > 16 {
            return Err(invalid("Invalid cached avatar ID."));
        }
        let icon = fs::read_to_string(mapping)?
            .trim()
            .parse::<u32>()
            .map_err(|_| invalid("Invalid cached avatar ID."))?;
        let path = root.join("images").join(format!("{icon}.png"));
        if path.try_exists()? && metadata(&path)?.is_file() {
            Ok(Some(path))
        } else {
            Ok(None)
        }
    }

    fn levels_root(&self) -> io::Result<PathBuf> {
        Ok(self
            .root
            .parent()
            .ok_or_else(|| invalid("Profile storage has no parent."))?
            .join("Levels"))
    }

    fn league_level_path(&self, name: &str) -> io::Result<PathBuf> {
        let name = validate_name(name)?;
        Ok(self.levels_root()?.join(format!("{name}.league")))
    }

    pub fn league_level(&self, name: &str) -> io::Result<Option<u32>> {
        let path = self.league_level_path(name)?;
        if !path.try_exists()? {
            return Ok(None);
        }
        let meta = metadata(&path)?;
        if !meta.is_file() || meta.len() > 16 {
            return Err(invalid("Invalid cached League level."));
        }
        let level = fs::read_to_string(&path)?
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|level| *level > 0)
            .ok_or_else(|| invalid("Invalid cached League level."))?;
        Ok(Some(level))
    }

    pub fn set_league_level(&self, name: &str, level: u32) -> io::Result<()> {
        let name = self
            .existing(name)?
            .ok_or_else(|| invalid("Cannot attach a level to a missing profile."))?;
        if level == 0 {
            return Err(invalid("Invalid League level."));
        }
        let path = self.league_level_path(&name)?;
        write_atomic(&path, level.to_string().as_bytes())
    }

    fn notes_root(&self) -> io::Result<PathBuf> {
        Ok(self
            .root
            .parent()
            .ok_or_else(|| invalid("Profile storage has no parent."))?
            .join("Notes"))
    }

    fn profile_note_path(&self, name: &str) -> io::Result<PathBuf> {
        let name = validate_name(name)?;
        Ok(self.notes_root()?.join(format!("{name}.note")))
    }

    pub fn profile_note(&self, name: &str) -> io::Result<Option<String>> {
        let path = self.profile_note_path(name)?;
        if !path.try_exists()? {
            return Ok(None);
        }
        let meta = metadata(&path)?;
        if !meta.is_file() || meta.len() > 1024 {
            return Err(invalid("Invalid cached profile note."));
        }
        let note = validate_note(&fs::read_to_string(&path)?)?;
        Ok((!note.is_empty()).then_some(note))
    }

    pub fn set_profile_note(&self, name: &str, note: &str) -> io::Result<()> {
        let name = self
            .existing(name)?
            .ok_or_else(|| invalid("Cannot attach a note to a missing profile."))?;
        let note = validate_note(note)?;
        if note.is_empty() {
            return self.clear_profile_note(&name);
        }
        write_atomic(&self.profile_note_path(&name)?, note.as_bytes())
    }

    pub fn clear_profile_note(&self, name: &str) -> io::Result<()> {
        let path = self.profile_note_path(name)?;
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn league_rank_path(&self, name: &str) -> io::Result<PathBuf> {
        let name = validate_name(name)?;
        Ok(self.levels_root()?.join(format!("{name}.rank")))
    }

    pub fn league_rank(&self, name: &str) -> io::Result<Option<String>> {
        let path = self.league_rank_path(name)?;
        if !path.try_exists()? {
            return Ok(None);
        }
        let meta = metadata(&path)?;
        if !meta.is_file() || meta.len() > 32 {
            return Err(invalid("Invalid cached League rank."));
        }
        let rank = fs::read_to_string(&path)?.trim().to_owned();
        if rank.is_empty()
            || rank.len() > 32
            || !rank.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ')
        {
            return Err(invalid("Invalid cached League rank."));
        }
        Ok(Some(rank))
    }

    pub fn set_league_rank(&self, name: &str, rank: &str) -> io::Result<()> {
        let name = self
            .existing(name)?
            .ok_or_else(|| invalid("Cannot attach a rank to a missing profile."))?;
        if rank.is_empty()
            || rank.len() > 32
            || !rank.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ')
        {
            return Err(invalid("Invalid League rank."));
        }
        write_atomic(&self.league_rank_path(&name)?, rank.as_bytes())
    }

    pub fn clear_league_rank(&self, name: &str) -> io::Result<()> {
        let path = self.league_rank_path(name)?;
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub fn clear_levels(&self, name: &str) -> io::Result<()> {
        let path = self.league_level_path(name)?;
        let result = match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
        let rank = self.clear_league_rank(name);
        result.and(rank)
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
        if let Ok(order) = self.order_path().and_then(|path| {
            if path.try_exists()? {
                fs::read_to_string(path)
            } else {
                Ok(String::new())
            }
        }) {
            let mut ordered = Vec::with_capacity(names.len());
            for line in order.lines() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if let Some(pos) = names
                    .iter()
                    .position(|name| name.eq_ignore_ascii_case(line))
                {
                    ordered.push(names.remove(pos));
                }
            }
            ordered.extend(names);
            names = ordered;
        }
        Ok(names)
    }

    fn order_path(&self) -> io::Result<PathBuf> {
        Ok(self
            .root
            .parent()
            .ok_or_else(|| invalid("Profile storage has no parent."))?
            .join("profile-order.txt"))
    }

    pub fn save_order(&self, names: &[String]) -> io::Result<()> {
        for name in names {
            validate_name(name)?;
        }
        write_atomic(&self.order_path()?, names.join("\n").as_bytes())
    }

    fn active_profile_path(&self) -> io::Result<PathBuf> {
        Ok(self
            .root
            .parent()
            .ok_or_else(|| invalid("Profile storage has no parent."))?
            .join("active-profile.txt"))
    }

    pub fn active_profile(&self) -> io::Result<Option<String>> {
        let path = self.active_profile_path()?;
        if !path.try_exists()? {
            return Ok(None);
        }
        let meta = metadata(&path)?;
        if !meta.is_file() || meta.len() > 256 {
            return Err(invalid("Invalid selected profile setting."));
        }
        let name = fs::read_to_string(&path)?.trim().to_owned();
        if name.is_empty() {
            return Ok(None);
        }
        // Deletion clears this file explicitly, so a name that is only missing
        // because a swap renamed the folder aside must keep the selection.
        validate_name(&name).map(Some)
    }

    pub fn set_active_profile(&self, name: &str) -> io::Result<()> {
        let name = self
            .existing(name)?
            .ok_or_else(|| invalid("Cannot select a missing profile."))?;
        write_atomic(&self.active_profile_path()?, name.as_bytes())
    }

    pub fn clear_active_profile(&self) -> io::Result<()> {
        match fs::remove_file(self.active_profile_path()?) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn favourites_path(&self) -> io::Result<PathBuf> {
        Ok(self
            .root
            .parent()
            .ok_or_else(|| invalid("Profile storage has no parent."))?
            .join("favourites.txt"))
    }

    pub fn favourites(&self) -> io::Result<Vec<Favourite>> {
        let path = self.favourites_path()?;
        if !path.try_exists()? {
            return Ok(Vec::new());
        }
        let meta = metadata(&path)?;
        if !meta.is_file() || meta.len() > 32 * 1024 {
            return Err(invalid("Invalid favourites file."));
        }
        let mut favourites: Vec<Favourite> = Vec::new();
        for line in fs::read_to_string(&path)?.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let (name, profile) = match line.split_once('\t') {
                Some((name, profile)) => (validate_friend(name)?, Some(validate_name(profile)?)),
                None => (validate_friend(line)?, None),
            };
            if !favourites
                .iter()
                .any(|known| known.name.eq_ignore_ascii_case(&name))
            {
                favourites.push(Favourite { name, profile });
            }
        }
        Ok(favourites)
    }

    pub fn save_favourites(&self, favourites: &[Favourite]) -> io::Result<()> {
        let mut lines: Vec<String> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        for favourite in favourites {
            let name = validate_friend(&favourite.name)?;
            if names.iter().any(|known| known.eq_ignore_ascii_case(&name)) {
                continue;
            }
            lines.push(match &favourite.profile {
                Some(profile) => format!("{name}\t{}", validate_name(profile)?),
                None => name.clone(),
            });
            names.push(name);
        }
        write_atomic(&self.favourites_path()?, lines.join("\n").as_bytes())
    }

    fn appear_offline_path(&self) -> io::Result<PathBuf> {
        Ok(self
            .root
            .parent()
            .ok_or_else(|| invalid("Profile storage has no parent."))?
            .join("appear-offline.txt"))
    }

    pub fn appear_offline(&self) -> io::Result<bool> {
        let path = self.appear_offline_path()?;
        if !path.try_exists()? {
            return Ok(false);
        }
        let meta = metadata(&path)?;
        if !meta.is_file() || meta.len() > 8 {
            return Err(invalid("Invalid Appear as offline setting."));
        }
        match fs::read_to_string(&path)?.trim() {
            "on" => Ok(true),
            "off" => Ok(false),
            _ => Err(invalid("Invalid Appear as offline setting.")),
        }
    }

    pub fn set_appear_offline(&self, enabled: bool) -> io::Result<()> {
        write_atomic(
            &self.appear_offline_path()?,
            if enabled { &b"on"[..] } else { &b"off"[..] },
        )
    }

    fn theme_path(&self) -> io::Result<PathBuf> {
        Ok(self
            .root
            .parent()
            .ok_or_else(|| invalid("Profile storage has no parent."))?
            .join("theme.txt"))
    }

    pub fn dark_mode(&self) -> io::Result<Option<bool>> {
        let path = self.theme_path()?;
        let meta = match metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if !meta.is_file() || meta.len() > 8 {
            return Err(invalid("Invalid theme setting."));
        }
        match fs::read_to_string(path)?.trim() {
            "light" => Ok(Some(false)),
            "dark" => Ok(Some(true)),
            _ => Err(invalid("Invalid theme setting.")),
        }
    }

    pub fn set_dark_mode(&self, dark: bool) -> io::Result<()> {
        let theme = if dark { "dark" } else { "light" };
        write_atomic(&self.theme_path()?, theme.as_bytes())
    }

    fn active_launch_path(&self) -> io::Result<PathBuf> {
        Ok(self
            .root
            .parent()
            .ok_or_else(|| invalid("Profile storage has no parent."))?
            .join("active-launch.txt"))
    }

    pub fn set_active_launch(&self, name: &str, product: &str) -> io::Result<()> {
        let name = self
            .existing(name)?
            .ok_or_else(|| invalid("Cannot track a missing profile."))?;
        if !matches!(product, "league" | "tft" | "valorant") {
            return Err(invalid("Invalid active product."));
        }
        write_atomic(
            &self.active_launch_path()?,
            format!("{product}\n{name}\n").as_bytes(),
        )
    }

    pub fn active_launch(&self) -> io::Result<Option<(String, String)>> {
        let path = self.active_launch_path()?;
        if !path.try_exists()? {
            return Ok(None);
        }
        let meta = metadata(&path)?;
        if !meta.is_file() || meta.len() > 512 {
            return Err(invalid("Invalid active launch marker."));
        }
        let text = fs::read_to_string(&path)?;
        let mut lines = text.lines();
        let (Some(product), Some(name), None) = (lines.next(), lines.next(), lines.next()) else {
            return Err(invalid("Invalid active launch marker."));
        };
        if !matches!(product, "league" | "tft" | "valorant") {
            return Err(invalid("Invalid active launch marker."));
        }
        Ok(Some((product.to_owned(), validate_name(name)?)))
    }

    pub fn clear_active_launch(&self) -> io::Result<()> {
        match fs::remove_file(self.active_launch_path()?) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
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
        let overwritten = existing.clone();
        replace_tree(
            &self.active,
            &self.root.join(existing.unwrap_or(name)),
            require_saved_login,
        )?;
        if let Some(canonical) = overwritten
            && let Err(error) = self.clear_levels(&canonical)
        {
            log::warn!("level.delete.failed profile={canonical:?} error={error}");
        }
        Ok(())
    }
    pub fn swap_in(&self, name: &str) -> io::Result<()> {
        replace_tree(&self.profile(name)?, &self.active, |_| Ok(()))
    }
    pub fn backup(&self, name: &str) -> io::Result<()> {
        replace_tree(&self.active, &self.profile(name)?, |_| Ok(()))
    }
    fn last_played_path(&self, name: &str) -> io::Result<PathBuf> {
        Ok(self
            .levels_root()?
            .join(format!("{}.played", validate_name(name)?)))
    }

    pub fn last_played(&self, name: &str) -> io::Result<Option<u64>> {
        let path = self.last_played_path(name)?;
        if !path.try_exists()? {
            return Ok(None);
        }
        let info = metadata(&path)?;
        if !info.is_file() || info.len() > 20 {
            return Err(invalid("Invalid last-played timestamp."));
        }
        fs::read_to_string(path)?
            .parse()
            .map(Some)
            .map_err(|_| invalid("Invalid last-played timestamp."))
    }

    pub fn set_last_played(&self, name: &str, timestamp: u64) -> io::Result<()> {
        let name = self
            .existing(name)?
            .ok_or_else(|| invalid("Saved profile is missing."))?;
        write_atomic(
            &self.last_played_path(&name)?,
            timestamp.to_string().as_bytes(),
        )
    }

    pub fn delete(&self, name: &str) -> io::Result<()> {
        let path = self.profile(name)?;
        let canonical_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| invalid("Invalid profile name."))?;
        remove_tree(&path)?;
        if let Err(error) = retry(|| fs::remove_file(self.last_played_path(canonical_name)?))
            && error.kind() != io::ErrorKind::NotFound
        {
            log::warn!("last_played.delete.failed profile={name:?} error={error}");
        }
        if let Err(error) = self.clear_avatar(canonical_name) {
            log::warn!("avatar.delete.failed profile={name:?} error={error}");
        }
        if let Err(error) = self.clear_levels(canonical_name) {
            log::warn!("level.delete.failed profile={name:?} error={error}");
        }
        if let Err(error) = self.clear_profile_note(canonical_name) {
            log::warn!("note.delete.failed profile={name:?} error={error}");
        }
        if self
            .active_profile()
            .ok()
            .flatten()
            .is_some_and(|active| active.eq_ignore_ascii_case(canonical_name))
            && let Err(error) = self.clear_active_profile()
        {
            log::warn!("profile.active.clear.failed profile={name:?} error={error}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, 2, image::Rgba([32, 96, 128, 255]));
        let mut bytes = io::Cursor::new(vec![]);
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn favourite_icons_survive_restart_outside_session_folders() {
        let (_temp, store) = setup();
        let bytes = png(2);
        assert!(store.friend_icons().unwrap().is_empty());
        store.cache_icon(29, &bytes).unwrap();
        let icons = HashMap::from([
            (("Main".into(), "Friend".into()), 29),
            (("Other".into(), "Friend".into()), 5027),
        ]);
        store.cache_friend_icons(&icons).unwrap();
        let reopened = Store::new(store.root.clone(), store.active.clone());
        let loaded = reopened.friend_icons().unwrap();
        assert_eq!(loaded.get(&("main".into(), "friend".into())), Some(&29));
        assert_eq!(loaded.get(&("other".into(), "friend".into())), Some(&5027));
        assert_eq!(reopened.cached_icon(29).unwrap(), Some(bytes.clone()));
        assert!(reopened.cached_icon(5027).unwrap().is_none());
        assert_eq!(
            fs::read_to_string(store.active.join("nested/session")).unwrap(),
            "fixture-a"
        );
        assert!(!store.root.exists());
        assert!(store.cache_icon(29, b"invalid PNG").is_err());
        assert_eq!(store.cached_icon(29).unwrap(), Some(bytes));
    }

    #[test]
    fn favourite_icon_cache_merges_concurrent_download_completions() {
        let (_temp, store) = setup();
        std::thread::scope(|scope| {
            for (friend, id) in [("First", 29), ("Second", 5027)] {
                let store = &store;
                scope.spawn(move || {
                    store
                        .cache_friend_icons(&HashMap::from([(("Main".into(), friend.into()), id)]))
                        .unwrap();
                });
            }
        });
        let icons = store.friend_icons().unwrap();
        assert_eq!(icons.len(), 2);
        assert_eq!(icons.get(&("main".into(), "first".into())), Some(&29));
        assert_eq!(icons.get(&("main".into(), "second".into())), Some(&5027));
    }

    #[test]
    fn favourite_icon_cache_validates_names_and_preserves_good_data() {
        let (_temp, store) = setup();
        let good = HashMap::from([(("Main".into(), "Friend".into()), 29)]);
        store.cache_friend_icons(&good).unwrap();
        let path = store.avatar_root().unwrap().join("friends.txt");
        let before = fs::read(&path).unwrap();
        for (source, friend) in [("../outside", "Friend"), ("Main", "Friend\nOther")] {
            assert!(
                store
                    .cache_friend_icons(&HashMap::from([((source.into(), friend.into()), 99)]))
                    .is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), before);
        }
        fs::write(&path, "main\tfriend\t4294967296").unwrap();
        assert!(store.friend_icons().is_err());
        fs::write(&path, vec![b'x'; FRIEND_ICON_CACHE_LIMIT as usize + 1]).unwrap();
        assert!(store.friend_icons().is_err());
    }

    #[test]
    fn avatars_are_cached_outside_session_data_and_follow_profile_lifecycle() {
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        store.save("Other", false).unwrap();
        let bytes = png(2);
        store.set_avatar("MAIN", 5027, &bytes).unwrap();
        assert_eq!(store.cached_icon(5027).unwrap(), Some(bytes.clone()));
        assert_eq!(
            store
                .avatar_path("Main")
                .unwrap()
                .unwrap()
                .file_name()
                .unwrap(),
            "5027.png"
        );
        store.set_avatar("Main", 29, &bytes).unwrap();
        store.set_avatar("Other", 29, &bytes).unwrap();
        assert_eq!(
            store
                .avatar_path("Main")
                .unwrap()
                .unwrap()
                .file_name()
                .unwrap(),
            "29.png"
        );
        store.swap_in("Main").unwrap();
        assert_eq!(fs::read_dir(&store.active).unwrap().count(), 2);
        assert!(crate::chat::has_saved_login(&store.active).unwrap());
        assert!(!store.active.join("Main.icon").exists());
        store.clear_avatar("Main").unwrap();
        assert!(store.avatar_path("Main").unwrap().is_none());
        store.set_avatar("Main", 29, &bytes).unwrap();
        store.delete("MAIN").unwrap();
        assert!(store.avatar_path("Main").unwrap().is_none());
        assert!(store.avatar_path("Other").unwrap().unwrap().is_file());
    }

    #[test]
    fn malformed_avatar_data_does_not_replace_a_good_cached_image() {
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        store.set_avatar("Main", 29, &png(2)).unwrap();
        assert!(store.set_avatar("Main", 99, b"not an image").is_err());
        assert!(store.set_avatar("Main", 99, &png(513)).is_err());
        assert!(store.set_avatar("../outside", 99, &png(2)).is_err());
        assert_eq!(
            store
                .avatar_path("Main")
                .unwrap()
                .unwrap()
                .file_name()
                .unwrap(),
            "29.png"
        );
        fs::write(store.avatar_root().unwrap().join("Main.icon"), "../../Data").unwrap();
        assert!(store.avatar_path("Main").is_err());
        assert!(store.active.join("nested/session").is_file());
    }

    #[test]
    fn league_levels_follow_profile_lifecycle_and_reject_bad_data() {
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        store.save("Other", false).unwrap();
        assert_eq!(store.league_level("Main").unwrap(), None);
        store.set_league_level("MAIN", 472).unwrap();
        store.set_league_level("Other", 12).unwrap();
        assert_eq!(store.league_level("main").unwrap(), Some(472));
        assert!(store.set_league_level("Main", 0).is_err());
        assert!(store.set_league_level("Missing", 1).is_err());
        store.swap_in("Main").unwrap();
        assert!(!store.active.join("Main.league").exists());
        assert!(!store.active.join("Levels").exists());

        store.save("MAIN", true).unwrap();
        assert_eq!(store.league_level("Main").unwrap(), None);
        assert_eq!(store.league_level("Other").unwrap(), Some(12));

        store.set_league_level("Main", 500).unwrap();
        store.set_league_rank("Main", "Emerald 1").unwrap();
        store.set_league_rank("Other", "Gold 4").unwrap();
        assert_eq!(
            store.league_rank("main").unwrap().as_deref(),
            Some("Emerald 1")
        );
        assert!(store.set_league_rank("Main", "../bad").is_err());
        store.delete("main").unwrap();
        assert_eq!(store.league_level("Main").unwrap(), None);
        assert_eq!(store.league_level("Other").unwrap(), Some(12));
        assert_eq!(store.league_rank("Main").unwrap(), None);
        assert_eq!(
            store.league_rank("Other").unwrap().as_deref(),
            Some("Gold 4")
        );
        fs::write(store.league_rank_path("Other").unwrap(), "x".repeat(40)).unwrap();
        assert!(store.league_rank("Other").is_err());
        store.clear_levels("Other").unwrap();

        fs::write(store.league_level_path("Other").unwrap(), "0").unwrap();
        assert!(store.league_level("Other").is_err());
        fs::write(store.league_level_path("Other").unwrap(), "not-a-level").unwrap();
        assert!(store.league_level("Other").is_err());
        fs::write(
            store.league_level_path("Other").unwrap(),
            "12345678901234567",
        )
        .unwrap();
        assert!(store.league_level("Other").is_err());
    }
    fn setup() -> (tempfile::TempDir, Store) {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().join("Profiles"), temp.path().join("Data"));
        fs::create_dir_all(store.active.join("nested")).unwrap();
        fs::write(store.active.join("nested/session"), "fixture-a").unwrap();
        fs::write(
            store.active.join("RiotGamesPrivateSettings.yaml"),
            "psl:\n  authorization:\n    riot-client:\n      refresh_token: fixture-login\n",
        )
        .unwrap();
        (temp, store)
    }

    #[test]
    fn missing_login_blocks_save_and_preserves_previous_profile() {
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        let original = store.profile("Main").unwrap();
        assert!(crate::chat::has_saved_login(&original).unwrap());
        require_saved_login(&store.active).unwrap();
        let settings = store.active.join("RiotGamesPrivateSettings.yaml");
        fs::remove_file(&settings).unwrap();
        assert!(
            require_saved_login(&store.active)
                .unwrap_err()
                .to_string()
                .contains("Tick Stay signed in")
        );
        assert!(
            store
                .save("New", false)
                .unwrap_err()
                .to_string()
                .contains("Stay signed in")
        );
        assert!(!store.root.join("New").exists());
        for value in ["''", "null", "[]", "  ", "# absent"] {
            fs::write(
                &settings,
                format!("psl:\n  authorization:\n    riot-client:\n      refresh_token: {value}\n"),
            )
            .unwrap();
            assert!(store.save("main", true).is_err());
            assert!(crate::chat::has_saved_login(&original).unwrap());
        }
        fs::write(&settings, [0xff]).unwrap();
        assert_eq!(
            require_saved_login(&store.active).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(store.save("Main", true).is_err());
        assert!(crate::chat::has_saved_login(&original).unwrap());
    }

    #[test]
    fn last_played_follows_profile_lifecycle() {
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        assert_eq!(store.last_played("Main").unwrap(), None);
        store.set_last_played("main", 1_766_000_000).unwrap();
        assert_eq!(store.last_played("Main").unwrap(), Some(1_766_000_000));
        assert!(store.set_last_played("Missing", 1).is_err());
        store.delete("MAIN").unwrap();
        assert!(store.last_played("Main").unwrap().is_none());
    }

    #[test]
    fn profile_notes_follow_lifecycle_and_validate_content() {
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        assert_eq!(store.profile_note("Main").unwrap(), None);
        store.set_profile_note("MAIN", "  Smurf  ").unwrap();
        assert_eq!(
            store.profile_note("Main").unwrap().as_deref(),
            Some("Smurf")
        );
        assert!(store.set_profile_note("Main", "line\nbreak").is_err());
        assert!(store.set_profile_note("Main", &"x".repeat(81)).is_err());
        store.set_profile_note("Main", "   ").unwrap();
        assert_eq!(store.profile_note("Main").unwrap(), None);
        store.set_profile_note("Main", "Smurf").unwrap();
        store.delete("main").unwrap();
        assert_eq!(store.profile_note("Main").unwrap(), None);
    }

    #[test]
    fn active_launch_marker_is_validated_and_cleared() {
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        assert_eq!(store.active_launch().unwrap(), None);
        for product in ["league", "tft", "valorant"] {
            store.set_active_launch("main", product).unwrap();
            assert_eq!(
                store.active_launch().unwrap(),
                Some((product.into(), "Main".into()))
            );
        }
        assert!(!store.root.join("Main/active-launch.txt").exists());
        assert!(!store.active.join("active-launch.txt").exists());
        assert!(store.set_active_launch("Main", "other").is_err());
        assert!(store.set_active_launch("Missing", "league").is_err());
        fs::write(store.active_launch_path().unwrap(), "league\n../escape\n").unwrap();
        assert!(store.active_launch().is_err());
        store.clear_active_launch().unwrap();
        store.clear_active_launch().unwrap();
        assert_eq!(store.active_launch().unwrap(), None);
    }

    #[test]
    fn appear_offline_setting_defaults_off_and_round_trips() {
        let (_temp, store) = setup();
        assert!(!store.appear_offline().unwrap());
        store.set_appear_offline(true).unwrap();
        assert!(store.appear_offline().unwrap());
        assert_eq!(
            fs::read_to_string(store.root.parent().unwrap().join("appear-offline.txt")).unwrap(),
            "on"
        );
        store.set_appear_offline(false).unwrap();
        assert!(!store.appear_offline().unwrap());
        fs::write(store.appear_offline_path().unwrap(), "maybe").unwrap();
        assert!(store.appear_offline().is_err());
    }

    #[test]
    fn theme_setting_defaults_to_system_and_round_trips() {
        let (_temp, store) = setup();
        assert_eq!(store.dark_mode().unwrap(), None);
        store.set_dark_mode(true).unwrap();
        assert_eq!(store.dark_mode().unwrap(), Some(true));
        store.set_dark_mode(false).unwrap();
        assert_eq!(store.dark_mode().unwrap(), Some(false));
        fs::write(store.theme_path().unwrap(), "invalid").unwrap();
        assert!(store.dark_mode().is_err());
    }

    #[test]
    fn favourites_round_trip_with_source_account_and_legacy_lines() {
        let (_temp, store) = setup();
        let favourites = vec![
            Favourite {
                name: "Alice".into(),
                profile: Some("Main".into()),
            },
            Favourite {
                name: "Bob".into(),
                profile: None,
            },
            Favourite {
                name: "alice".into(),
                profile: Some("Other".into()),
            },
        ];
        store.save_favourites(&favourites).unwrap();
        assert_eq!(
            fs::read_to_string(store.favourites_path().unwrap()).unwrap(),
            "Alice\tMain\nBob"
        );
        assert_eq!(
            store.favourites().unwrap(),
            vec![
                Favourite {
                    name: "Alice".into(),
                    profile: Some("Main".into()),
                },
                Favourite {
                    name: "Bob".into(),
                    profile: None,
                },
            ]
        );
        assert!(
            store
                .save_favourites(&[Favourite {
                    name: "Bad\nName".into(),
                    profile: None,
                }])
                .is_err()
        );
        assert!(
            store
                .save_favourites(&[Favourite {
                    name: "Ok".into(),
                    profile: Some("../escape".into()),
                }])
                .is_err()
        );
        fs::write(store.favourites_path().unwrap(), "Alice\tbad/profile\n").unwrap();
        assert!(store.favourites().is_err());
    }

    #[test]
    fn active_profile_selection_persists_and_clears_on_delete() {
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        store.save("Smurf", false).unwrap();
        assert_eq!(store.active_profile().unwrap(), None);
        store.set_active_profile("smurf").unwrap();
        assert_eq!(store.active_profile().unwrap().as_deref(), Some("Smurf"));
        assert!(store.set_active_profile("Missing").is_err());
        store.delete("Smurf").unwrap();
        assert_eq!(store.active_profile().unwrap(), None);
    }

    #[test]
    fn active_profile_selection_survives_swap_staging_window() {
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        store.set_active_profile("Main").unwrap();
        let profile = store.root.join("Main");
        let transaction = session_transaction(&profile).unwrap();
        fs::create_dir_all(transaction.join("new")).unwrap();
        fs::rename(&profile, transaction.join("previous")).unwrap();
        assert_eq!(store.active_profile().unwrap().as_deref(), Some("Main"));
        store.recover_sessions(|| Ok(())).unwrap();
        assert_eq!(store.active_profile().unwrap().as_deref(), Some("Main"));
        assert_eq!(
            fs::read_to_string(profile.join("nested/session")).unwrap(),
            "fixture-a"
        );
        assert!(!transaction.exists());
    }

    #[test]
    fn interrupted_active_swap_waits_for_riot_to_close() {
        let (_temp, store) = setup();
        let transaction = session_transaction(&store.active).unwrap();
        fs::create_dir_all(transaction.join("new")).unwrap();
        fs::rename(&store.active, transaction.join("previous")).unwrap();

        assert!(
            store
                .recover_sessions(|| Err(io::Error::other("Riot is running")))
                .is_err()
        );
        assert!(!store.active.exists());
        assert!(transaction.join("previous/nested/session").is_file());

        store.recover_sessions(|| Ok(())).unwrap();
        assert_eq!(
            fs::read_to_string(store.active.join("nested/session")).unwrap(),
            "fixture-a"
        );
        assert!(!transaction.exists());
        store.recover_sessions(|| Ok(())).unwrap();
    }

    #[test]
    fn recovery_preserves_a_recreated_target_and_keeps_a_committed_replacement() {
        let (_temp, store) = setup();
        let transaction = session_transaction(&store.active).unwrap();
        fs::create_dir_all(transaction.join("new")).unwrap();
        fs::write(transaction.join("new/session"), "copied").unwrap();
        fs::rename(&store.active, transaction.join("previous")).unwrap();
        fs::create_dir(&store.active).unwrap();
        fs::write(store.active.join("session"), "recreated").unwrap();

        assert!(store.recover_sessions(|| Ok(())).is_err());
        assert_eq!(
            fs::read_to_string(store.active.join("session")).unwrap(),
            "recreated"
        );
        assert!(transaction.join("previous/nested/session").is_file());
        assert!(transaction.join("new/session").is_file());

        // Model the state after the staged copy was successfully installed.
        fs::rename(&store.active, store.active.with_file_name("recreated")).unwrap();
        fs::rename(transaction.join("new"), &store.active).unwrap();
        store
            .recover_sessions(|| panic!("The new session was already installed"))
            .unwrap();
        assert_eq!(
            fs::read_to_string(store.active.join("session")).unwrap(),
            "copied"
        );
        assert!(!transaction.exists());
    }

    #[test]
    fn saved_order_survives_list_and_ignores_stale_names() {
        let (_temp, store) = setup();
        store.save("Main", false).unwrap();
        store.save("Other", false).unwrap();
        assert_eq!(store.list().unwrap(), vec!["Main", "Other"]);
        store
            .save_order(&["Other".into(), "Main".into(), "Missing".into()])
            .unwrap();
        assert_eq!(store.list().unwrap(), vec!["Other", "Main"]);
        store.save("Added", false).unwrap();
        assert_eq!(store.list().unwrap(), vec!["Other", "Main", "Added"]);
        assert!(store.save_order(&["../escape".into()]).is_err());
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
        assert!(replace_tree(&store.active, &store.active.join("child"), |_| Ok(())).is_err());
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
