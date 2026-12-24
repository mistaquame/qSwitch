use crate::profiles::{Store, remove_tree};
use std::{
    ffi::OsString,
    io,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::PathBuf,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{Com::CoTaskMemFree, Diagnostics::ToolHelp::*, Threading::*},
        UI::Shell::*,
    },
    core::GUID,
};
use winreg::{RegKey, enums::*};

const REGISTRY_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Riot Game Riot_Client.";
const FALLBACK_CLIENT: &str = r"C:\Riot Games\Riot Client\RiotClientServices.exe";
const RIOT_PROCESSES: &[&str] = &[
    "RiotClientServices",
    "RiotClientUx",
    "RiotClientUxRender",
    "Riot Client",
    "RiotClientElectron",
    "RiotClientCrashHandler",
    "LeagueClient",
    "LeagueClientUx",
    "LeagueClientUxRender",
    "League of Legends",
    "VALORANT-Win64-Shipping",
    "VALORANT",
];
const LEAGUE_ARGS: &[&str] = &[
    "--launch-product=league_of_legends",
    "--launch-patchline=live",
    "--allow-direct-launch",
];
const VALORANT_ARGS: &[&str] = &[
    "--launch-product=valorant",
    "--launch-patchline=live",
    "--allow-direct-launch",
];

#[derive(Clone, Copy)]
pub enum Product {
    League,
    Valorant,
}
impl Product {
    pub fn args(self) -> &'static [&'static str] {
        match self {
            Self::League => LEAGUE_ARGS,
            Self::Valorant => VALORANT_ARGS,
        }
    }
    fn process(self) -> &'static str {
        match self {
            Self::League => "LeagueClient",
            Self::Valorant => "VALORANT-Win64-Shipping",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::League => "League",
            Self::Valorant => "Valorant",
        }
    }
}

pub struct Handle(HANDLE);

pub fn show_error(message: &str) {
    log::error!("ui.error message={message}");
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let message: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = "qSwitch\0".encode_utf16().collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub fn single_instance() -> io::Result<Handle> {
    let name: Vec<u16> = "Local\\qSwitch-session-operations\0"
        .encode_utf16()
        .collect();
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let last = unsafe { GetLastError() };
    let guard = Handle(handle);
    if last == ERROR_ALREADY_EXISTS {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "qSwitch is already open. Use the existing window.",
        ));
    }
    Ok(guard)
}

fn known_folder(id: &GUID) -> io::Result<PathBuf> {
    let mut raw = std::ptr::null_mut();
    let result = unsafe { SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut raw) };
    if result < 0 {
        return Err(io::Error::other(format!(
            "Known folder lookup failed: 0x{result:08x}"
        )));
    }
    let mut len = 0;
    unsafe {
        while *raw.add(len) != 0 {
            len += 1;
        }
        let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(raw, len)));
        CoTaskMemFree(raw.cast());
        Ok(path)
    }
}

pub fn store() -> io::Result<Store> {
    let store = Store::new(
        known_folder(&FOLDERID_RoamingAppData)?.join("qSwitch/Profiles"),
        known_folder(&FOLDERID_LocalAppData)?.join("Riot Games/Riot Client/Data"),
    );
    log::debug!(
        "paths.ready active={} profiles={}",
        store.active.display(),
        store.root.display()
    );
    Ok(store)
}

#[cfg(debug_assertions)]
pub fn debug_log_directory() -> io::Result<PathBuf> {
    Ok(known_folder(&FOLDERID_LocalAppData)?.join("qSwitch/Logs"))
}

fn client_path() -> io::Result<PathBuf> {
    if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(REGISTRY_KEY)
        && let Ok(location) = key.get_value::<String, _>("InstallLocation")
    {
        let path = PathBuf::from(location).join("RiotClientServices.exe");
        if path.is_file() {
            log::debug!("client.resolved source=registry path={}", path.display());
            return Ok(path);
        }
    }
    let fallback = PathBuf::from(FALLBACK_CLIENT);
    if fallback.is_file() {
        log::debug!(
            "client.resolved source=fallback path={}",
            fallback.display()
        );
        return Ok(fallback);
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "RiotClientServices.exe was not found in the Riot registry install location or C:\\Riot Games\\Riot Client. Install or repair Riot Client.",
    ))
}

fn processes(names: &[&str]) -> io::Result<Vec<(u32, String)>> {
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let snapshot = Handle(raw);
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut found = vec![];
    let mut next = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    while next != 0 {
        let end = entry
            .szExeFile
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(entry.szExeFile.len());
        let exe = String::from_utf16_lossy(&entry.szExeFile[..end]);
        if names
            .iter()
            .any(|n| exe.eq_ignore_ascii_case(&format!("{n}.exe")))
        {
            found.push((entry.th32ProcessID, exe));
        }
        next = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    let error = unsafe { GetLastError() };
    if error != ERROR_NO_MORE_FILES {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    Ok(found)
}

fn close_processes() -> io::Result<()> {
    log::debug!("processes.close.begin timeout_seconds=10");
    let result = close_processes_with(
        || processes(RIOT_PROCESSES),
        terminate_process,
        Duration::from_secs(10),
        Duration::from_millis(100),
    );
    match &result {
        Ok(()) => log::debug!("processes.close.complete"),
        Err(error) => log::error!("processes.close.failed error={error}"),
    }
    result
}

fn terminate_process(id: u32) -> io::Result<()> {
    let raw = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, id) };
    if raw.is_null() {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            return Ok(());
        }
        return Err(error);
    }
    let process = Handle(raw);
    if unsafe { TerminateProcess(process.0, 0) } == 0 {
        let error = io::Error::last_os_error();
        if unsafe { WaitForSingleObject(process.0, 0) } != WAIT_OBJECT_0 {
            return Err(error);
        }
    }
    Ok(())
}

fn close_processes_with(
    mut scan: impl FnMut() -> io::Result<Vec<(u32, String)>>,
    mut terminate: impl FnMut(u32) -> io::Result<()>,
    timeout: Duration,
    poll_interval: Duration,
) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        let running = scan().map_err(|e| {
            io::Error::new(e.kind(), format!("Cannot enumerate Riot processes: {e}"))
        })?;
        if running.is_empty() {
            return Ok(());
        }
        let mut failures = vec![];
        for (id, name) in &running {
            log::debug!("process.stop.request name={name} pid={id}");
            if let Err(error) = terminate(*id) {
                log::warn!("process.stop.retry name={name} pid={id} error={error}");
                failures.push((*id, error));
            }
        }
        // Windows can deny access while a killed process is finishing its exit.
        // Only a fresh empty snapshot permits session work to continue.
        if Instant::now() >= deadline {
            let remaining = scan().map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!("Cannot verify that Riot processes have closed: {e}"),
                )
            })?;
            if remaining.is_empty() {
                return Ok(());
            }
            for (id, error) in failures {
                if let Some((_, name)) = remaining.iter().find(|(pid, _)| *pid == id) {
                    let advice = if error.kind() == io::ErrorKind::PermissionDenied {
                        " Close it manually. If Riot was started as administrator, qSwitch needs matching permissions."
                    } else {
                        " Close it manually and retry."
                    };
                    return Err(io::Error::new(
                        error.kind(),
                        format!("Could not close {name} (PID {id}): {error}.{advice}"),
                    ));
                }
            }
            let names = remaining
                .iter()
                .map(|(id, name)| format!("{name} (PID {id})"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "Riot processes did not close within {} seconds: {names}. Close them manually and retry.",
                    timeout.as_secs()
                ),
            ));
        }
        thread::sleep(poll_interval);
    }
}

fn spawn_client(path: PathBuf, args: &[&str]) -> io::Result<()> {
    // Arguments are only our fixed product flags, never credentials.
    log::info!("client.spawn path={} args={args:?}", path.display());
    let child = Command::new(path)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    log::debug!("client.spawned pid={}", child.id());
    Ok(())
}

#[derive(Clone)]
pub enum Operation {
    Save { name: String, overwrite: bool },
    Prepare,
    Launch { name: String, product: Product },
    Delete(String),
}

pub fn execute(store: &Store, operation: Operation) -> io::Result<String> {
    let started = Instant::now();
    let action = match &operation {
        Operation::Save { .. } => "save",
        Operation::Prepare => "prepare",
        Operation::Launch { .. } => "launch",
        Operation::Delete(_) => "delete",
    };
    log::info!("operation.begin action={action}");
    let result = (|| match operation {
        Operation::Save { name, overwrite } => {
            crate::profiles::validate_name(&name)?;
            log::info!("account.save profile={name:?} overwrite={overwrite}");
            let existing = store.existing(&name).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!(
                        "Could not check saved accounts in {}: {e}",
                        store.root.display()
                    ),
                )
            })?;
            if existing.is_some() && !overwrite {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Confirm overwriting the existing profile first.",
                ));
            }
            close_processes().map_err(|e| {
                io::Error::new(e.kind(), format!("Cannot save account {name}: {e}"))
            })?;
            store.save(&name, overwrite).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!(
                        "Could not save account {name} from {} to {}: {e}",
                        store.active.display(),
                        store.root.display()
                    ),
                )
            })?;
            Ok(format!("Saved profile {name}."))
        }
        Operation::Prepare => {
            log::info!("account.prepare.begin");
            let client = client_path()?;
            close_processes()?;
            remove_tree(&store.active)?;
            spawn_client(client, &[])?;
            Ok("Riot Client opened. Log in with Stay signed in checked, then return to qSwitch and choose I've signed in. Do not click Sign Out.".into())
        }
        Operation::Delete(name) => {
            store.profile(&name)?;
            log::info!("account.delete profile={name:?}");
            close_processes()?;
            store.delete(&name)?;
            Ok(format!("Deleted profile {name}."))
        }
        Operation::Launch { name, product } => {
            store.profile(&name)?;
            log::info!("game.launch profile={name:?} product={}", product.label());
            let client = client_path()?;
            close_processes()?;
            store.swap_in(&name)?;
            spawn_client(client, product.args())?;
            log::info!(
                "game.wait_start process={} timeout_seconds=180",
                product.process()
            );
            let deadline = Instant::now() + Duration::from_secs(180);
            while processes(&[product.process()])?.is_empty() {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!(
                            "{} did not start within 3 minutes. Check Riot Client login and updates. No profile backup was made.",
                            product.label()
                        ),
                    ));
                }
                thread::sleep(Duration::from_millis(300));
            }
            log::info!("game.started process={}", product.process());
            while !processes(&[product.process()])?.is_empty() {
                thread::sleep(Duration::from_millis(500));
            }
            log::info!(
                "game.exited process={} flush_wait_seconds=2",
                product.process()
            );
            thread::sleep(Duration::from_secs(2));
            log::info!("account.backup.begin profile={name:?}");
            let backup = store.backup(&name);
            match &backup {
                Ok(()) => log::info!("account.backup.complete profile={name:?}"),
                Err(error) => log::error!("account.backup.failed profile={name:?} error={error}"),
            }
            let cleanup = close_processes();
            match (backup, cleanup) {
                (Ok(()), Ok(())) => Ok(format!(
                    "{} closed. Profile {name} backed up.",
                    product.label()
                )),
                (Err(e), cleanup) => Err(io::Error::new(
                    e.kind(),
                    format!("Profile {name} backup failed: {e}. Riot cleanup: {cleanup:?}"),
                )),
                (Ok(()), Err(e)) => Err(io::Error::new(
                    e.kind(),
                    format!("Profile backed up, but Riot cleanup failed: {e}"),
                )),
            }
        }
    })();
    match &result {
        Ok(_) => log::info!(
            "operation.complete action={action} elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Err(error) => log::error!(
            "operation.failed action={action} elapsed_ms={} error={error}",
            started.elapsed().as_millis()
        ),
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_denied_during_exit_is_retried_until_process_is_gone() {
        let mut scans = 0;
        let mut attempts = 0;
        close_processes_with(
            || {
                scans += 1;
                Ok(if scans < 3 {
                    vec![(123, "RiotClientServices.exe".into())]
                } else {
                    vec![]
                })
            },
            |_| {
                attempts += 1;
                Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32))
            },
            Duration::from_secs(1),
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(scans, 3);
        assert_eq!(attempts, 2);
    }

    #[test]
    fn persistent_access_denied_reports_process_and_original_error() {
        let error = close_processes_with(
            || Ok(vec![(123, "RiotClientServices.exe".into())]),
            |_| Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32)),
            Duration::ZERO,
            Duration::ZERO,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        let message = error.to_string();
        assert!(message.contains("RiotClientServices.exe (PID 123)"));
        assert!(message.contains("os error 5"));
        assert!(message.contains("Close it manually"));
    }

    #[test]
    fn successful_termination_request_still_waits_for_exit() {
        let mut scans = 0;
        close_processes_with(
            || {
                scans += 1;
                Ok(if scans < 3 {
                    vec![(123, "RiotClientServices.exe".into())]
                } else {
                    vec![]
                })
            },
            |_| Ok(()),
            Duration::from_secs(1),
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(scans, 3);
    }

    #[test]
    fn launch_arguments() {
        assert_eq!(
            Product::League.args(),
            [
                "--launch-product=league_of_legends",
                "--launch-patchline=live",
                "--allow-direct-launch"
            ]
        );
        assert_eq!(
            Product::Valorant.args(),
            [
                "--launch-product=valorant",
                "--launch-patchline=live",
                "--allow-direct-launch"
            ]
        );
        assert_eq!(Product::League.process(), "LeagueClient");
        assert_eq!(Product::Valorant.process(), "VALORANT-Win64-Shipping");
    }
}
