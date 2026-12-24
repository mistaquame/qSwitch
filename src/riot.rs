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
    Ok(Store::new(
        known_folder(&FOLDERID_RoamingAppData)?.join("qSwitch/Profiles"),
        known_folder(&FOLDERID_LocalAppData)?.join("Riot Games/Riot Client/Data"),
    ))
}

fn client_path() -> io::Result<PathBuf> {
    if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(REGISTRY_KEY)
        && let Ok(location) = key.get_value::<String, _>("InstallLocation")
    {
        let path = PathBuf::from(location).join("RiotClientServices.exe");
        if path.is_file() {
            return Ok(path);
        }
    }
    let fallback = PathBuf::from(FALLBACK_CLIENT);
    if fallback.is_file() {
        return Ok(fallback);
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "RiotClientServices.exe was not found in the Riot registry install location or C:\\Riot Games\\Riot Client. Install or repair Riot Client.",
    ))
}

fn processes(names: &[&str]) -> io::Result<Vec<u32>> {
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
            found.push(entry.th32ProcessID);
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
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let ids = processes(RIOT_PROCESSES)?;
        if ids.is_empty() {
            return Ok(());
        }
        for id in ids {
            let raw = unsafe {
                OpenProcess(
                    PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    0,
                    id,
                )
            };
            if raw.is_null() {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                    continue;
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
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Riot processes did not close within 10 seconds. No session data was changed.",
            ));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn spawn_client(path: PathBuf, args: &[&str]) -> io::Result<()> {
    Command::new(path)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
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
    match operation {
        Operation::Save { name, overwrite } => {
            crate::profiles::validate_name(&name)?;
            if store.existing(&name)?.is_some() && !overwrite {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Confirm overwriting the existing profile first.",
                ));
            }
            close_processes()?;
            store.save(&name, overwrite)?;
            Ok(format!("Saved profile {name}."))
        }
        Operation::Prepare => {
            let client = client_path()?;
            close_processes()?;
            remove_tree(&store.active)?;
            spawn_client(client, &[])?;
            Ok("Riot Client opened. Log in with Stay signed in checked, then return to qSwitch and choose I've signed in. Do not click Sign Out.".into())
        }
        Operation::Delete(name) => {
            store.profile(&name)?;
            close_processes()?;
            store.delete(&name)?;
            Ok(format!("Deleted profile {name}."))
        }
        Operation::Launch { name, product } => {
            store.profile(&name)?;
            let client = client_path()?;
            close_processes()?;
            store.swap_in(&name)?;
            spawn_client(client, product.args())?;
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
            while !processes(&[product.process()])?.is_empty() {
                thread::sleep(Duration::from_millis(500));
            }
            thread::sleep(Duration::from_secs(2));
            let backup = store.backup(&name);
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
