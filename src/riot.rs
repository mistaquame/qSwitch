use crate::profiles::{Store, remove_tree, retry};
use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Networking::WinHttp::*,
        Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
        Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
        System::{Com::CoTaskMemFree, Diagnostics::ToolHelp::*, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::SW_HIDE},
    },
    core::GUID,
};
use winreg::{RegKey, enums::*};

const REGISTRY_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Riot Game Riot_Client.";
const FALLBACK_CLIENT: &str = r"C:\Riot Games\Riot Client\RiotClientServices.exe";
const RIOT_SERVICE: &str = "RiotClientServices";
const RIOT_ELECTRON: &str = "Riot Client";
const RIOT_PROCESSES: &[&str] = &[
    RIOT_SERVICE,
    "RiotClientUx",
    "RiotClientUxRender",
    RIOT_ELECTRON,
    "RiotClientElectron",
    "RiotClientCrashHandler",
    "LeagueClient",
    "LeagueClientUx",
    "LeagueClientUxRender",
    "League of Legends",
    "TFTClient",
    "TFTClient-Win64-Shipping",
    "VALORANT-Win64-Shipping",
    "VALORANT",
];
const LEAGUE_ARGS: &[&str] = &[
    "--launch-product=league_of_legends",
    "--launch-patchline=live",
    "--allow-direct-launch",
];
const TFT_ARGS: &[&str] = &[
    "--launch-product=teamfighttactics",
    "--launch-patchline=live",
    "--allow-direct-launch",
];
const VALORANT_ARGS: &[&str] = &[
    "--launch-product=valorant",
    "--launch-patchline=live",
    "--allow-direct-launch",
];

const RIOT_AVATAR_SESSION: &str = "/player-session-lifecycle/v1/session";
pub(crate) fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
const RIOT_DISPLAY_NAME: &str = "/player-account/aliases/v1/display-name";
const LEAGUE_RANKED_STATS: &str = "/lol-ranked/v1/current-ranked-stats";
const LEAGUE_GAMEFLOW_PHASE: &str = "/lol-gameflow/v1/gameflow-phase";
const LEAGUE_CURRENT_SUMMONER: &str = "/lol-summoner/v1/current-summoner";
const LEAGUE_LOBBY_CONFIG_READY: &str = "/lol-lobby/v2/eligibility/initial-configuration-complete";
const LEAGUE_LOBBY: &str = "/lol-lobby/v2/lobby";
const LEAGUE_LOBBY_POSITION_PREFERENCES: &str =
    "/lol-lobby/v2/lobby/members/localMember/position-preferences";
const LEAGUE_LOBBY_SEARCH: &str = "/lol-lobby/v2/lobby/matchmaking/search";
const LEAGUE_FRIENDS: &str = "/lol-chat/v1/friends";
const ICON_HOST: &str = "ddragon.leagueoflegends.com";
const UPDATE_HOST: &str = "api.github.com";
const UPDATE_PATH: &str = "/repos/mistaquame/qSwitch/releases/latest";
const RELEASE_HOST: &str = "github.com";
const RELEASE_REPO: &str = "/mistaquame/qSwitch/releases";
const UPDATE_ASSET: &str = "qswitch.exe";
const MAX_UPDATE_BYTES: usize = 64 * 1024 * 1024;
pub const UPDATED_FROM_ARG: &str = "--updated-from";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: String,
    pub url: String,
    asset: Option<UpdateAsset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct UpdateAsset {
    size: usize,
    sha256: [u8; 32],
}

impl AvailableUpdate {
    pub fn can_install(&self) -> bool {
        !cfg!(debug_assertions) && self.asset.is_some()
    }
}

struct HttpHandle(*mut std::ffi::c_void);
impl HttpHandle {
    fn new(raw: *mut std::ffi::c_void) -> io::Result<Self> {
        if raw.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }
}
impl Drop for HttpHandle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn http_get(
    host: &str,
    port: u16,
    path: &str,
    local_password: Option<&str>,
    limit: usize,
) -> io::Result<Vec<u8>> {
    http_request("GET", host, port, path, None, local_password, limit)
}

fn http_post(
    host: &str,
    port: u16,
    path: &str,
    body: Option<&[u8]>,
    local_password: Option<&str>,
    limit: usize,
) -> io::Result<Vec<u8>> {
    http_request("POST", host, port, path, body, local_password, limit)
}

fn http_put(
    host: &str,
    port: u16,
    path: &str,
    body: Option<&[u8]>,
    local_password: Option<&str>,
    limit: usize,
) -> io::Result<Vec<u8>> {
    http_request("PUT", host, port, path, body, local_password, limit)
}

fn http_request(
    method: &str,
    host: &str,
    port: u16,
    path: &str,
    body: Option<&[u8]>,
    local_password: Option<&str>,
    limit: usize,
) -> io::Result<Vec<u8>> {
    let (status, bytes) = http_request_status(
        method,
        host,
        port,
        path,
        body,
        local_password,
        &[],
        limit,
        false,
    )?;
    if !(200..300).contains(&status) {
        return Err(io::Error::other(format!(
            "HTTP request returned HTTP {status}."
        )));
    }
    Ok(bytes)
}

pub(crate) fn https_get_status(
    host: &str,
    port: u16,
    path: &str,
    headers: &[(String, String)],
    limit: usize,
) -> io::Result<(u32, Vec<u8>)> {
    http_request_status("GET", host, port, path, None, None, headers, limit, false)
}

pub(crate) fn https_post_status(
    host: &str,
    port: u16,
    path: &str,
    body: &[u8],
    headers: &[(String, String)],
    limit: usize,
) -> io::Result<(u32, Vec<u8>)> {
    http_request_status(
        "POST",
        host,
        port,
        path,
        Some(body),
        None,
        headers,
        limit,
        false,
    )
}

/// Builds the WinHTTP user agent and header block; caller values override JSON default.
fn request_headers(extra_headers: &[(String, String)]) -> io::Result<(String, String)> {
    let mut agent = "qSwitch/0.1".to_owned();
    let mut header_text = String::new();
    let mut has_content_type = false;
    for (name, value) in extra_headers {
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid HTTP request header.",
            ));
        }
        if name.eq_ignore_ascii_case("user-agent") {
            agent = value.clone();
        } else {
            has_content_type |= name.eq_ignore_ascii_case("content-type");
            header_text.push_str(name);
            header_text.push_str(": ");
            header_text.push_str(value);
            header_text.push_str("\r\n");
        }
    }
    if !has_content_type {
        header_text.insert_str(0, "Content-Type: application/json\r\n");
    }
    Ok((agent, header_text))
}

#[allow(clippy::too_many_arguments)]
fn http_request_status(
    method: &str,
    host: &str,
    port: u16,
    path: &str,
    body: Option<&[u8]>,
    local_password: Option<&str>,
    extra_headers: &[(String, String)],
    limit: usize,
    release_download: bool,
) -> io::Result<(u32, Vec<u8>)> {
    if release_download && (local_password.is_some() || !extra_headers.is_empty()) {
        return Err(io::Error::other(
            "Release downloads cannot carry credentials or headers.",
        ));
    }
    if local_password.is_some() && host != "127.0.0.1" {
        return Err(io::Error::other(
            "Local API credentials must stay on loopback.",
        ));
    }
    let check = |ok| {
        if ok != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    };
    let host = wide(host);
    let verb = wide(method);
    let path = wide(path);
    let (agent_text, header_text) = request_headers(extra_headers)?;
    let agent = wide(&agent_text);
    let headers_wide = wide(&header_text);
    let headers = (
        headers_wide.as_ptr(),
        (headers_wide.len().saturating_sub(1)) as u32,
    );
    unsafe {
        // Separate direct sessions; no proxy, cookies, or credential-bearing redirects.
        let session = HttpHandle::new(WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        ))?;
        if release_download {
            check(WinHttpSetTimeouts(session.0, 5000, 5000, 10000, 10000))?;
        } else {
            check(WinHttpSetTimeouts(session.0, 1000, 1000, 2000, 2000))?;
        }
        let connection = HttpHandle::new(WinHttpConnect(session.0, host.as_ptr(), port, 0))?;
        let request = HttpHandle::new(WinHttpOpenRequest(
            connection.0,
            verb.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let redirects = if release_download {
            WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP
        } else {
            WINHTTP_OPTION_REDIRECT_POLICY_NEVER
        };
        check(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirects as *const u32).cast(),
            4,
        ))?;
        let disable: u32 = WINHTTP_DISABLE_COOKIES
            | if release_download {
                0
            } else {
                WINHTTP_DISABLE_REDIRECTS
            }
            | if local_password.is_none() {
                WINHTTP_DISABLE_AUTHENTICATION
            } else {
                0
            };
        check(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&disable as *const u32).cast(),
            4,
        ))?;
        if let Some(password) = local_password {
            // Riot's self-signed local API only; public image downloads retain normal TLS checks.
            let security: u32 =
                SECURITY_FLAG_IGNORE_UNKNOWN_CA | SECURITY_FLAG_IGNORE_CERT_CN_INVALID;
            check(WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_SECURITY_FLAGS,
                (&security as *const u32).cast(),
                4,
            ))?;
            let user = wide("riot");
            let password = wide(password);
            check(WinHttpSetCredentials(
                request.0,
                WINHTTP_AUTH_TARGET_SERVER,
                WINHTTP_AUTH_SCHEME_BASIC,
                user.as_ptr(),
                password.as_ptr(),
                std::ptr::null_mut(),
            ))?;
        }
        check(WinHttpSendRequest(
            request.0,
            headers.0,
            headers.1,
            body.map_or(std::ptr::null(), |bytes| bytes.as_ptr().cast()),
            body.map_or(0, |bytes| bytes.len() as u32),
            body.map_or(0, |bytes| bytes.len() as u32),
            0,
        ))?;
        check(WinHttpReceiveResponse(request.0, std::ptr::null_mut()))?;
        let mut status: u32 = 0;
        let mut size = 4;
        check(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut size,
            std::ptr::null_mut(),
        ))?;
        let deadline = Instant::now() + Duration::from_secs(if release_download { 120 } else { 5 });
        let mut bytes = vec![];
        loop {
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "HTTP response timed out.",
                ));
            }
            let mut available = 0;
            check(WinHttpQueryDataAvailable(request.0, &mut available))?;
            if available == 0 {
                break;
            }
            if bytes.len() + available as usize > limit {
                return Err(io::Error::other("HTTP response exceeds its size limit."));
            }
            let offset = bytes.len();
            bytes.resize(offset + available as usize, 0);
            let mut read = 0;
            check(WinHttpReadData(
                request.0,
                bytes[offset..].as_mut_ptr().cast(),
                available,
                &mut read,
            ))?;
            bytes.truncate(offset + read as usize);
            if read == 0 {
                break;
            }
        }
        Ok((status, bytes))
    }
}

// Deliberately not Debug: the short-lived local API password must never enter logs.
struct LocalApi {
    pid: u32,
    port: u16,
    password: String,
}
fn parse_local_api(text: &str) -> io::Result<LocalApi> {
    let fields = text.trim().split(':').collect::<Vec<_>>();
    if fields.len() != 5
        || ![RIOT_ELECTRON, RIOT_SERVICE, "LeagueClient"].contains(&fields[0])
        || fields[4] != "https"
    {
        return Err(io::Error::other("Unsupported Riot local API lockfile."));
    }
    let pid = fields[1].parse::<u32>().ok().filter(|v| *v > 0);
    let port = fields[2].parse::<u16>().ok().filter(|v| *v > 0);
    match (pid, port) {
        (Some(pid), Some(port))
            if !fields[3].is_empty()
                && fields[3].len() <= 256
                && !fields[3].chars().any(char::is_control) =>
        {
            Ok(LocalApi {
                pid,
                port,
                password: fields[3].into(),
            })
        }
        _ => Err(io::Error::other(
            "Invalid Riot local API connection details.",
        )),
    }
}

fn icon_id(bytes: &[u8]) -> io::Result<u32> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| io::Error::other("Invalid Riot avatar metadata."))?;
    value
        .pointer("/userInfo/lol_account/profile_icon")
        .and_then(|v| v.as_u64())
        .and_then(|id| id.try_into().ok())
        .ok_or_else(|| io::Error::other("League icon is not available for the signed-in account."))
}

fn summoner_level(bytes: &[u8]) -> io::Result<u32> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| io::Error::other("Invalid Riot League level metadata."))?;
    value
        .pointer("/userInfo/lol_account/summoner_level")
        .and_then(|v| v.as_u64())
        .and_then(|level| level.try_into().ok())
        .filter(|level| *level > 0)
        .ok_or_else(|| io::Error::other("League level is not available for the signed-in account."))
}

fn read_lockfile(path: &Path) -> io::Result<LocalApi> {
    let mut text = String::new();
    fs::File::open(path)?.take(4097).read_to_string(&mut text)?;
    if text.len() > 4096 {
        return Err(io::Error::other("Local API lockfile is too large."));
    }
    parse_local_api(&text)
}

fn account_name(bytes: &[u8]) -> io::Result<String> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| io::Error::other("Invalid Riot account metadata."))?;
    let text = |pointer: &str| {
        value
            .pointer(pointer)
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let game_name = text("/userInfo/acct/game_name");
    let tag_line = text("/userInfo/acct/tag_line");
    let name = match (game_name, tag_line) {
        (Some(game), Some(tag)) => Some(format!("{game}#{tag}")),
        (Some(game), None) => Some(game),
        _ => text("/userInfo/preferred_username")
            .or_else(|| text("/userInfo/lol_account/summoner_name")),
    };
    let name = name.ok_or_else(|| io::Error::other("Riot account name is not available."))?;
    crate::profiles::validate_name(&name)
        .map_err(|_| io::Error::other("Riot account name cannot be used as a profile name."))
}

fn display_name(bytes: &[u8]) -> io::Result<String> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| io::Error::other("Invalid Riot display name metadata."))?;
    let text = |key: &str| {
        value
            .get(key)
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let name = match (text("gameName"), text("tagLine")) {
        (Some(game), Some(tag)) => format!("{game}#{tag}"),
        _ => return Err(io::Error::other("Riot display name is not available.")),
    };
    crate::profiles::validate_name(&name)
        .map_err(|_| io::Error::other("Riot display name cannot be used as a profile name."))
}

pub fn current_account_name() -> io::Result<String> {
    // Read only the Riot ID; never persist or log the response or credentials.
    let session = current_session()?;
    let from_session = account_name(&session);
    if let Ok(name) = &from_session
        && name.contains('#')
    {
        return Ok(name.clone());
    }
    let display = riot_local_get(RIOT_DISPLAY_NAME, 16 * 1024)
        .ok()
        .and_then(|bytes| display_name(&bytes).ok());
    match (display, from_session) {
        (Some(name), _) => Ok(name),
        (None, Ok(name)) => Ok(name),
        (None, Err(error)) => Err(error),
    }
}

fn riot_local_get(path: &str, limit: usize) -> io::Result<Vec<u8>> {
    let lockfile =
        known_folder(&FOLDERID_LocalAppData)?.join("Riot Games/Riot Client/Config/lockfile");
    let api = read_lockfile(&lockfile).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("Riot Client local API is unavailable: {e}"),
        )
    })?;
    if !processes(&[RIOT_SERVICE, RIOT_ELECTRON])?
        .iter()
        .any(|(pid, _)| *pid == api.pid)
    {
        return Err(io::Error::other("Riot Client is not running."));
    }
    http_get("127.0.0.1", api.port, path, Some(&api.password), limit)
}

fn current_session() -> io::Result<Vec<u8>> {
    riot_local_get(RIOT_AVATAR_SESSION, 512 * 1024)
}

fn current_icon() -> io::Result<u32> {
    // Read only the icon ID; never persist or log the response or credentials.
    icon_id(&current_session()?)
}

fn current_league_level() -> io::Result<u32> {
    // Read only the level; never persist or log the response or credentials.
    summoner_level(&current_session()?)
}

fn process_path(id: u32) -> io::Result<PathBuf> {
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    let process = Handle(raw);
    let mut buffer = vec![0u16; 1024];
    let mut len = buffer.len() as u32;
    if unsafe { QueryFullProcessImageNameW(process.0, 0, buffer.as_mut_ptr(), &mut len) } == 0 {
        return Err(io::Error::last_os_error());
    }
    buffer.truncate(len as usize);
    Ok(PathBuf::from(OsString::from_wide(&buffer)))
}

fn ranked_rank(bytes: &[u8]) -> io::Result<Option<String>> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| io::Error::other("Invalid League ranked metadata."))?;
    let Some(queue) = value.pointer("/queueMap/RANKED_SOLO_5x5") else {
        return Ok(None);
    };
    let tier = queue
        .get("tier")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_ascii_uppercase();
    let tier = match tier.as_str() {
        "IRON" => "Iron",
        "BRONZE" => "Bronze",
        "SILVER" => "Silver",
        "GOLD" => "Gold",
        "PLATINUM" => "Platinum",
        "EMERALD" => "Emerald",
        "DIAMOND" => "Diamond",
        "MASTER" => "Master",
        "GRANDMASTER" => "Grandmaster",
        "CHALLENGER" => "Challenger",
        _ => return Ok(None),
    };
    let division = match queue
        .get("division")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
    {
        "I" => " 1",
        "II" => " 2",
        "III" => " 3",
        "IV" => " 4",
        _ => "",
    };
    Ok(Some(format!("{tier}{division}")))
}

fn league_api() -> io::Result<LocalApi> {
    let running = processes(&["LeagueClient", "LeagueClientUx"])?;
    let (pid, _) = running
        .first()
        .ok_or_else(|| io::Error::other("League Client is not running."))?;
    let mut lockfile = process_path(*pid)?;
    lockfile.set_file_name("lockfile");
    let api = read_lockfile(&lockfile).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("League Client local API is unavailable: {e}"),
        )
    })?;
    if !running.iter().any(|(pid, _)| *pid == api.pid) {
        return Err(io::Error::other("League Client API PID mismatch."));
    }
    Ok(api)
}

fn league_get(path: &str, limit: usize) -> io::Result<Vec<u8>> {
    let api = league_api()?;
    http_get("127.0.0.1", api.port, path, Some(&api.password), limit)
}

fn league_post(path: &str, body: Option<&[u8]>) -> io::Result<Vec<u8>> {
    let api = league_api()?;
    http_post(
        "127.0.0.1",
        api.port,
        path,
        body,
        Some(&api.password),
        64 * 1024,
    )
}

fn league_put(path: &str, body: Option<&[u8]>) -> io::Result<Vec<u8>> {
    let api = league_api()?;
    http_put(
        "127.0.0.1",
        api.port,
        path,
        body,
        Some(&api.password),
        64 * 1024,
    )
}

fn current_league_rank() -> io::Result<Option<String>> {
    let api = league_api()?;
    let bytes = http_get(
        "127.0.0.1",
        api.port,
        LEAGUE_RANKED_STATS,
        Some(&api.password),
        256 * 1024,
    )?;
    // Read only the rank; never persist or log the response or credentials.
    ranked_rank(&bytes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeagueQueue {
    SoloDuo,
    Flex,
    Normal,
    Swiftplay,
    AramMayhem,
    Arena,
}

/// Level below which ranked queues are locked and normal/swiftplay replace them.
const UNRANKED_QUEUE_LEVEL: u32 = 30;

impl LeagueQueue {
    /// Queues offered in the picker for a profile's last known League level.
    pub fn options(level: Option<u32>) -> &'static [Self] {
        if level.is_some_and(|level| level < UNRANKED_QUEUE_LEVEL) {
            &[Self::Normal, Self::Swiftplay, Self::AramMayhem, Self::Arena]
        } else {
            &[Self::SoloDuo, Self::Flex, Self::AramMayhem, Self::Arena]
        }
    }

    pub fn id(self) -> u32 {
        match self {
            Self::SoloDuo => 420,
            Self::Flex => 440,
            Self::Normal => 430,
            Self::Swiftplay => 480,
            Self::AramMayhem => 2400,
            Self::Arena => 1750,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SoloDuo => "SOLO/DUO",
            Self::Flex => "FLEX",
            Self::Normal => "NORMAL",
            Self::Swiftplay => "SWIFTPLAY",
            Self::AramMayhem => "ARAM MAYHEM",
            Self::Arena => "ARENA",
        }
    }

    fn uses_roles(self) -> bool {
        matches!(self, Self::SoloDuo | Self::Flex | Self::Normal)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeagueRole {
    Top,
    Jungle,
    Mid,
    Bottom,
    Support,
    Fill,
}

impl LeagueRole {
    pub const ALL: [Self; 6] = [
        Self::Top,
        Self::Jungle,
        Self::Mid,
        Self::Bottom,
        Self::Support,
        Self::Fill,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "TOP",
            Self::Jungle => "JUNGLE",
            Self::Mid => "MID",
            Self::Bottom => "BOT",
            Self::Support => "SUPPORT",
            Self::Fill => "FILL",
        }
    }

    fn api(self) -> &'static str {
        match self {
            Self::Top => "TOP",
            Self::Jungle => "JUNGLE",
            Self::Mid => "MIDDLE",
            Self::Bottom => "BOTTOM",
            Self::Support => "UTILITY",
            Self::Fill => "FILL",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeagueRoles {
    pub first: LeagueRole,
    pub second: LeagueRole,
}

impl Default for LeagueRoles {
    fn default() -> Self {
        Self {
            first: LeagueRole::Top,
            second: LeagueRole::Jungle,
        }
    }
}

impl LeagueRoles {
    pub fn select(&mut self, first_slot: bool, role: LeagueRole) {
        if first_slot {
            if self.second == role {
                self.second = self.first;
            }
            self.first = role;
        } else {
            if self.first == role {
                self.first = self.second;
            }
            self.second = role;
        }
    }
}

fn queue_lobby_body(queue: LeagueQueue) -> String {
    serde_json::json!({ "queueId": queue.id() }).to_string()
}

fn role_preferences_body(roles: LeagueRoles) -> String {
    serde_json::json!({
        "firstPreference": roles.first.api(),
        "secondPreference": roles.second.api(),
    })
    .to_string()
}

fn gameflow_phase(bytes: &[u8]) -> io::Result<String> {
    serde_json::from_slice(bytes).map_err(|_| io::Error::other("Invalid League gameflow phase."))
}

fn json_true(bytes: &[u8]) -> bool {
    serde_json::from_slice::<bool>(bytes).unwrap_or(false)
}

fn lobby_matches_queue(bytes: &[u8], queue: LeagueQueue) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .and_then(|value| {
            value
                .pointer("/gameConfig/queueId")
                .and_then(|id| id.as_u64())
        })
        .is_some_and(|id| id == u64::from(queue.id()))
}

fn lobby_started_message(queue: LeagueQueue, start_queue: bool) -> String {
    if start_queue {
        format!(
            "Entered the {} lobby and started matchmaking.",
            queue.label()
        )
    } else {
        format!(
            "Entered the {} lobby. Matchmaking was not started.",
            queue.label()
        )
    }
}

fn enter_league_lobby(
    queue: LeagueQueue,
    roles: LeagueRoles,
    start_queue: bool,
    stop: &AtomicBool,
) -> io::Result<String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    let body = queue_lobby_body(queue);
    let roles_body = role_preferences_body(roles);
    let mut lobby_ready = false;
    let mut roles_ready = !queue.uses_roles();
    let mut lobby_stable_since: Option<Instant> = None;
    let mut last_lobby_post: Option<Instant> = None;
    let mut last_error = None;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
        }
        if processes(&["LeagueClient"])?.is_empty() {
            return Err(io::Error::other(
                "League Client closed before the lobby could start.",
            ));
        }
        // Gameflow can report "None" before login finishes; current-summoner confirms the account is in.
        if let Ok(bytes) = league_get(LEAGUE_GAMEFLOW_PHASE, 1024)
            && let Ok(phase) = gameflow_phase(&bytes)
            && league_get(LEAGUE_CURRENT_SUMMONER, 16 * 1024).is_ok()
        {
            match phase.as_str() {
                "None" | "Lobby" => {
                    let lobby_unlocked = league_get(LEAGUE_LOBBY_CONFIG_READY, 64)
                        .ok()
                        .is_some_and(|bytes| json_true(&bytes));
                    // The client can accept the lobby and then discard it while it finishes
                    // starting up ("removed from the party"), which only shows up on a re-read.
                    let lobby_present = league_get(LEAGUE_LOBBY, 512 * 1024)
                        .ok()
                        .is_some_and(|bytes| lobby_matches_queue(&bytes, queue));
                    if lobby_present {
                        let since = *lobby_stable_since.get_or_insert_with(Instant::now);
                        if !lobby_ready
                            && phase == "Lobby"
                            && since.elapsed() >= Duration::from_secs(2)
                        {
                            log::debug!("game.queue.lobby_confirmed queue={}", queue.id());
                            lobby_ready = true;
                            last_error = None;
                        }
                    } else {
                        lobby_stable_since = None;
                        if lobby_ready {
                            log::debug!("game.queue.lobby_lost queue={}", queue.id());
                            lobby_ready = false;
                            roles_ready = !queue.uses_roles();
                        }
                    }
                    let can_post =
                        last_lobby_post.is_none_or(|at| at.elapsed() >= Duration::from_secs(2));
                    if !lobby_present && !lobby_ready && lobby_unlocked && can_post {
                        last_lobby_post = Some(Instant::now());
                        match league_post(LEAGUE_LOBBY, Some(body.as_bytes())) {
                            Ok(_) => {
                                log::debug!("game.queue.lobby_created queue={}", queue.id());
                            }
                            Err(error) => {
                                log::debug!(
                                    "game.queue.retry stage=lobby queue={} error={error}",
                                    queue.id()
                                );
                                last_error = Some(format!(
                                    "League rejected the {} lobby: {error}",
                                    queue.label()
                                ));
                            }
                        }
                    }
                    if lobby_ready && !roles_ready {
                        match league_put(
                            LEAGUE_LOBBY_POSITION_PREFERENCES,
                            Some(roles_body.as_bytes()),
                        ) {
                            Ok(_) => {
                                log::debug!(
                                    "game.queue.roles_set queue={} first={} second={}",
                                    queue.id(),
                                    roles.first.api(),
                                    roles.second.api()
                                );
                                roles_ready = true;
                                last_error = None;
                            }
                            Err(error) => {
                                log::debug!(
                                    "game.queue.retry stage=roles queue={} error={error}",
                                    queue.id()
                                );
                                last_error = Some(format!(
                                    "the {} lobby opened, but roles could not be set: {error}",
                                    queue.label()
                                ));
                                if let Ok(bytes) = league_get(LEAGUE_GAMEFLOW_PHASE, 1024)
                                    && let Ok(phase) = gameflow_phase(&bytes)
                                    && phase == "None"
                                {
                                    lobby_ready = false;
                                }
                            }
                        }
                    }
                    if lobby_ready && roles_ready && !start_queue {
                        log::debug!("game.queue.lobby_only queue={}", queue.id());
                        return Ok(lobby_started_message(queue, false));
                    }
                    if lobby_ready && roles_ready {
                        match league_post(LEAGUE_LOBBY_SEARCH, None) {
                            Ok(_) => {
                                // Make sure the queue actually started: the lobby can be
                                // dropped right after the search request is accepted.
                                thread::sleep(Duration::from_millis(1500));
                                let found = league_get(LEAGUE_GAMEFLOW_PHASE, 1024)
                                    .ok()
                                    .and_then(|bytes| gameflow_phase(&bytes).ok())
                                    .is_some_and(|phase| {
                                        matches!(
                                            phase.as_str(),
                                            "Matchmaking"
                                                | "ReadyCheck"
                                                | "ChampSelect"
                                                | "InProgress"
                                        )
                                    });
                                if found {
                                    log::debug!("game.queue.search_started queue={}", queue.id());
                                    return Ok(lobby_started_message(queue, true));
                                }
                                lobby_ready = false;
                                lobby_stable_since = None;
                                roles_ready = !queue.uses_roles();
                                last_error = Some(format!(
                                    "the {} lobby closed before matchmaking could start.",
                                    queue.label()
                                ));
                            }
                            Err(error) => {
                                log::debug!(
                                    "game.queue.retry stage=search queue={} error={error}",
                                    queue.id()
                                );
                                last_error = Some(format!(
                                    "the {} lobby opened, but matchmaking could not start: {error}",
                                    queue.label()
                                ));
                                // The lobby can disappear while the client is still settling; rebuild it.
                                if let Ok(bytes) = league_get(LEAGUE_GAMEFLOW_PHASE, 1024)
                                    && let Ok(phase) = gameflow_phase(&bytes)
                                    && phase == "None"
                                {
                                    lobby_ready = false;
                                    roles_ready = !queue.uses_roles();
                                }
                            }
                        }
                    }
                }
                "Matchmaking" | "ReadyCheck" | "ChampSelect" | "InProgress" | "Reconnect"
                | "WaitingForStats" | "PreEndOfGame" | "EndOfGame" | "TerminatedInError" => {
                    return Ok(format!(
                        "League is already in {phase}; the {} queue was not started.",
                        queue.label()
                    ));
                }
                _ => {}
            }
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                last_error.unwrap_or_else(|| {
                    format!(
                        "League did not become ready for the {} lobby within 2 minutes.",
                        queue.label()
                    )
                }),
            ));
        }
        thread::sleep(Duration::from_millis(1000));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeagueJoin {
    pub friend: String,
    pub puuid: String,
    pub party_id: String,
}

fn party_join_path(id: &str) -> io::Result<String> {
    if !crate::chat::valid_party_id(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid League party identifier.",
        ));
    }
    Ok(format!("/lol-lobby/v2/party/{id}/join"))
}

fn friend_party(bytes: &[u8], target: &LeagueJoin) -> io::Result<bool> {
    let friends: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| io::Error::other("League returned an unreadable friend list."))?;
    let friends = friends
        .as_array()
        .ok_or_else(|| io::Error::other("League returned an unreadable friend list."))?;
    let Some(friend) = friends
        .iter()
        .find(|friend| friend.get("puuid").and_then(|v| v.as_str()) == Some(&target.puuid))
    else {
        return Ok(false);
    };
    Ok(friend
        .get("lol")
        .and_then(crate::chat::league_party)
        .as_ref()
        .map(|party| party.id.as_str())
        == Some(&target.party_id)
        && !matches!(
            friend.get("availability").and_then(|v| v.as_str()),
            Some("offline" | "mobile")
        ))
}

fn joined_party(bytes: &[u8], party_id: &str) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .is_some_and(|lobby| lobby.get("partyId").and_then(|v| v.as_str()) == Some(party_id))
}

fn join_league_friend(name: &str, target: &LeagueJoin, stop: &AtomicBool) -> io::Result<String> {
    let path = party_join_path(&target.party_id)?;
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut requested = false;
    let mut last_error = "The client or friend's open lobby is not ready.".to_owned();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
        }
        if processes(&["LeagueClient"])?.is_empty() {
            return Err(io::Error::other(
                "League Client closed before the lobby could be joined.",
            ));
        }
        // The launch path restored this saved profile; legacy profile names need not be Riot IDs.
        let account_ready = league_get(LEAGUE_CURRENT_SUMMONER, 16 * 1024).is_ok()
            && league_get(LEAGUE_LOBBY_CONFIG_READY, 64).is_ok_and(|bytes| json_true(&bytes));
        if account_ready {
            if league_get(LEAGUE_LOBBY, 64 * 1024)
                .is_ok_and(|bytes| joined_party(&bytes, &target.party_id))
            {
                return Ok(format!(
                    "Joined {}'s League lobby as {name}. Keep qSwitch open until League exits.",
                    target.friend
                ));
            }
            if !requested {
                if let Ok(bytes) = league_get(LEAGUE_GAMEFLOW_PHASE, 1024)
                    && let Ok(phase) = gameflow_phase(&bytes)
                    && !matches!(phase.as_str(), "None" | "Lobby")
                {
                    return Err(io::Error::other(
                        "League is already in a queue or game; the friend's lobby was not joined.",
                    ));
                }
                if league_get(LEAGUE_FRIENDS, 512 * 1024)
                    .is_ok_and(|bytes| friend_party(&bytes, target).unwrap_or(false))
                {
                    let api = league_api()?;
                    match http_request_status(
                        "POST",
                        "127.0.0.1",
                        api.port,
                        &path,
                        None,
                        Some(&api.password),
                        &[],
                        64 * 1024,
                        false,
                    ) {
                        Ok((status, _)) if (200..300).contains(&status) => {
                            requested = true;
                            last_error = "League accepted the request but has not confirmed the requested party.".to_owned();
                        }
                        Ok((423 | 429 | 500..=599, _)) => {
                            last_error =
                                "League temporarily locked the lobby join request.".to_owned()
                        }
                        Ok((status, _)) => {
                            return Err(io::Error::other(format!(
                                "League rejected the lobby join (HTTP {status}). The lobby may be closed, full, or unavailable to this account."
                            )));
                        }
                        Err(error) => {
                            last_error = format!("League lobby join request failed: {error}")
                        }
                    }
                } else {
                    last_error = "The friend is no longer advertising that open lobby to this account; it may be closed, full, or changed.".to_owned();
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "Could not join {}'s lobby within 2 minutes. {last_error}",
                    target.friend
                ),
            ));
        }
        thread::sleep(Duration::from_secs(1));
    }
}

fn version_parts(text: &str) -> Option<(u64, u64, u64)> {
    let text = text.trim().trim_start_matches(['v', 'V']);
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn newer_version(latest: &str, current: &str) -> Option<String> {
    let latest_parts = version_parts(latest)?;
    let current_parts = version_parts(current)?;
    if latest_parts > current_parts {
        let (major, minor, patch) = latest_parts;
        Some(format!("v{major}.{minor}.{patch}"))
    } else {
        None
    }
}

fn release_asset_path(version: &str) -> String {
    format!("{RELEASE_REPO}/download/{version}/{UPDATE_ASSET}")
}

fn release_asset(value: &serde_json::Value, version: &str) -> Option<UpdateAsset> {
    let url = format!("https://{RELEASE_HOST}{}", release_asset_path(version));
    let asset = value.get("assets")?.as_array()?.iter().find(|asset| {
        asset.get("name").and_then(|v| v.as_str()) == Some(UPDATE_ASSET)
            && asset.get("state").and_then(|v| v.as_str()) == Some("uploaded")
            && asset.get("browser_download_url").and_then(|v| v.as_str()) == Some(url.as_str())
    })?;
    let size = usize::try_from(asset.get("size")?.as_u64()?).ok()?;
    if !(1..=MAX_UPDATE_BYTES).contains(&size) {
        return None;
    }
    let digest = asset.get("digest")?.as_str()?.strip_prefix("sha256:")?;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut sha256 = [0; 32];
    for (index, byte) in sha256.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&digest[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(UpdateAsset { size, sha256 })
}

fn parse_latest_release(
    bytes: &[u8],
    current_version: &str,
) -> io::Result<Option<AvailableUpdate>> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| io::Error::other("Invalid release metadata."))?;
    if ["draft", "prerelease"]
        .iter()
        .any(|key| value.get(key).and_then(|v| v.as_bool()) == Some(true))
    {
        return Ok(None);
    }
    let tag = value
        .get("tag_name")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let Some(version) = newer_version(tag, current_version) else {
        return Ok(None);
    };
    let url = value
        .get("html_url")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    if url != format!("https://{RELEASE_HOST}{RELEASE_REPO}/tag/{version}") {
        return Err(io::Error::other("Unsupported release link."));
    }
    Ok(Some(AvailableUpdate {
        asset: release_asset(&value, &version),
        version,
        url: url.to_owned(),
    }))
}

pub fn check_for_update() -> io::Result<Option<AvailableUpdate>> {
    let bytes = http_get(UPDATE_HOST, 443, UPDATE_PATH, None, 256 * 1024)?;
    parse_latest_release(&bytes, env!("CARGO_PKG_VERSION"))
}

fn verify_update(bytes: &[u8], asset: &UpdateAsset) -> io::Result<()> {
    if bytes.len() != asset.size {
        return Err(io::Error::other("The update download is incomplete."));
    }
    let mut hash = [0; 32];
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            std::ptr::null(),
            0,
            bytes.as_ptr(),
            bytes.len() as u32,
            hash.as_mut_ptr(),
            hash.len() as u32,
        )
    };
    if status < 0 {
        return Err(io::Error::other(format!(
            "Could not verify the update (0x{status:08x})."
        )));
    }
    if hash != asset.sha256 {
        return Err(io::Error::other(
            "The downloaded update failed its SHA-256 check.",
        ));
    }
    Ok(())
}

fn require_idle_for_update() -> io::Result<()> {
    if !processes(&[
        Product::League.process(),
        Product::Tft.process(),
        Product::Valorant.process(),
        "League of Legends",
    ])?
    .is_empty()
    {
        return Err(io::Error::other(
            "Close the running game before updating qSwitch.",
        ));
    }
    Ok(())
}

fn update_directory(exe: &Path, parent_pid: u32) -> PathBuf {
    exe.with_file_name(format!(".qswitch-update-{parent_pid}"))
}

fn replace_executable(
    exe: &Path,
    parent_pid: u32,
    bytes: &[u8],
    restart: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let staging = update_directory(exe, parent_pid);
    fs::create_dir(&staging)?;
    let new = staging.join(UPDATE_ASSET);
    let old = staging.join("previous.exe");
    let prepared = (|| {
        let mut file = fs::File::create_new(&new)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        // Windows lets us rename the running image, then the new process removes it after exit.
        retry(|| fs::rename(exe, &old))
    })();
    let result = prepared.and_then(|()| {
        let installed = retry(|| fs::rename(&new, exe)).and_then(|()| restart(exe));
        if let Err(error) = installed {
            if let Err(rollback) = retry(|| fs::rename(&old, exe)) {
                return Err(io::Error::other(format!(
                    "Update failed: {error}. Restore the previous executable at {} ({rollback}).",
                    old.display()
                )));
            }
            return Err(error);
        }
        Ok(())
    });
    if result.is_err() {
        let _ = fs::remove_file(&new);
        let _ = fs::remove_dir(&staging);
    }
    result
}

fn download_update(update: &AvailableUpdate) -> io::Result<Vec<u8>> {
    let asset = update
        .asset
        .as_ref()
        .ok_or_else(|| io::Error::other("A verified update is not available for this build."))?;
    let (status, bytes) = http_request_status(
        "GET",
        RELEASE_HOST,
        443,
        &release_asset_path(&update.version),
        None,
        None,
        &[],
        asset.size,
        true,
    )?;
    if status != 200 {
        return Err(io::Error::other(format!(
            "Update download returned HTTP {status}."
        )));
    }
    verify_update(&bytes, asset)?;
    Ok(bytes)
}

pub fn install_update(update: &AvailableUpdate) -> io::Result<()> {
    if !update.can_install() {
        return Err(io::Error::other(
            "A verified update is not available for this build.",
        ));
    }
    require_idle_for_update()?;
    let bytes = download_update(update)?;
    require_idle_for_update()?;

    let exe = std::env::current_exe()?;
    let parent_pid = std::process::id();
    replace_executable(&exe, parent_pid, &bytes, |exe| {
        Command::new(exe)
            .arg(UPDATED_FROM_ARG)
            .arg(parent_pid.to_string())
            .spawn()?;
        Ok(())
    })
}

pub fn wait_for_update_parent(parent_pid: u32) -> io::Result<()> {
    if parent_pid == 0 || parent_pid == std::process::id() {
        return Err(io::Error::other("Invalid qSwitch update process."));
    }
    let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, parent_pid) };
    if raw.is_null() {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            Ok(())
        } else {
            Err(error)
        };
    }
    let process = Handle(raw);
    match unsafe { WaitForSingleObject(process.0, 15_000) } {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_TIMEOUT => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "The previous qSwitch process is still running.",
        )),
        _ => Err(io::Error::last_os_error()),
    }
}

fn remove_previous_executable(exe: &Path, parent_pid: u32) -> io::Result<()> {
    let staging = update_directory(exe, parent_pid);
    let metadata = fs::symlink_metadata(&staging)?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other("Invalid qSwitch update folder."));
    }
    retry(|| match fs::remove_file(staging.join("previous.exe")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    })?;
    fs::remove_dir(staging)
}

pub fn finish_update(parent_pid: u32) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    remove_previous_executable(&exe, parent_pid).map_err(|error| {
        io::Error::other(format!(
            "qSwitch updated, but could not clean up the previous executable in {}: {error}",
            update_directory(&exe, parent_pid).display()
        ))
    })
}

pub const INSTALL_HOSTS_ARG: &str = "--install-hosts-entry";

pub fn open_url(url: &str) -> io::Result<()> {
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let operation = wide("open");
    let file = wide(url);
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn hosts_path() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join(r"System32\drivers\etc\hosts")
}

pub fn install_localhost_hosts_entry() -> io::Result<()> {
    ensure_hosts_entry(&hosts_path(), crate::deceive::LOCALHOST_DOMAIN)?;
    let _ = Command::new("ipconfig")
        .arg("/flushdns")
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    Ok(())
}

fn ensure_hosts_entry(path: &Path, domain: &str) -> io::Result<()> {
    let existing = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "Could not read the Windows hosts file {}: {error}",
                    path.display()
                ),
            ));
        }
    };
    let mut found = false;
    if let Some(bytes) = &existing {
        for line in bytes.split(|byte| *byte == b'\n') {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            let line = match line.iter().position(|byte| *byte == b'#') {
                Some(index) => &line[..index],
                None => line,
            };
            let text = String::from_utf8_lossy(line);
            let mut fields = text.split_whitespace();
            let Some(ip) = fields.next() else {
                continue;
            };
            if fields.any(|host| host.eq_ignore_ascii_case(domain)) {
                if ip != "127.0.0.1" {
                    return Err(io::Error::other(format!(
                        "The Windows hosts file maps {domain} to {ip}. Change it to 127.0.0.1 or remove that line, then try again."
                    )));
                }
                found = true;
            }
        }
    }
    if found {
        return Ok(());
    }
    let mut append = Vec::new();
    if let Some(bytes) = &existing
        && !bytes.is_empty()
        && !bytes.ends_with(b"\n")
    {
        append.extend_from_slice(if bytes.ends_with(b"\r") {
            &b"\n"[..]
        } else {
            &b"\r\n"[..]
        });
    }
    append.extend_from_slice(format!("127.0.0.1 {domain}\r\n").as_bytes());
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "Could not open the Windows hosts file {}: {error}",
                    path.display()
                ),
            )
        })?;
    file.write_all(&append).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "Could not add the hosts entry to {}: {error}",
                path.display()
            ),
        )
    })?;
    file.flush().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "Could not save the Windows hosts file {}: {error}",
                path.display()
            ),
        )
    })
}

fn install_hosts_elevated() -> io::Result<()> {
    let domain = crate::deceive::LOCALHOST_DOMAIN;
    let exe = std::env::current_exe()?;
    let exe_wide: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let verb = wide("runas");
    let params = wide(INSTALL_HOSTS_ARG);
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = exe_wide.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = SW_HIDE;
    let started = unsafe { ShellExecuteExW(&mut info) };
    if started == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "Administrator approval was canceled. Turn on Appear as offline again and approve the prompt, or add '127.0.0.1 {domain}' to the Windows hosts file or switch DNS."
                ),
            ));
        }
        return Err(io::Error::new(
            error.kind(),
            format!(
                "Could not start the administrator helper: {error}. Add '127.0.0.1 {domain}' to the Windows hosts file or switch DNS."
            ),
        ));
    }
    if info.hProcess.is_null() {
        return Err(io::Error::other(
            "Windows did not return the administrator helper process.",
        ));
    }
    let process = Handle(info.hProcess);
    let wait = unsafe { WaitForSingleObject(process.0, 60_000) };
    if wait != WAIT_OBJECT_0 {
        return Err(if wait == WAIT_TIMEOUT {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "Timed out waiting for the administrator helper.",
            )
        } else {
            io::Error::last_os_error()
        });
    }
    let mut code = 0u32;
    if unsafe { GetExitCodeProcess(process.0, &mut code) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if code != 0 {
        return Err(io::Error::other(format!(
            "The administrator helper could not update the Windows hosts file. Add '127.0.0.1 {domain}' to the hosts file (remove any conflicting line) or switch DNS, then try again."
        )));
    }
    Ok(())
}

pub fn ensure_localhost_resolution() -> io::Result<()> {
    if crate::deceive::localhost_resolution_ok() {
        return Ok(());
    }
    log::info!("hosts.install.begin");
    install_hosts_elevated()?;
    for attempt in 0..10 {
        if crate::deceive::localhost_resolution_ok() {
            log::info!("hosts.install.complete attempt={attempt}");
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }
    log::error!("hosts.install.unresolved");
    Err(io::Error::other(format!(
        "Added the hosts entry, but {} still does not resolve to 127.0.0.1. Switch DNS (for example to 1.1.1.1) or check the Windows hosts file, then try again.",
        crate::deceive::LOCALHOST_DOMAIN
    )))
}

pub(crate) fn download_icon(id: u32) -> io::Result<Vec<u8>> {
    let versions = http_get(ICON_HOST, 443, "/api/versions.json", None, 64 * 1024)?;
    let versions: Vec<String> = serde_json::from_slice(&versions)
        .map_err(|_| io::Error::other("Invalid public icon version list."))?;
    let version = versions
        .first()
        .filter(|v| valid_icon_version(v))
        .ok_or_else(|| io::Error::other("Unsupported public icon version."))?;
    http_get(
        ICON_HOST,
        443,
        &format!("/cdn/{version}/img/profileicon/{id}.png"),
        None,
        2 * 1024 * 1024,
    )
}

fn valid_icon_version(version: &str) -> bool {
    version.len() <= 32
        && version.split('.').count() == 3
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
}

fn capture_icon() -> Option<u32> {
    match current_icon() {
        Ok(id) => {
            log::debug!("avatar.metadata.ready icon_id={id}");
            Some(id)
        }
        Err(error) => {
            log::warn!("avatar.metadata.unavailable error={error}");
            None
        }
    }
}

fn update_avatar(store: &Store, name: &str, icon: Option<u32>, clear_previous: bool) -> bool {
    let update = (|| {
        if clear_previous {
            store.clear_avatar(name)?;
        }
        let id =
            icon.ok_or_else(|| io::Error::other("Riot Client did not provide a League icon."))?;
        let bytes = match store.cached_icon(id)? {
            Some(bytes) => bytes,
            None => download_icon(id)?,
        };
        store.set_avatar(name, id, &bytes)
    })();
    if let Err(error) = update {
        log::warn!("avatar.update.failed profile={name:?} error={error}");
        false
    } else {
        log::debug!("avatar.update.complete profile={name:?}");
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Product {
    League,
    Tft,
    Valorant,
}
impl Product {
    pub fn args(self) -> &'static [&'static str] {
        match self {
            Self::League => LEAGUE_ARGS,
            Self::Tft => TFT_ARGS,
            Self::Valorant => VALORANT_ARGS,
        }
    }
    fn process(self) -> &'static str {
        match self {
            Self::League => "LeagueClient",
            Self::Tft => "TFTClient-Win64-Shipping",
            Self::Valorant => "VALORANT-Win64-Shipping",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::League => "League",
            Self::Tft => "TFT",
            Self::Valorant => "Valorant",
        }
    }
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::League => "league",
            Self::Tft => "tft",
            Self::Valorant => "valorant",
        }
    }
    pub(crate) fn from_key(key: &str) -> Option<Self> {
        match key {
            "league" => Some(Self::League),
            "tft" => Some(Self::Tft),
            "valorant" => Some(Self::Valorant),
            _ => None,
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

pub(crate) fn known_folder(id: &GUID) -> io::Result<PathBuf> {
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

pub fn recover_sessions(store: &Store) -> io::Result<()> {
    store.recover_sessions(|| {
        if !processes(RIOT_PROCESSES)?.is_empty() {
            return Err(io::Error::other(
                "Close Riot Client and any running Riot games before qSwitch restores the interrupted session.",
            ));
        }
        Ok(())
    })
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

pub(crate) fn game_process_running(product: Product) -> bool {
    processes(&[product.process()]).is_ok_and(|matches| !matches.is_empty())
}

pub(crate) fn any_riot_process_running() -> bool {
    processes(RIOT_PROCESSES)
        .map(|found| !found.is_empty())
        .unwrap_or(false)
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

fn spawn_client(path: PathBuf, args: &[String]) -> io::Result<()> {
    // Arguments are only fixed product flags and the local proxy URL, never credentials.
    log::info!("client.spawn path={} args={args:?}", path.display());
    let child = Command::new(path)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    log::debug!("client.spawned pid={}", child.id());
    Ok(())
}

fn launch_args(product: Product, offline_port: Option<u16>) -> Vec<String> {
    let mut args: Vec<String> = product.args().iter().map(|arg| (*arg).to_owned()).collect();
    if let Some(port) = offline_port {
        args.push(format!("--client-config-url=http://127.0.0.1:{port}"));
    }
    args
}

#[derive(Clone)]
pub enum Operation {
    Save {
        name: String,
        note: String,
        overwrite: bool,
    },
    Prepare,
    Launch {
        name: String,
        product: Product,
        queue: Option<LeagueQueue>,
        roles: LeagueRoles,
        start_queue: bool,
        join: Option<LeagueJoin>,
    },
    Resume {
        name: String,
        product: Product,
    },
    SetNote {
        name: String,
        note: String,
    },
    Delete(String),
}

pub struct OperationProgress {
    pub message: String,
    pub error: bool,
    pub game_started: bool,
}

fn game_progress(message: String, error: bool) -> OperationProgress {
    OperationProgress {
        message,
        error,
        game_started: true,
    }
}

fn clear_active_launch(store: &Store) {
    if let Err(error) = store.clear_active_launch() {
        log::warn!("active_launch.clear.failed error={error}");
    }
}

pub fn detect_resume(store: &Store) -> (Option<Operation>, Option<String>) {
    detect_resume_with(store, game_process_running, current_account_name)
}

fn verified_resume_profile(store: &Store, account: io::Result<String>) -> Option<String> {
    let account = account.ok()?;
    let (name, tag) = account.split_once('#')?;
    if name.is_empty() || tag.is_empty() || tag.contains('#') {
        return None;
    }
    let profile = store.existing(&account).ok().flatten()?;
    store.profile(&profile).ok()?;
    Some(profile)
}

fn detect_resume_with(
    store: &Store,
    running: impl Fn(Product) -> bool,
    account: impl Fn() -> io::Result<String>,
) -> (Option<Operation>, Option<String>) {
    let marker = match store.active_launch() {
        Ok(marker) => marker,
        Err(error) => {
            log::warn!("launch.resume.marker.invalid error={error}");
            clear_active_launch(store);
            return (
                None,
                Some("An unfinished launch marker was unreadable and was cleared.".into()),
            );
        }
    };
    if let Some((key, name)) = marker {
        let Some(product) = Product::from_key(&key) else {
            clear_active_launch(store);
            return (
                None,
                Some("An unfinished launch marker was invalid and was cleared.".into()),
            );
        };
        if !running(product) {
            return (
                None,
                Some(format!(
                    "Unfinished {} launch or backup for {name}. The launch marker was kept. Save the current login before switching if Riot is still signed in as {name}.",
                    product.label()
                )),
            );
        }
        if let Err(error) = store.profile(&name) {
            return (
                None,
                Some(format!(
                    "Could not open the saved profile {name} to resume {}: {error} The launch marker was kept.",
                    product.label()
                )),
            );
        }
        if verified_resume_profile(store, account())
            .is_some_and(|profile| profile.to_uppercase() == name.to_uppercase())
        {
            log::info!(
                "launch.resume.detected profile={name:?} product={}",
                product.label()
            );
            return (Some(Operation::Resume { name, product }), None);
        }
        clear_active_launch(store);
        log::warn!(
            "launch.resume.unverified profile={name:?} product={}",
            product.label()
        );
        return (
            None,
            Some(format!(
                "Could not verify that {} is signed in as {name}. qSwitch cleared the launch marker and will skip backup.",
                product.label()
            )),
        );
    }
    for product in [Product::League, Product::Tft, Product::Valorant] {
        if running(product) {
            if let Some(profile) = verified_resume_profile(store, account()) {
                log::info!(
                    "launch.resume.matched_profile profile={profile:?} product={}",
                    product.label()
                );
                return (
                    Some(Operation::Resume {
                        name: profile,
                        product,
                    }),
                    None,
                );
            }
            return (
                None,
                Some(format!(
                    "{} is already running outside qSwitch. Close it before launching or switching profiles.",
                    product.label()
                )),
            );
        }
    }
    (None, None)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendIcon {
    pub name: String,
    pub icon: Option<u32>,
}

fn capture_missing_friend_icons(
    icons: &mut [FriendIcon],
    fetch: impl FnOnce() -> io::Result<Vec<u8>>,
) -> io::Result<()> {
    if icons.iter().all(|friend| friend.icon.is_some()) {
        return Ok(());
    }
    let body = fetch()?;
    let friends: serde_json::Value = serde_json::from_slice(&body)
        .map_err(|_| io::Error::other("League returned unreadable friend icon metadata."))?;
    let friends = friends
        .as_array()
        .ok_or_else(|| io::Error::other("League returned unreadable friend icon metadata."))?;
    for target in icons.iter_mut().filter(|target| target.icon.is_none()) {
        let mut matches = friends.iter().filter(|friend| {
            friend
                .get("gameName")
                .and_then(|value| value.as_str())
                .filter(|name| !name.trim().is_empty())
                .or_else(|| friend.get("name").and_then(|value| value.as_str()))
                .is_some_and(|name| name.trim().eq_ignore_ascii_case(&target.name))
        });
        let Some(friend) = matches.next() else {
            continue;
        };
        if matches.next().is_some() {
            continue;
        }
        target.icon = friend
            .get("icon")
            .and_then(|icon| icon.as_u64())
            .and_then(|icon| u32::try_from(icon).ok());
    }
    Ok(())
}

fn track_and_backup(
    store: &Store,
    name: &str,
    product: Product,
    queue_error: Option<String>,
    stop: &AtomicBool,
    friend_icons: &mut [FriendIcon],
) -> io::Result<String> {
    // Direct-launch Riot Client can tear down its local API with the game, so
    // capture metadata while the game is still running and fall back at exit.
    let mut icon = None;
    let mut next_icon_try = Instant::now();
    let mut next_friend_icon_try = Instant::now();
    let capture_level = matches!(product, Product::League);
    let mut league_level = None;
    let mut league_level_error = None;
    let mut next_level_try = capture_level.then(Instant::now);
    let mut league_rank = None;
    let mut rank_captured = false;
    let mut league_rank_error = None;
    let mut next_rank_try = capture_level.then(Instant::now);
    while !processes(&[product.process()])?.is_empty() {
        if stop.load(Ordering::Relaxed) {
            log::info!("game.switch close_running=1 profile={name:?}");
            close_processes()?;
            break;
        }
        let now = Instant::now();
        if product == Product::League
            && friend_icons.iter().any(|friend| friend.icon.is_none())
            && now >= next_friend_icon_try
        {
            // Optional metadata only; failure never interrupts tracking or backup.
            let _ = capture_missing_friend_icons(friend_icons, || {
                league_get(LEAGUE_FRIENDS, 512 * 1024)
            });
            next_friend_icon_try = Instant::now() + Duration::from_secs(5);
        }
        if icon.is_none() && now >= next_icon_try {
            if let Ok(id) = current_icon() {
                log::debug!("avatar.metadata.ready icon_id={id}");
                icon = Some(id);
            }
            next_icon_try = Instant::now() + Duration::from_secs(5);
        }
        if let Some(next_try) = next_level_try
            && now >= next_try
        {
            match current_league_level() {
                Ok(level) => {
                    log::debug!("level.metadata.ready game=League level={level}");
                    league_level = Some(level);
                    league_level_error = None;
                    next_level_try = Some(Instant::now() + Duration::from_secs(60));
                }
                Err(error) => {
                    league_level_error = Some(error);
                    next_level_try = Some(Instant::now() + Duration::from_secs(5));
                }
            }
        }
        if let Some(next_try) = next_rank_try
            && now >= next_try
        {
            match current_league_rank() {
                Ok(rank) => {
                    log::debug!("rank.metadata.ready game=League rank={rank:?}");
                    league_rank = rank;
                    rank_captured = true;
                    league_rank_error = None;
                    next_rank_try = Some(Instant::now() + Duration::from_secs(60));
                }
                Err(error) => {
                    league_rank_error = Some(error);
                    next_rank_try = Some(Instant::now() + Duration::from_secs(5));
                }
            }
        }
        thread::sleep(Duration::from_millis(500));
    }
    log::info!(
        "game.exited process={} flush_wait_seconds=2",
        product.process()
    );
    if capture_level {
        match current_league_level() {
            Ok(level) => {
                log::debug!("level.metadata.ready game=League level={level}");
                league_level = Some(level);
                league_level_error = None;
            }
            Err(error) => league_level_error = Some(error),
        }
    }
    thread::sleep(Duration::from_secs(2));
    let icon = icon.or_else(capture_icon);
    if capture_level && league_level.is_none() {
        match current_league_level() {
            Ok(level) => {
                log::debug!("level.metadata.ready game=League level={level}");
                league_level = Some(level);
                league_level_error = None;
            }
            Err(error) => league_level_error = Some(error),
        }
    }
    if capture_level
        && league_level.is_none()
        && let Some(error) = &league_level_error
    {
        log::warn!("level.metadata.unavailable game=League error={error}");
    }
    if capture_level
        && !rank_captured
        && let Some(error) = &league_rank_error
    {
        log::warn!("rank.metadata.unavailable game=League error={error}");
    }
    let mut backup = backup_tracked_session(store, name);
    let cleanup = close_processes();
    if backup.is_err() && cleanup.is_ok() {
        backup = backup_tracked_session(store, name);
    }
    if backup.is_ok() {
        if icon.is_some() {
            update_avatar(store, name, icon, false);
        }
        if capture_level && let Some(level) = league_level {
            match store.set_league_level(name, level) {
                Ok(()) => {
                    log::debug!("level.save.complete profile={name:?} game=League level={level}")
                }
                Err(error) => {
                    log::warn!("level.save.failed profile={name:?} error={error}")
                }
            }
        }
        if capture_level && rank_captured {
            let result = match &league_rank {
                Some(rank) => store.set_league_rank(name, rank),
                None => store.clear_league_rank(name),
            };
            match result {
                Ok(()) => log::debug!(
                    "rank.save.complete profile={name:?} game=League rank={league_rank:?}"
                ),
                Err(error) => {
                    log::warn!("rank.save.failed profile={name:?} error={error}")
                }
            }
        }
    }
    match (backup, cleanup) {
        (Ok(()), Ok(())) => Ok(format!(
            "{} closed. Profile {name} backed up.{}",
            product.label(),
            queue_error
                .map(|error| format!(" {error}"))
                .unwrap_or_default()
        )),
        (Err(e), cleanup) => Err(io::Error::new(
            e.kind(),
            format!(
                "Profile {name} backup failed: {e}. Riot cleanup: {cleanup:?}. Launch marker kept. Save the current login before switching if Riot is still signed in as {name}."
            ),
        )),
        (Ok(()), Err(e)) => Err(io::Error::new(
            e.kind(),
            format!("Profile backed up, but Riot cleanup failed: {e}"),
        )),
    }
}

fn backup_tracked_session(store: &Store, name: &str) -> io::Result<()> {
    log::info!("account.backup.begin profile={name:?}");
    match store.backup(name) {
        Ok(()) => {
            log::info!("account.backup.complete profile={name:?}");
            clear_active_launch(store);
            Ok(())
        }
        Err(error) => {
            log::error!("account.backup.failed profile={name:?} error={error}");
            Err(error)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LaunchActivity {
    Closed,
    Waiting,
    Started,
}

fn stop_timed_out_launch(
    close: impl FnOnce() -> io::Result<()>,
    mut poll: impl FnMut() -> io::Result<LaunchActivity>,
    report_cleanup_failure: impl FnOnce(&io::Error),
) -> LaunchActivity {
    let Err(error) = close() else {
        return LaunchActivity::Closed;
    };
    report_cleanup_failure(&error);
    loop {
        match poll() {
            Ok(LaunchActivity::Started) => return LaunchActivity::Started,
            Ok(LaunchActivity::Closed) => return LaunchActivity::Closed,
            Ok(LaunchActivity::Waiting) | Err(_) => {}
        }
    }
}

fn launch_activity(product: Product) -> io::Result<LaunchActivity> {
    let running = processes(RIOT_PROCESSES)?;
    let executable = format!("{}.exe", product.process());
    if running
        .iter()
        .any(|(_, name)| name.eq_ignore_ascii_case(&executable))
    {
        Ok(LaunchActivity::Started)
    } else if running.is_empty() {
        Ok(LaunchActivity::Closed)
    } else {
        Ok(LaunchActivity::Waiting)
    }
}

fn check_unfinished_launch(store: &Store) -> io::Result<()> {
    if let Some((_, name)) = store.active_launch()?
        && store.active.try_exists()?
    {
        return Err(io::Error::other(format!(
            "The previous launch or backup for {name} is unfinished. Save the current Riot login as {name}, or confirm Prepare for new account to clear it before launching."
        )));
    }
    Ok(())
}

pub fn execute(
    store: &Store,
    operation: Operation,
    stop: &AtomicBool,
    progress: impl Fn(OperationProgress),
    friend_icons: &mut [FriendIcon],
) -> io::Result<String> {
    let started = Instant::now();
    let action = match &operation {
        Operation::Save { .. } => "save",
        Operation::Prepare => "prepare",
        Operation::Launch { .. } => "launch",
        Operation::Resume { .. } => "resume",
        Operation::SetNote { .. } => "set_note",
        Operation::Delete(_) => "delete",
    };
    log::info!("operation.begin action={action}");
    let result = (|| match operation {
        Operation::Save {
            name,
            note,
            overwrite,
        } => {
            crate::profiles::validate_name(&name)?;
            crate::profiles::validate_note(&note)?;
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
            let finishes_backup = store
                .active_launch()?
                .is_some_and(|(_, profile)| profile.to_uppercase() == name.to_uppercase());
            if finishes_backup && current_account_name()?.to_uppercase() != name.to_uppercase() {
                return Err(io::Error::other(format!(
                    "Riot is no longer signed in as {name}. The previous backup is still unfinished."
                )));
            }
            let icon = capture_icon();
            close_processes().map_err(|e| {
                io::Error::new(e.kind(), format!("Cannot save account {name}: {e}"))
            })?;
            store.save(&name, overwrite).map_err(|e| {
                if e.kind() == io::ErrorKind::InvalidInput {
                    return e;
                }
                io::Error::new(
                    e.kind(),
                    format!(
                        "Could not save account {name} from {} to {}: {e}",
                        store.active.display(),
                        store.root.display()
                    ),
                )
            })?;
            if finishes_backup {
                clear_active_launch(store);
            }
            store.set_profile_note(&name, &note).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!("Account {name} was saved, but its note could not be stored: {e}"),
                )
            })?;
            let avatar_ready = update_avatar(store, &name, icon, true);
            Ok(format!(
                "Saved profile {name}.{}",
                if avatar_ready {
                    ""
                } else {
                    " League avatar unavailable; open Riot Client and save again to capture it."
                }
            ))
        }
        Operation::Prepare => {
            log::info!("account.prepare.begin");
            let client = client_path()?;
            close_processes()?;
            remove_tree(&store.active)?;
            clear_active_launch(store);
            spawn_client(client, &[])?;
            Ok("Riot Client opened. Tick Stay signed in before you log in, then return to qSwitch and choose I've signed in. Do not click Sign Out.".into())
        }
        Operation::SetNote { name, note } => {
            store.set_profile_note(&name, &note).map_err(|e| {
                io::Error::new(e.kind(), format!("Could not update note for {name}: {e}"))
            })?;
            log::info!("account.note.updated profile={name:?}");
            Ok(if note.is_empty() {
                format!("Removed note for {name}.")
            } else {
                format!("Updated note for {name}.")
            })
        }
        Operation::Delete(name) => {
            store.profile(&name)?;
            log::info!("account.delete profile={name:?}");
            close_processes()?;
            store.delete(&name)?;
            Ok(format!("Deleted profile {name}."))
        }
        Operation::Launch {
            name,
            product,
            queue,
            roles,
            start_queue,
            join,
        } => {
            store.profile(&name)?;
            check_unfinished_launch(store)?;
            if let Some(target) = &join {
                party_join_path(&target.party_id)?;
                if product != Product::League
                    || queue.is_some()
                    || start_queue
                    || target.puuid.is_empty()
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "A friend lobby join requires a League launch without queue setup.",
                    ));
                }
            }
            log::info!("game.launch profile={name:?} product={}", product.label());
            let client = client_path()?;
            let offline = store.appear_offline()?;
            let deceive_session = if offline {
                ensure_localhost_resolution()?;
                let cache = store
                    .root
                    .parent()
                    .ok_or_else(|| io::Error::other("Profile storage has no parent."))?
                    .join("Deceive");
                Some(crate::deceive::Session::start(&cache)?)
            } else {
                None
            };
            let offline_port = deceive_session
                .as_ref()
                .map(crate::deceive::Session::config_port);
            close_processes()?;
            store.swap_in(&name)?;
            store.set_active_launch(&name, product.key())?;
            if let Err(error) = spawn_client(client, &launch_args(product, offline_port)) {
                clear_active_launch(store);
                return Err(error);
            }
            log::info!(
                "game.wait_start process={} timeout_seconds=180",
                product.process()
            );
            let deadline = Instant::now() + Duration::from_secs(180);
            while !game_process_running(product) {
                if stop.load(Ordering::Relaxed) {
                    log::info!("game.switch before_start=1 profile={name:?}");
                    close_processes()?;
                    clear_active_launch(store);
                    return Ok(format!(
                        "Cancelled {} launch to switch accounts before it started.",
                        product.label()
                    ));
                }
                if Instant::now() >= deadline {
                    if stop_timed_out_launch(
                        close_processes,
                        || {
                            thread::sleep(Duration::from_millis(300));
                            launch_activity(product)
                        },
                        |error| {
                            progress(OperationProgress {
                                message: format!(
                                    "{} did not start within 3 minutes, and Riot could not be closed: {error} qSwitch is still watching for the game.",
                                    product.label()
                                ),
                                error: true,
                                game_started: false,
                            })
                        },
                    ) == LaunchActivity::Started
                    {
                        break;
                    }
                    clear_active_launch(store);
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!(
                            "{} did not start within 3 minutes. Riot Client was closed. Check Riot Client login and updates before retrying.",
                            product.label()
                        ),
                    ));
                }
                thread::sleep(Duration::from_millis(300));
            }
            log::info!("game.started process={}", product.process());
            if let Err(error) = store.set_last_played(&name, unix_seconds()) {
                log::warn!("last_played.save.failed profile={name:?} error={error}");
            }
            progress(game_progress(
                format!(
                    "{} started as {name}. Keep qSwitch open for backup.",
                    product.label()
                ),
                false,
            ));
            let mut queue_error = None;
            if let Some(target) = join {
                progress(game_progress(
                    format!(
                        "League started as {name}. Waiting for the client to join {}'s lobby…",
                        target.friend
                    ),
                    false,
                ));
                match join_league_friend(&name, &target, stop) {
                    Ok(message) => progress(game_progress(message, false)),
                    Err(_) if stop.load(Ordering::Relaxed) => {}
                    Err(error) => {
                        let message = format!(
                            "{error} League remains open and tracked; the profile will be backed up on exit."
                        );
                        progress(game_progress(message, true));
                        queue_error = Some(error.to_string());
                    }
                }
            }
            if let Some(queue) = queue
                && product == Product::League
            {
                match enter_league_lobby(queue, roles, start_queue, stop) {
                    Ok(message) => {
                        log::info!("game.queue.ready queue={} message={message:?}", queue.id())
                    }
                    Err(_) if stop.load(Ordering::Relaxed) => {}
                    Err(error) => {
                        log::warn!("game.queue.failed queue={} error={error}", queue.id());
                        queue_error = Some(format!(
                            "Could not enter the {} lobby: {error}",
                            queue.label()
                        ));
                    }
                }
            }
            track_and_backup(store, &name, product, queue_error, stop, friend_icons)
        }
        Operation::Resume { name, product } => {
            if !game_process_running(product) {
                return Err(io::Error::other(format!(
                    "{} closed before tracking could resume. qSwitch skipped backup.",
                    product.label()
                )));
            }
            if !verified_resume_profile(store, current_account_name())
                .is_some_and(|profile| profile.to_uppercase() == name.to_uppercase())
            {
                clear_active_launch(store);
                return Err(io::Error::other(format!(
                    "Could not verify that {} is still running as {name}. qSwitch skipped backup.",
                    product.label()
                )));
            }
            if store.active_launch()?.is_none() {
                store.set_active_launch(&name, product.key())?;
            }
            log::info!("game.resume profile={name:?} product={}", product.label());
            if store.appear_offline().unwrap_or(false) {
                log::warn!(
                    "game.resume.offline_unavailable profile={name:?} product={}",
                    product.label()
                );
            }
            track_and_backup(store, &name, product, None, stop, friend_icons)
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
    fn launch_timeout_stops_waiting_after_successful_cleanup() {
        assert_eq!(
            stop_timed_out_launch(
                || Ok(()),
                || panic!("Riot already closed"),
                |_| panic!("Cleanup succeeded"),
            ),
            LaunchActivity::Closed
        );
    }

    #[test]
    fn launch_timeout_watches_for_a_late_game_or_manual_close() {
        for outcome in [LaunchActivity::Started, LaunchActivity::Closed] {
            let mut snapshots = [
                Err(io::Error::other("Snapshot unavailable")),
                Ok(LaunchActivity::Waiting),
                Ok(outcome),
            ]
            .into_iter();
            let mut reported = false;
            let result = stop_timed_out_launch(
                || Err(io::Error::from(io::ErrorKind::PermissionDenied)),
                || {
                    snapshots
                        .next()
                        .expect("waited for a settled process state")
                },
                |error| {
                    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
                    reported = true;
                },
            );
            assert!(reported);
            assert_eq!(result, outcome);
        }
    }

    #[test]
    fn failed_backup_keeps_its_marker_across_restart_until_a_successful_retry() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().join("Profiles"), temp.path().join("Data"));
        let profile = store.root.join("Main#EUW");
        fs::create_dir_all(&profile).unwrap();
        fs::write(profile.join("session"), "last saved").unwrap();
        store.set_active_launch("Main#EUW", "league").unwrap();
        assert!(backup_tracked_session(&store, "Main#EUW").is_err());
        assert_eq!(
            fs::read_to_string(profile.join("session")).unwrap(),
            "last saved"
        );

        fs::create_dir(&store.active).unwrap();
        fs::write(store.active.join("session"), "current").unwrap();
        let (resume, warning) = detect_resume_with(
            &store,
            |_| false,
            || panic!("A stopped game cannot verify a signed-in Riot ID"),
        );
        assert!(resume.is_none());
        assert!(warning.unwrap().contains("launch marker was kept"));
        assert_eq!(
            store.active_launch().unwrap(),
            Some(("league".into(), "Main#EUW".into()))
        );
        assert!(check_unfinished_launch(&store).is_err());
        assert_eq!(
            fs::read_to_string(store.active.join("session")).unwrap(),
            "current"
        );

        backup_tracked_session(&store, "Main#EUW").unwrap();
        assert_eq!(store.active_launch().unwrap(), None);
        assert!(check_unfinished_launch(&store).is_ok());
        assert_eq!(
            fs::read_to_string(profile.join("session")).unwrap(),
            "current"
        );
    }

    #[test]
    fn marked_resume_requires_a_verified_riot_id() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().join("Profiles"), temp.path().join("Data"));
        fs::create_dir_all(store.root.join("Main#EUW")).unwrap();
        fs::create_dir_all(store.root.join("Main#Other")).unwrap();
        fs::create_dir_all(store.root.join("Main")).unwrap();
        let league_running = |product| product == Product::League;
        store.set_active_launch("Main#EUW", "league").unwrap();

        let (resume, warning) =
            detect_resume_with(&store, league_running, || Ok("main#euw".into()));
        assert!(matches!(
            resume,
            Some(Operation::Resume { name, product: Product::League }) if name == "Main#EUW"
        ));
        assert!(warning.is_none());
        assert!(store.active_launch().unwrap().is_some());

        for account in [Some("Main#Other"), Some("Main"), None] {
            store.set_active_launch("Main#EUW", "league").unwrap();
            let (resume, warning) = detect_resume_with(&store, league_running, || {
                account
                    .map(str::to_owned)
                    .ok_or_else(|| io::Error::other("Riot API unavailable"))
            });
            assert!(resume.is_none());
            assert!(warning.unwrap().contains("skip backup"));
            assert!(store.active_launch().unwrap().is_none());
        }
        assert!(
            detect_resume_with(&store, league_running, || Ok("Main".into()))
                .0
                .is_none()
        );
    }

    #[test]
    fn friend_icon_capture_never_fetches_when_nothing_is_missing() {
        capture_missing_friend_icons(&mut [], || panic!("empty account must not fetch")).unwrap();
        let mut icons = vec![FriendIcon {
            name: "Friend".into(),
            icon: Some(29),
        }];
        capture_missing_friend_icons(&mut icons, || panic!("complete icons must not fetch"))
            .unwrap();
    }

    #[test]
    fn friend_icon_capture_fills_offline_favourites_and_stops_fetching() {
        let mut icons = vec![
            FriendIcon {
                name: "Friend".into(),
                icon: None,
            },
            FriendIcon {
                name: "Existing".into(),
                icon: Some(29),
            },
        ];
        capture_missing_friend_icons(&mut icons, || {
            Ok(br#"[
            {"gameName":"FRIEND","name":"Old name","availability":"offline","icon":5027},
            {"gameName":"Existing","availability":"chat","icon":99}
        ]"#
            .to_vec())
        })
        .unwrap();
        assert_eq!(icons[0].icon, Some(5027));
        assert_eq!(icons[1].icon, Some(29));
        capture_missing_friend_icons(&mut icons, || panic!("resolved icons must not fetch again"))
            .unwrap();
    }

    #[test]
    fn friend_icon_capture_rejects_ambiguous_names_and_invalid_ids() {
        let mut icons = vec![
            FriendIcon {
                name: "Duplicate".into(),
                icon: None,
            },
            FriendIcon {
                name: "Negative".into(),
                icon: None,
            },
            FriendIcon {
                name: "Overflow".into(),
                icon: None,
            },
            FriendIcon {
                name: "Missing".into(),
                icon: None,
            },
        ];
        capture_missing_friend_icons(&mut icons, || {
            Ok(br#"[
            {"gameName":"Duplicate","icon":29}, {"gameName":"duplicate","icon":99},
            {"gameName":"Negative","icon":-1}, {"gameName":"Overflow","icon":4294967296}
        ]"#
            .to_vec())
        })
        .unwrap();
        assert!(icons.iter().all(|friend| friend.icon.is_none()));
        let error = capture_missing_friend_icons(&mut icons, || {
            Ok(b"private response must not be echoed".to_vec())
        })
        .unwrap_err();
        assert!(!error.to_string().contains("private response"));
    }

    #[test]
    fn friend_lobby_join_revalidates_identity_and_party() {
        let target = LeagueJoin {
            friend: "Alpha".into(),
            puuid: "friend-a".into(),
            party_id: "party-a".into(),
        };
        let friends = serde_json::json!([{
            "puuid": "friend-a", "availability": "chat",
            "lol": { "ptyType": "open", "gameStatus": "outOfGame", "pty": r#"{"partyId":"party-a"}"# }
        }]);
        assert!(friend_party(&serde_json::to_vec(&friends).unwrap(), &target).unwrap());
        for changed in [
            serde_json::json!([]),
            serde_json::json!([{ "puuid": "someone-else", "lol": friends[0]["lol"] }]),
            serde_json::json!([{ "puuid": "friend-a", "availability": "offline", "lol": friends[0]["lol"] }]),
            serde_json::json!([{ "puuid": "friend-a", "lol": { "ptyType":"closed", "pty": r#"{"partyId":"party-a"}"# } }]),
            serde_json::json!([{ "puuid": "friend-a", "lol": { "pty": r#"{"partyId":"party-b"}"# } }]),
        ] {
            assert!(!friend_party(&serde_json::to_vec(&changed).unwrap(), &target).unwrap());
        }
        assert!(friend_party(b"malformed", &target).is_err());
        assert!(friend_party(b"{}", &target).is_err());
        assert_eq!(
            party_join_path("party-a").unwrap(),
            "/lol-lobby/v2/party/party-a/join"
        );
        for id in [
            "",
            "../lobby",
            "id#fragment",
            "id?query",
            "id/path",
            "id\r\n",
        ] {
            assert!(party_join_path(id).is_err());
        }
        assert!(joined_party(br#"{"partyId":"party-a"}"#, "party-a"));
        assert!(!joined_party(br#"{"partyId":"party-b"}"#, "party-a"));
        assert!(!joined_party(b"null", "party-a"));
    }

    #[test]
    fn avatar_metadata_and_lockfile_are_validated_without_echoing_secrets() {
        let api = parse_local_api("Riot Client:123:456:fixture-password:https").unwrap();
        assert_eq!((api.pid, api.port), (123, 456));
        assert_eq!(
            parse_local_api("LeagueClient:123:456:fixture-password:https")
                .unwrap()
                .port,
            456
        );
        for value in [
            "Riot Client:0:456:fixture-password:https",
            "Riot Client:123:0:fixture-password:https",
            "Riot Client:123:70000:fixture-password:https",
            "Riot Client:123:456:fixture-password:http",
            "Other:123:456:fixture-password:https",
        ] {
            let error = parse_local_api(value).err().unwrap();
            assert!(!error.to_string().contains("fixture-password"));
        }
        assert_eq!(icon_id(br#"{"userInfo":{"lol_account":{"profile_icon":5027}},"unrelated":"not-for-logging"}"#).unwrap(), 5027);
        let error = icon_id(br#"{"userInfo":{"lol_account":{"profile_icon":"not-for-logging"}}}"#)
            .unwrap_err();
        assert!(!error.to_string().contains("not-for-logging"));
        assert!(icon_id(br#"{"userInfo":null}"#).is_err());
    }

    #[test]
    fn release_version_check_compares_semver_and_validates_links() {
        let body = br#"{"tag_name":"v0.2.0","html_url":"https://github.com/mistaquame/qSwitch/releases/tag/v0.2.0"}"#;
        assert_eq!(
            parse_latest_release(body, "0.1.0").unwrap(),
            Some(AvailableUpdate {
                version: "v0.2.0".into(),
                url: "https://github.com/mistaquame/qSwitch/releases/tag/v0.2.0".into(),
                asset: None,
            })
        );
        assert_eq!(parse_latest_release(body, "0.2.0").unwrap(), None);
        assert_eq!(parse_latest_release(body, "v0.2.0").unwrap(), None);
        assert_eq!(parse_latest_release(body, "0.10.0").unwrap(), None);
        for tag in ["nightly", "v0.2.0-beta.1", "v1.2", "0.2.0.1"] {
            let body = format!(
                r#"{{"tag_name":"{tag}","html_url":"https://github.com/mistaquame/qSwitch/releases/tag/{tag}"}}"#
            );
            assert_eq!(
                parse_latest_release(body.as_bytes(), "0.1.0").unwrap(),
                None,
                "{tag}"
            );
        }
        assert!(
            parse_latest_release(
                br#"{"tag_name":"v1.0.0","html_url":"javascript:alert(1)"}"#,
                "0.1.0"
            )
            .is_err()
        );
        assert!(parse_latest_release(b"not json", "0.1.0").is_err());
    }

    #[test]
    fn update_requires_the_matching_github_asset_and_hash() {
        let version = "v0.4.3";
        let url = format!("https://{RELEASE_HOST}{}", release_asset_path(version));
        let mut release = serde_json::json!({
            "tag_name": version,
            "html_url": format!("https://{RELEASE_HOST}{RELEASE_REPO}/tag/{version}"),
            "assets": [{
                "name": UPDATE_ASSET,
                "state": "uploaded",
                "browser_download_url": url,
                "size": 3,
                "digest": "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            }],
        });
        let asset = release_asset(&release, version).unwrap();
        assert!(verify_update(b"abc", &asset).is_ok());
        assert!(verify_update(b"abd", &asset).is_err());
        assert!(verify_update(b"ab", &asset).is_err());
        assert!(release_asset(&release, "v0.4.4").is_none());
        release["assets"][0]["size"] = (MAX_UPDATE_BYTES + 1).into();
        assert!(release_asset(&release, version).is_none());
        release["assets"][0]["size"] = 3.into();
        release["assets"][0]["digest"] = "sha256:unverified".into();
        assert!(release_asset(&release, version).is_none());
        release["prerelease"] = true.into();
        assert_eq!(
            parse_latest_release(&serde_json::to_vec(&release).unwrap(), "0.4.2").unwrap(),
            None
        );
    }

    #[test]
    fn update_restores_previous_executable_on_restart_failure_and_removes_it_on_success() {
        let folder = tempfile::tempdir().unwrap();
        let exe = folder.path().join("portable.exe");
        let pid = 123;
        let staging = update_directory(&exe, pid);
        fs::write(&exe, b"old app").unwrap();

        let failed = replace_executable(&exe, pid, b"new app", |path| {
            assert_eq!(fs::read(path).unwrap(), b"new app");
            Err(io::Error::other("restart rejected"))
        });
        assert_eq!(failed.unwrap_err().to_string(), "restart rejected");
        assert_eq!(fs::read(&exe).unwrap(), b"old app");
        assert!(!staging.exists());

        replace_executable(&exe, pid, b"new app", |_| Ok(())).unwrap();
        assert_eq!(fs::read(staging.join("previous.exe")).unwrap(), b"old app");
        remove_previous_executable(&exe, pid).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new app");
        assert!(!staging.exists());
    }

    #[test]
    fn riot_id_metadata_is_parsed_without_echoing_payload() {
        assert_eq!(
            account_name(br#"{"userInfo":{"acct":{"game_name":"eby","tag_line":"stflr"}}}"#)
                .unwrap(),
            "eby#stflr"
        );
        assert_eq!(
            account_name(br#"{"userInfo":{"acct":{"game_name":"eby"}}}"#).unwrap(),
            "eby"
        );
        assert_eq!(
            account_name(br#"{"userInfo":{"preferred_username":"Fallback"}}"#).unwrap(),
            "Fallback"
        );
        assert_eq!(
            account_name(br#"{"userInfo":{"lol_account":{"summoner_name":"Summoner"}}}"#).unwrap(),
            "Summoner"
        );
        assert_eq!(
            display_name(br#"{"gameName":"eby","tagLine":"stflr"}"#).unwrap(),
            "eby#stflr"
        );
        assert!(display_name(br#"{"gameName":"eby"}"#).is_err());
        assert!(display_name(br#"{"gameName":"bad/name","tagLine":"x"}"#).is_err());
        for payload in [
            &br#"{"userInfo":{"acct":{"game_name":"bad/name"}}}"#[..],
            &br#"{"userInfo":{}}"#[..],
            &b"not json"[..],
        ] {
            let error = account_name(payload).unwrap_err();
            assert!(!error.to_string().contains("bad/name"));
        }
    }

    #[test]
    fn league_rank_metadata_is_parsed_without_echoing_payload() {
        assert_eq!(
            ranked_rank(br#"{"queueMap":{"RANKED_SOLO_5x5":{"tier":"EMERALD","division":"I"}}}"#)
                .unwrap()
                .as_deref(),
            Some("Emerald 1")
        );
        assert_eq!(
            ranked_rank(br#"{"queueMap":{"RANKED_SOLO_5x5":{"tier":"MASTER"}}}"#)
                .unwrap()
                .as_deref(),
            Some("Master")
        );
        assert_eq!(
            ranked_rank(br#"{"queueMap":{"RANKED_FLEX_SR":{"tier":"GOLD","division":"IV"}}}"#)
                .unwrap(),
            None
        );
        assert_eq!(ranked_rank(br#"{"queueMap":{}}"#).unwrap(), None);
        for payload in [
            &br#"{"queueMap":{"RANKED_SOLO_5x5":{"tier":"not-for-logging"}}}"#[..],
            &br#"{"queueMap":{"RANKED_SOLO_5x5":{"tier":"EMERALD","division":"not-for-logging"}}}"#
                [..],
        ] {
            let result = ranked_rank(payload).unwrap();
            assert!(result.is_none() || !result.unwrap().contains("not-for-logging"));
        }
        assert!(ranked_rank(b"not json").is_err());
    }

    #[test]
    fn league_level_metadata_is_parsed_without_echoing_payload() {
        assert_eq!(
            summoner_level(br#"{"userInfo":{"lol_account":{"summoner_level":472}}}"#).unwrap(),
            472
        );
        for payload in [
            &br#"{"userInfo":{"lol_account":{"summoner_level":0}}}"#[..],
            &br#"{"userInfo":{"lol_account":{"summoner_level":"not-for-logging"}}}"#[..],
            &br#"{"userInfo":null}"#[..],
            &b"not json"[..],
        ] {
            let error = summoner_level(payload).unwrap_err();
            assert!(!error.to_string().contains("not-for-logging"));
        }
    }

    #[test]
    fn league_queue_lobby_payloads_use_known_queue_ids() {
        let all = [
            LeagueQueue::SoloDuo,
            LeagueQueue::Flex,
            LeagueQueue::Normal,
            LeagueQueue::Swiftplay,
            LeagueQueue::AramMayhem,
            LeagueQueue::Arena,
        ];
        assert_eq!(all.map(LeagueQueue::id), [420, 440, 430, 480, 2400, 1750]);
        assert_eq!(
            all.map(LeagueQueue::label),
            [
                "SOLO/DUO",
                "FLEX",
                "NORMAL",
                "SWIFTPLAY",
                "ARAM MAYHEM",
                "ARENA"
            ]
        );
        assert_eq!(
            LeagueQueue::options(None)
                .iter()
                .copied()
                .map(LeagueQueue::id)
                .collect::<Vec<_>>(),
            [420, 440, 2400, 1750]
        );
        assert_eq!(
            LeagueQueue::options(Some(29))
                .iter()
                .copied()
                .map(LeagueQueue::id)
                .collect::<Vec<_>>(),
            [430, 480, 2400, 1750]
        );
        assert_eq!(
            LeagueQueue::options(Some(30))
                .iter()
                .copied()
                .map(LeagueQueue::id)
                .collect::<Vec<_>>(),
            [420, 440, 2400, 1750]
        );
        for queue in all {
            let value: serde_json::Value = serde_json::from_str(&queue_lobby_body(queue)).unwrap();
            assert_eq!(value["queueId"], queue.id());
        }
        assert!(LeagueQueue::SoloDuo.uses_roles());
        assert!(LeagueQueue::Flex.uses_roles());
        assert!(LeagueQueue::Normal.uses_roles());
        assert!(!LeagueQueue::Swiftplay.uses_roles());
        assert!(!LeagueQueue::AramMayhem.uses_roles());
        assert!(!LeagueQueue::Arena.uses_roles());
        assert_eq!(
            LeagueRole::ALL.map(LeagueRole::label),
            ["TOP", "JUNGLE", "MID", "BOT", "SUPPORT", "FILL"]
        );
        assert_eq!(
            LeagueRole::ALL.map(LeagueRole::api),
            ["TOP", "JUNGLE", "MIDDLE", "BOTTOM", "UTILITY", "FILL"]
        );
        let roles = LeagueRoles {
            first: LeagueRole::Mid,
            second: LeagueRole::Support,
        };
        let value: serde_json::Value = serde_json::from_str(&role_preferences_body(roles)).unwrap();
        assert_eq!(value["firstPreference"], "MIDDLE");
        assert_eq!(value["secondPreference"], "UTILITY");
        let mut swapped = LeagueRoles::default();
        swapped.select(true, LeagueRole::Jungle);
        assert_eq!(
            swapped,
            LeagueRoles {
                first: LeagueRole::Jungle,
                second: LeagueRole::Top,
            }
        );
        swapped.select(false, LeagueRole::Jungle);
        assert_eq!(
            swapped,
            LeagueRoles {
                first: LeagueRole::Top,
                second: LeagueRole::Jungle,
            }
        );
        assert!(lobby_matches_queue(
            br#"{"gameConfig":{"queueId":2400}}"#,
            LeagueQueue::AramMayhem
        ));
        assert!(lobby_matches_queue(
            br#"{"gameConfig":{"queueId":1750}}"#,
            LeagueQueue::Arena
        ));
        assert!(!lobby_matches_queue(
            br#"{"gameConfig":{"queueId":1700}}"#,
            LeagueQueue::Arena
        ));
        assert!(!lobby_matches_queue(b"{}", LeagueQueue::Arena));
        assert!(!lobby_matches_queue(b"not json", LeagueQueue::Arena));
        assert!(lobby_started_message(LeagueQueue::SoloDuo, true).contains("started matchmaking"));
        assert!(lobby_started_message(LeagueQueue::SoloDuo, false).contains("not started"));
    }

    #[test]
    fn gameflow_phase_is_parsed_as_a_json_string() {
        assert_eq!(gameflow_phase(br#""None""#).unwrap(), "None");
        assert_eq!(gameflow_phase(br#""Lobby""#).unwrap(), "Lobby");
        for payload in [
            &br#"{"phase":"None"}"#[..],
            &br#"null"#[..],
            &br#"123"#[..],
            &b"None"[..],
        ] {
            assert!(gameflow_phase(payload).is_err());
        }
        assert!(json_true(b"true"));
        for payload in [&b"false"[..], &b"1"[..], &b"\"true\""[..], &b"not json"[..]] {
            assert!(!json_true(payload));
        }
    }

    #[test]
    fn https_get_status_rejects_header_injection_before_request() {
        for (name, value) in [
            ("Bad Header", "value"),
            ("X-Test", "value\r\nInjected: 1"),
            ("X-Test", "value\nInjected: 1"),
            ("", "value"),
        ] {
            let result = https_get_status(
                "127.0.0.1",
                9,
                "/",
                &[(name.to_owned(), value.to_owned())],
                1024,
            );
            assert_eq!(
                result.unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{name:?}"
            );
        }
    }

    #[test]
    fn avatar_download_cannot_forward_local_credentials_or_inject_paths() {
        assert!(http_get(ICON_HOST, 443, "/", Some("fixture-password"), 1024).is_err());
        assert!(
            http_post(
                ICON_HOST,
                443,
                "/",
                Some(b"{}"),
                Some("fixture-password"),
                1024
            )
            .is_err()
        );
        assert!(valid_icon_version("16.24.1"));
        for version in [
            "",
            "16.24",
            "16..1",
            "../../Data",
            "16.24.1/other",
            "https://elsewhere",
            "16.24.1?x",
        ] {
            assert!(!valid_icon_version(version));
        }
    }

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
            Product::Tft.args(),
            [
                "--launch-product=teamfighttactics",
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
        assert_eq!(Product::Tft.process(), "TFTClient-Win64-Shipping");
        assert_eq!(Product::Valorant.process(), "VALORANT-Win64-Shipping");
        for product in [Product::League, Product::Tft, Product::Valorant] {
            assert_eq!(Product::from_key(product.key()), Some(product));
        }
        assert_eq!(Product::from_key("other"), None);
    }

    #[test]
    fn launch_arguments_add_local_proxy_only_when_offline() {
        for product in [Product::League, Product::Tft, Product::Valorant] {
            assert_eq!(
                launch_args(product, None),
                product
                    .args()
                    .iter()
                    .map(|arg| (*arg).to_owned())
                    .collect::<Vec<_>>()
            );
            let args = launch_args(product, Some(54321));
            assert_eq!(args.len(), product.args().len() + 1);
            assert_eq!(
                args.last().unwrap(),
                "--client-config-url=http://127.0.0.1:54321"
            );
            assert!(
                args.iter()
                    .all(|arg| !arg.contains("token") && !arg.contains("password"))
            );
        }
    }

    #[test]
    fn request_headers_replace_the_default_content_type_once() {
        let (agent, headers) = request_headers(&[]).unwrap();
        assert_eq!(agent, "qSwitch/0.1");
        assert_eq!(headers, "Content-Type: application/json\r\n");

        let (agent, headers) = request_headers(&[
            (
                "Content-Type".to_owned(),
                "application/x-www-form-urlencoded".to_owned(),
            ),
            ("User-Agent".to_owned(), "qSwitch-test".to_owned()),
            ("Authorization".to_owned(), "Bearer x".to_owned()),
        ])
        .unwrap();
        assert_eq!(agent, "qSwitch-test");
        assert_eq!(headers.matches("Content-Type:").count(), 1);
        assert_eq!(
            headers,
            "Content-Type: application/x-www-form-urlencoded\r\nAuthorization: Bearer x\r\n"
        );
        assert!(request_headers(&[("Bad\r\nName".to_owned(), "x".to_owned())]).is_err());
    }

    #[test]
    fn hosts_entry_is_added_once_and_conflicts_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let domain = "deceive-localhost.example";
        let path = dir.path().join("hosts");
        fs::write(&path, "127.0.0.1 localhost\r\n# comment\r\n").unwrap();
        ensure_hosts_entry(&path, domain).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "127.0.0.1 localhost\r\n# comment\r\n127.0.0.1 deceive-localhost.example\r\n"
        );
        ensure_hosts_entry(&path, domain).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap().matches(domain).count(),
            1
        );

        let no_newline = dir.path().join("hosts-no-newline");
        fs::write(&no_newline, "127.0.0.1 localhost").unwrap();
        ensure_hosts_entry(&no_newline, domain).unwrap();
        assert_eq!(
            fs::read_to_string(&no_newline).unwrap(),
            "127.0.0.1 localhost\r\n127.0.0.1 deceive-localhost.example\r\n"
        );

        let existing = dir.path().join("hosts-existing");
        fs::write(
            &existing,
            "127.0.0.1 DECEIVE-LOCALHOST.EXAMPLE # already present\n",
        )
        .unwrap();
        ensure_hosts_entry(&existing, domain).unwrap();
        assert_eq!(
            fs::read_to_string(&existing).unwrap(),
            "127.0.0.1 DECEIVE-LOCALHOST.EXAMPLE # already present\n"
        );

        let conflict = dir.path().join("hosts-conflict");
        fs::write(&conflict, "127.0.0.2 deceive-localhost.example\n").unwrap();
        let error = ensure_hosts_entry(&conflict, domain).unwrap_err();
        assert!(error.to_string().contains("127.0.0.2"));
        assert_eq!(
            fs::read_to_string(&conflict).unwrap(),
            "127.0.0.2 deceive-localhost.example\n"
        );

        let missing = dir.path().join("hosts-missing");
        ensure_hosts_entry(&missing, domain).unwrap();
        assert_eq!(
            fs::read_to_string(&missing).unwrap(),
            "127.0.0.1 deceive-localhost.example\r\n"
        );
    }
}
