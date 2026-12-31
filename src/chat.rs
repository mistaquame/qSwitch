//! Read-only Riot chat session: mints tokens from a saved profile, binds XMPP
//! once, then streams friends' presence until dropped.
//!
//! Tokens are read from the profile's settings file and kept in memory only.
//! Nothing is written back and no token, header or stanza is ever logged.

use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::TcpStream,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use base64::Engine as _;
use native_tls::TlsConnector;

const TOKEN_HOST: &str = "auth.riotgames.com";
const TOKEN_PATH: &str = "/token";
const ENTITLEMENTS_HOST: &str = "entitlements.auth.riotgames.com";
const ENTITLEMENTS_PATH: &str = "/api/token/v1";
const CONFIG_HOST: &str = "clientconfig.rpg.riotgames.com";
const CONFIG_PATH: &str = "/api/v1/config/player?os=windows&app=Riot%20Client&version=39.0.0";
const PAS_HOST: &str = "riot-geo.pas.si.riotgames.com";
const PAS_PATH: &str = "/pas/v1/service/chat";
const DEFAULT_CHAT_PORT: u16 = 5223;
const SETTINGS_FILE: &str = "RiotGamesPrivateSettings.yaml";
const READ_TIMEOUT: Duration = Duration::from_millis(500);
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(150);
const STREAM_LIMIT: usize = 1024 * 1024;
const BODY_LIMIT: usize = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Friend {
    pub name: String,
    pub tagline: String,
    pub puuid: String,
    pub online: bool,
    pub icon_id: Option<u32>,
    pub league_party: Option<LeagueParty>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeagueParty {
    pub id: String,
    pub label: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Ready,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roster {
    pub status: Option<Status>,
    pub friends: Vec<Friend>,
}

pub struct Session {
    roster: Arc<Mutex<Roster>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Session {
    /// Starts connecting immediately; the roster fills in on its own thread.
    pub fn start(profile: &Path, appear_offline: bool) -> Self {
        let roster = Arc::new(Mutex::new(Roster {
            status: Some(Status::Connecting),
            friends: Vec::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let settings = profile.join(SETTINGS_FILE);
        let state = roster.clone();
        let halt = stop.clone();
        let thread = thread::Builder::new()
            .name("qswitch-chat".into())
            .spawn(move || {
                let outcome = connect(&settings, appear_offline, &state, &halt);
                let mut guard = match state.lock() {
                    Ok(guard) => guard,
                    Err(_) => return,
                };
                match outcome {
                    Ok(()) => guard.status = Some(Status::Failed),
                    Err(error) => {
                        if !halt.load(Ordering::Relaxed) {
                            log::warn!("chat.session.failed error={error}");
                        }
                        guard.status = Some(Status::Failed);
                    }
                }
            })
            .ok();
        Self {
            roster,
            stop,
            thread,
        }
    }

    pub fn roster(&self) -> Roster {
        self.roster
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        log::info!("chat.session.stopped");
    }
}

struct Credentials {
    access: String,
    entitlements: String,
    pas: String,
    host: String,
    port: u16,
    domain: String,
    puuid: String,
}

fn connect(
    settings: &Path,
    appear_offline: bool,
    state: &Arc<Mutex<Roster>>,
    halt: &Arc<AtomicBool>,
) -> io::Result<()> {
    let credentials = mint(settings)?;
    let connector = TlsConnector::new()
        .map_err(|error| io::Error::other(format!("TLS unavailable: {error}")))?;
    let tcp = TcpStream::connect((credentials.host.as_str(), credentials.port))
        .map_err(|error| io::Error::new(error.kind(), format!("Chat connect failed: {error}")))?;
    tcp.set_read_timeout(Some(READ_TIMEOUT))?;
    tcp.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut stream = connector
        .connect(&credentials.host, tcp)
        .map_err(|error| io::Error::other(format!("Chat TLS handshake failed: {error}")))?;

    let domain = credentials.domain.clone();
    let open = format!(
        "<?xml version=\"1.0\"?><stream:stream to=\"{domain}\" version=\"1.0\" xmlns:stream=\"http://etherx.jabber.org/streams\">"
    );
    stream.write_all(open.as_bytes())?;
    expect(&mut stream, halt, "<stream:features")?;

    let auth = format!(
        "<auth mechanism=\"X-Riot-RSO-PAS\" xmlns=\"urn:ietf:params:xml:ns:xmpp-sasl\"><rso_token>{}</rso_token><pas_token>{}</pas_token></auth>",
        credentials.access, credentials.pas
    );
    stream.write_all(auth.as_bytes())?;
    expect(&mut stream, halt, "<success")?;

    stream.write_all(open.as_bytes())?;
    expect(&mut stream, halt, "<stream:features")?;

    stream
        .write_all(b"<iq id=\"_xmpp_bind1\" type=\"set\"><bind xmlns=\"urn:ietf:params:xml:ns:xmpp-bind\"></bind></iq>")?;
    expect(&mut stream, halt, "_xmpp_bind1")?;

    let entitlements = format!(
        "<iq id=\"xmpp_entitlements_0\" type=\"set\"><entitlements xmlns=\"urn:riotgames:entitlements\"><token xmlns=\"\">{}</token></entitlements></iq>",
        credentials.entitlements
    );
    for stanza in [
        "<iq id=\"_xmpp_session1\" type=\"set\"><session xmlns=\"urn:ietf:params:xml:ns:xmpp-session\"/></iq>".to_owned(),
        entitlements,
        "<iq type=\"get\" id=\"2\"><query xmlns=\"jabber:iq:riotgames:roster\" last_state=\"true\" /></iq>".to_owned(),
        presence(appear_offline),
    ] {
        stream.write_all(stanza.as_bytes())?;
    }

    if let Ok(mut guard) = state.lock() {
        guard.status = Some(Status::Ready);
    }

    let mut friends: Vec<Friend> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut buffer = String::new();
    let mut chunk = [0u8; 16384];
    let mut last_sent = Instant::now();
    loop {
        if halt.load(Ordering::Relaxed) {
            let _ = stream.write_all(b"</stream:stream>");
            return Ok(());
        }
        // Riot drops idle chat streams; a single space keeps the session open.
        if last_sent.elapsed() >= HEARTBEAT_INTERVAL {
            stream.write_all(b" ")?;
            last_sent = Instant::now();
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(io::Error::other("Chat server closed the session.")),
            Ok(read) => buffer.push_str(&String::from_utf8_lossy(&chunk[..read])),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(error) => return Err(error),
        }
        if buffer.len() > STREAM_LIMIT {
            return Err(io::Error::other("Chat stream exceeded its size limit."));
        }
        let mut changed = false;
        while let Some(stanza) = extract_stanza(&mut buffer) {
            changed |= absorb(&stanza, &credentials.puuid, &mut friends, &mut index);
        }
        if changed && let Ok(mut guard) = state.lock() {
            guard.friends = friends.clone();
        }
    }
}

fn presence(appear_offline: bool) -> String {
    // Appear as offline: still send presence so Riot streams the roster, but
    // advertise nothing so friends never see qSwitch's own session.
    if appear_offline {
        "<presence><show>offline</show><status/></presence>".to_owned()
    } else {
        "<presence><show>chat</show></presence>".to_owned()
    }
}

/// Reads until a stanza containing `needle` arrives.
fn expect(stream: &mut impl Read, halt: &Arc<AtomicBool>, needle: &str) -> io::Result<()> {
    let mut buffer = String::new();
    let mut chunk = [0u8; 8192];
    loop {
        if halt.load(Ordering::Relaxed) {
            return Ok(());
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(io::Error::other("Chat server closed the session.")),
            Ok(read) => {
                buffer.push_str(&String::from_utf8_lossy(&chunk[..read]));
                if buffer.contains(needle) {
                    return Ok(());
                }
                if buffer.len() > STREAM_LIMIT {
                    return Err(io::Error::other("Chat handshake exceeded its size limit."));
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return Err(error),
        }
    }
}

pub fn has_saved_login(profile: &Path) -> io::Result<bool> {
    let path = profile.join(SETTINGS_FILE);
    match crate::profiles::retry(|| std::fs::read_to_string(&path)) {
        Ok(text) => Ok(setting_value(&text, "refresh_token").is_some()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn mint(settings: &Path) -> io::Result<Credentials> {
    let text = std::fs::read_to_string(settings).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Cannot read this profile's saved Riot session: {error}"),
        )
    })?;
    let refresh = setting_value(&text, "refresh_token")
        .ok_or_else(|| io::Error::other("The saved profile has no saved Riot login."))?;

    let body = format!(
        "grant_type=refresh_token&client_id=riot-client&refresh_token={}",
        encode(&refresh)
    );
    let headers = [(
        "Content-Type".to_owned(),
        "application/x-www-form-urlencoded".to_owned(),
    )];
    let (status, bytes) = crate::riot::https_post_status(
        TOKEN_HOST,
        443,
        TOKEN_PATH,
        body.as_bytes(),
        &headers,
        BODY_LIMIT,
    )
    .map_err(|error| io::Error::new(error.kind(), format!("Riot login request failed: {error}")))?;
    if status != 200 {
        return Err(io::Error::other(
            "Riot refused the saved login; sign in through Riot Client again.",
        ));
    }
    let token: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|_| io::Error::other("Riot returned an unreadable login response."))?;
    let access = token
        .get("access_token")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other("Riot returned no access token."))?;

    let auth = [("Authorization".to_owned(), format!("Bearer {access}"))];
    let (status, bytes) = crate::riot::https_post_status(
        ENTITLEMENTS_HOST,
        443,
        ENTITLEMENTS_PATH,
        b"{}",
        &auth,
        BODY_LIMIT,
    )
    .map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Riot entitlements request failed: {error}"),
        )
    })?;
    if status != 200 {
        return Err(io::Error::other("Riot refused the entitlements request."));
    }
    let entitlements: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| io::Error::other("Unreadable entitlements."))?;
    let entitlements = entitlements
        .get("entitlements_token")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other("Riot returned no entitlements token."))?;

    let (status, pas) = crate::riot::https_get_status(PAS_HOST, 443, PAS_PATH, &auth, BODY_LIMIT)
        .map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Riot chat token request failed: {error}"),
        )
    })?;
    if status != 200 {
        return Err(io::Error::other("Riot refused the chat token request."));
    }
    let affinity = crate::deceive::parse_affinity_from_pas(&pas);
    let puuid = pas_subject(&pas).unwrap_or_default();
    let pas = pas_token(&pas)
        .ok_or_else(|| io::Error::other("Riot returned an unreadable chat token."))?;

    let config_headers = [
        ("Authorization".to_owned(), format!("Bearer {access}")),
        ("X-Riot-Entitlements-JWT".to_owned(), entitlements.clone()),
    ];
    let (status, config) = crate::riot::https_get_status(
        CONFIG_HOST,
        443,
        CONFIG_PATH,
        &config_headers,
        crate::deceive::CONFIG_LIMIT,
    )
    .map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Riot chat configuration request failed: {error}"),
        )
    })?;
    if status != 200 {
        return Err(io::Error::other(
            "Riot refused the chat configuration request.",
        ));
    }
    let config: serde_json::Value = serde_json::from_slice(&config)
        .map_err(|_| io::Error::other("Riot returned an unreadable chat configuration."))?;
    let (host, port) = chat_endpoint(&config, affinity.as_deref())
        .ok_or_else(|| io::Error::other("Riot returned no chat server address."))?;
    let domain = xmpp_domain(affinity.as_deref(), &host);

    Ok(Credentials {
        access,
        entitlements,
        pas,
        host,
        port,
        domain,
        puuid,
    })
}

/// Riot's chat host is regional (`euw1.chat...`) but its XMPP stream domain
/// uses a separate account-region alias (`eu1.pvp.net`).
fn xmpp_domain(affinity: Option<&str>, host: &str) -> String {
    const REGIONS: &[(&str, &str)] = &[
        ("as2", "as2"),
        ("asia", "jp1"),
        ("br1", "br1"),
        ("eu", "ru1"),
        ("eu3", "eu3"),
        ("eun1", "eu2"),
        ("euw1", "eu1"),
        ("jp1", "jp1"),
        ("kr1", "kr1"),
        ("la1", "la1"),
        ("la2", "la2"),
        ("na1", "na2"),
        ("oc1", "oc1"),
        ("pbe1", "pb1"),
        ("ru1", "ru1"),
        ("sea1", "sa1"),
        ("sea2", "sa2"),
        ("sea3", "sa3"),
        ("sea4", "sa4"),
        ("tr1", "tr1"),
        ("us", "la1"),
        ("us-br1", "br1"),
        ("us-la2", "la2"),
        ("us2", "us2"),
    ];
    let region = affinity
        .and_then(|key| {
            REGIONS
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, region)| *region)
        })
        .unwrap_or(host);
    format!("{region}.pvp.net")
}

fn chat_endpoint(config: &serde_json::Value, affinity: Option<&str>) -> Option<(String, u16)> {
    let host = affinity
        .and_then(|key| config.get("chat.affinities")?.get(key))
        .and_then(serde_json::Value::as_str)
        .or_else(|| config.get("chat.host").and_then(serde_json::Value::as_str))?
        .to_owned();
    let port = config
        .get("chat.port")
        .and_then(serde_json::Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0)
        .unwrap_or(DEFAULT_CHAT_PORT);
    Some((host, port))
}

/// Riot returns the PAS token as a JSON string, sometimes without JSON wrapping.
fn pas_token(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?.trim();
    let token =
        serde_json::from_str::<String>(text).unwrap_or_else(|_| text.trim_matches('"').to_owned());
    (!token.is_empty()).then_some(token)
}

fn pas_subject(body: &[u8]) -> Option<String> {
    let token = pas_token(body)?;
    let payload = token.split('.').nth(1)?.trim_end_matches('=');
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(payload))
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    value.get("sub")?.as_str().map(str::to_owned)
}

/// Pulls `key: value` out of the `riot-client` block of Riot's settings file.
fn setting_value(text: &str, key: &str) -> Option<String> {
    let mut inside = false;
    let mut base_indent = 0;
    for line in text.lines() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if !inside {
            if trimmed.starts_with("riot-client:") {
                inside = true;
                base_indent = indent;
            }
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if indent <= base_indent {
            return None;
        }
        if let Some(rest) = trimmed.strip_prefix(key)
            && let Some(value) = rest.strip_prefix(':')
        {
            let value = value.trim();
            if value.starts_with(['[', '{', '#'])
                || value.eq_ignore_ascii_case("null")
                || value == "~"
            {
                return None;
            }
            let value = value.trim_matches(|c| c == '\'' || c == '"');
            if value.trim().is_empty() {
                return None;
            }
            return Some(value.to_owned());
        }
    }
    None
}

fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Folds one stanza into the roster; returns whether anything changed.
fn absorb(
    stanza: &str,
    self_id: &str,
    friends: &mut Vec<Friend>,
    index: &mut HashMap<String, usize>,
) -> bool {
    let Ok(document) = roxmltree::Document::parse(stanza) else {
        return false;
    };
    let root = document.root_element();
    match root.tag_name().name() {
        "iq" => {
            let Some(query) = root
                .children()
                .find(|node| node.is_element() && node.tag_name().name() == "query")
            else {
                return false;
            };
            let namespace = query.tag_name().namespace().unwrap_or_default();
            if !namespace.contains("roster") {
                return false;
            }
            let mut changed = false;
            for item in query.children().filter(|node| node.is_element()) {
                let Some(friend) = roster_item(&item, self_id) else {
                    continue;
                };
                match index.get(&friend.puuid) {
                    Some(position) => {
                        if friend.icon_id.is_some() && friends[*position].icon_id != friend.icon_id
                        {
                            friends[*position].icon_id = friend.icon_id;
                            changed = true;
                        }
                        if friends[*position].name != friend.name {
                            friends[*position].name = friend.name;
                            changed = true;
                        }
                    }
                    None => {
                        index.insert(friend.puuid.clone(), friends.len());
                        friends.push(friend);
                        changed = true;
                    }
                }
            }
            if changed {
                friends.sort_by_key(|a| a.name.to_lowercase());
                *index = friends
                    .iter()
                    .enumerate()
                    .map(|(position, friend)| (friend.puuid.clone(), position))
                    .collect();
            }
            changed
        }
        "presence" => {
            let Some(from) = root.attribute("from") else {
                return false;
            };
            let puuid = from.split('@').next().unwrap_or_default();
            if puuid.is_empty() || puuid == self_id {
                return false;
            }
            let available = root.attribute("type").unwrap_or("available") != "unavailable";
            let online = available
                && root
                    .children()
                    .find(|node| node.is_element() && node.tag_name().name() == "games")
                    .is_some_and(|games| games.children().any(|node| node.is_element()));
            let Some(position) = index.get(puuid).copied() else {
                return false;
            };
            let league_party = available.then(|| presence_league_party(&root)).flatten();
            let icon_id = presence_league_payload(&root)
                .and_then(|value| {
                    value
                        .get("profileIconId")
                        .or_else(|| value.get("profileIcon"))
                        .and_then(|id| id.as_u64())
                })
                .and_then(|id| u32::try_from(id).ok())
                .or(friends[position].icon_id);
            if friends[position].online == online
                && friends[position].league_party == league_party
                && friends[position].icon_id == icon_id
            {
                return false;
            }
            friends[position].icon_id = icon_id;
            friends[position].online = online;
            friends[position].league_party = league_party;
            true
        }
        _ => false,
    }
}

fn roster_item(item: &roxmltree::Node, self_id: &str) -> Option<Friend> {
    let jid = item.attribute("jid")?;
    let puuid = jid.split('@').next()?.to_owned();
    if puuid.is_empty() || puuid == self_id {
        return None;
    }
    let identity = item
        .children()
        .find(|node| node.is_element() && node.tag_name().name() == "id")?;
    let name = identity.attribute("name")?.trim().to_owned();
    if name.is_empty() {
        return None;
    }
    let tagline = identity.attribute("tagline").unwrap_or_default().to_owned();
    Some(Friend {
        name,
        tagline,
        puuid,
        online: false,
        icon_id: item
            .children()
            .find(|node| node.has_tag_name("lol"))
            .and_then(|node| node.attribute("icon"))
            .and_then(|icon| icon.parse().ok()),
        league_party: None,
    })
}

fn presence_league_party(root: &roxmltree::Node) -> Option<LeagueParty> {
    league_party(&presence_league_payload(root)?)
}

fn presence_league_payload(root: &roxmltree::Node) -> Option<serde_json::Value> {
    let games = root.children().find(|node| node.has_tag_name("games"))?;
    let league = games
        .children()
        .find(|node| node.has_tag_name("league_of_legends"))?;
    let payload = league
        .children()
        .find(|node| node.has_tag_name("p"))?
        .text()?;
    if payload.len() > BODY_LIMIT {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(payload).ok().or_else(|| {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(payload.trim())
            .ok()?;
        serde_json::from_slice(&bytes).ok()
    })?;
    // Both plain/base64 JSON and a JSON-string wrapper occur on Riot's XMPP stream.
    let value = match value {
        serde_json::Value::String(text) => serde_json::from_str(&text).ok()?,
        value => value,
    };
    Some(value)
}

pub(crate) fn valid_party_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// Riot advertises open parties in `pty`; keep only the join target, never the raw presence.
pub(crate) fn league_party(presence: &serde_json::Value) -> Option<LeagueParty> {
    if presence.get("gameMode").and_then(|v| v.as_str()) == Some("TFT") {
        return None;
    }
    if let Some(kind) = presence.get("ptyType").and_then(|v| v.as_str())
        && kind != "open"
    {
        return None;
    }
    if let Some(status) = presence.get("gameStatus").and_then(|v| v.as_str())
        && !matches!(
            status,
            "outOfGame" | "inLobby" | "hostingNormalGame" | "hostingPracticeGame"
        )
        && !status.starts_with("hosting_")
    {
        return None;
    }
    let party: serde_json::Value = serde_json::from_str(presence.get("pty")?.as_str()?).ok()?;
    let id = party.get("partyId")?.as_str()?;
    if !valid_party_id(id) || party.get("isPartyOpen").and_then(|v| v.as_bool()) == Some(false) {
        return None;
    }
    if let (Some(max), Some(members)) = (
        party.get("maxPlayers").and_then(|v| v.as_u64()),
        party.get("summoners").and_then(|v| v.as_array()),
    ) && members.len() as u64 >= max
    {
        return None;
    }
    Some(LeagueParty {
        id: id.to_owned(),
        label: league_lobby_label(presence, &party),
    })
}

fn league_lobby_label(presence: &serde_json::Value, party: &serde_json::Value) -> &'static str {
    let queue = [presence.get("queueId"), party.get("queueId")]
        .into_iter()
        .flatten()
        .find_map(|value| {
            value
                .as_u64()
                .or_else(|| value.as_str()?.parse().ok())
                .filter(|id| *id != 0)
        });
    match queue {
        Some(420) => return "Duo",
        Some(440) => return "Flex",
        Some(450 | 720 | 2400) => return "ARAM",
        Some(1700 | 1750) => return "Arena",
        Some(400 | 430) => return "Normal",
        Some(480) => return "Swift",
        _ => {}
    }
    let kind = presence
        .get("gameQueueType")
        .and_then(|v| v.as_str())
        .or_else(|| {
            presence
                .get("gameStatus")
                .and_then(|v| v.as_str())?
                .strip_prefix("hosting_")
        });
    match kind {
        Some("RANKED_SOLO_5x5") => "Duo",
        Some("RANKED_FLEX_SR") => "Flex",
        Some("ARAM_UNRANKED_5x5" | "ARAM") => "ARAM",
        Some("CHERRY" | "ARENA") => "Arena",
        Some("NORMAL" | "NORMAL_5x5_BLIND" | "NORMAL_5x5_DRAFT") => "Normal",
        _ => match presence.get("gameMode").and_then(|v| v.as_str()) {
            Some("ARAM") => "ARAM",
            Some("CHERRY") => "Arena",
            _ => "Lobby",
        },
    }
}

/// Pulls the next complete stanza out of `buffer`, dropping stream openers.
fn extract_stanza(buffer: &mut String) -> Option<String> {
    loop {
        if !buffer.starts_with('<') {
            match buffer.find('<') {
                Some(position) => {
                    buffer.drain(..position);
                }
                None => {
                    buffer.clear();
                    return None;
                }
            }
        }
        let end = tag_end(buffer)?;
        let self_closing = buffer[..end].ends_with('/');
        let name: String = buffer[1..]
            .chars()
            .take_while(|c| !matches!(c, ' ' | '\t' | '\r' | '\n' | '/' | '>'))
            .collect();
        if name.starts_with("stream:") {
            buffer.drain(..=end);
            continue;
        }
        if self_closing || name.is_empty() {
            let stanza = buffer[..=end].to_owned();
            buffer.drain(..=end);
            return Some(stanza);
        }
        let close = format!("</{name}>");
        let position = buffer[end..].find(&close)?;
        let stop = end + position + close.len();
        let stanza = buffer[..stop].to_owned();
        buffer.drain(..stop);
        return Some(stanza);
    }
}

/// Index of the `>` closing the opening tag, ignoring quoted attribute values.
fn tag_end(buffer: &str) -> Option<usize> {
    let mut quote = None;
    for (position, character) in buffer.char_indices() {
        match character {
            '"' | '\'' if quote.is_none() => quote = Some(character),
            '"' | '\'' if quote == Some(character) => quote = None,
            '>' if quote.is_none() => return Some(position),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lobby_labels_use_queue_ids_and_presence_fallbacks() {
        for (queue, label) in [
            (420, "Duo"),
            (440, "Flex"),
            (450, "ARAM"),
            (2400, "ARAM"),
            (1700, "Arena"),
            (1750, "Arena"),
            (400, "Normal"),
            (480, "Swift"),
        ] {
            let numeric = serde_json::json!({"queueId": queue});
            let string = serde_json::json!({"queueId": queue.to_string()});
            assert_eq!(
                league_lobby_label(&numeric, &serde_json::Value::Null),
                label
            );
            assert_eq!(league_lobby_label(&serde_json::Value::Null, &string), label);
        }
        assert_eq!(
            league_lobby_label(
                &serde_json::json!({"gameStatus":"hosting_RANKED_FLEX_SR"}),
                &serde_json::Value::Null
            ),
            "Flex"
        );
        assert_eq!(
            league_lobby_label(
                &serde_json::json!({"gameQueueType":"RANKED_SOLO_5x5"}),
                &serde_json::Value::Null
            ),
            "Duo"
        );
        assert_eq!(
            league_lobby_label(
                &serde_json::json!({"gameMode":"CHERRY"}),
                &serde_json::Value::Null
            ),
            "Arena"
        );
        assert_eq!(
            league_lobby_label(
                &serde_json::json!({"queueId":999999}),
                &serde_json::Value::Null
            ),
            "Lobby"
        );
    }

    #[test]
    fn a_queue_change_in_the_same_party_updates_the_roster() {
        let mut friends = vec![Friend {
            name: "Alpha".into(),
            puuid: "friend-id".into(),
            ..Friend::default()
        }];
        let mut index = HashMap::from([("friend-id".into(), 0)]);
        for (queue, label) in [(440, "Flex"), (420, "Duo")] {
            let payload = serde_json::json!({"queueId":queue, "ptyType":"open", "pty":r#"{"partyId":"party-a"}"#});
            let xml = format!(
                "<presence from='friend-id@eu1.pvp.net'><games><league_of_legends><p><![CDATA[{payload}]]></p></league_of_legends></games></presence>"
            );
            assert!(absorb(&xml, "self", &mut friends, &mut index));
            let party = friends[0].league_party.as_ref().unwrap();
            assert_eq!(party.id, "party-a");
            assert_eq!(party.label, label);
        }
    }

    #[test]
    fn open_league_party_requires_a_safe_non_full_lobby() {
        let open = serde_json::json!({
            "gameMode": "CLASSIC", "gameStatus": "outOfGame", "ptyType": "open",
            "pty": r#"{"partyId":"party-123","maxPlayers":5,"summoners":[1,2]}"#
        });
        assert_eq!(
            league_party(&open).as_ref().map(|party| party.id.as_str()),
            Some("party-123")
        );
        for (key, value) in [
            ("gameMode", "TFT"),
            ("gameStatus", "inGame"),
            ("gameStatus", "inQueue"),
            ("ptyType", "closed"),
            ("pty", ""),
            ("pty", "not json"),
            ("pty", r#"{"partyId":"../other"}"#),
            (
                "pty",
                r#"{"partyId":"party-123","maxPlayers":2,"summoners":[1,2]}"#,
            ),
        ] {
            let mut presence = open.clone();
            presence[key] = value.into();
            assert!(league_party(&presence).is_none(), "{key}={value}");
        }
        assert!(!valid_party_id(""));
        assert!(!valid_party_id(&"x".repeat(129)));
        assert!(!valid_party_id("id?redirect=other"));
    }

    #[test]
    fn quoted_xmpp_json_and_hosting_status_keep_open_lobbies_joinable() {
        for status in [
            "hosting_NORMAL",
            "hosting_RANKED_SOLO_5x5",
            "hosting_RANKED_FLEX_SR",
            "hosting_CUSTOM",
        ] {
            let payload = serde_json::json!({
                "gameMode": "CLASSIC", "gameStatus": status, "ptyType": "open",
                "pty": r#"{"partyId":"party-123","isPartyOpen":true,"maxPlayers":5,"summoners":[1]}"#,
            });
            let plain = payload.to_string();
            let quoted = serde_json::to_string(&plain).unwrap();
            for encoded in [
                plain.clone(),
                quoted.clone(),
                base64::engine::general_purpose::STANDARD.encode(plain),
                base64::engine::general_purpose::STANDARD.encode(quoted),
            ] {
                let xml = format!(
                    "<presence><games><league_of_legends><p>{}</p></league_of_legends></games></presence>",
                    encoded.replace('"', "&quot;")
                );
                let document = roxmltree::Document::parse(&xml).unwrap();
                assert_eq!(
                    presence_league_party(&document.root_element())
                        .as_ref()
                        .map(|party| party.id.as_str()),
                    Some("party-123")
                );
            }
            let mut closed = payload;
            closed["pty"] = r#"{"partyId":"party-123","isPartyOpen":false}"#.into();
            assert!(league_party(&closed).is_none());
        }
        for payload in ["null", "[]", "42", "\"not json\"", "broken"] {
            let xml = format!(
                "<presence><games><league_of_legends><p>{payload}</p></league_of_legends></games></presence>"
            );
            let document = roxmltree::Document::parse(&xml).unwrap();
            assert!(presence_league_party(&document.root_element()).is_none());
        }
    }

    #[test]
    fn presence_updates_party_even_when_online_does_not_change() {
        let mut friends = vec![Friend {
            name: "Alpha".into(),
            puuid: "friend-id".into(),
            ..Friend::default()
        }];
        let mut index = HashMap::from([("friend-id".into(), 0)]);
        let presence = |id: &str| {
            let payload = serde_json::json!({
                "gameStatus": "outOfGame", "ptyType": "open",
                "pty": serde_json::json!({"partyId": id}).to_string()
            })
            .to_string()
            .replace('"', "&quot;");
            format!(
                "<presence from='friend-id@eu1.pvp.net/RC-1'><games><league_of_legends><p>{payload}</p></league_of_legends></games></presence>"
            )
        };
        assert!(absorb(
            &presence("party-a"),
            "self",
            &mut friends,
            &mut index
        ));
        assert_eq!(
            friends[0]
                .league_party
                .as_ref()
                .map(|party| party.id.as_str()),
            Some("party-a")
        );
        assert!(absorb(
            &presence("party-b"),
            "self",
            &mut friends,
            &mut index
        ));
        assert_eq!(
            friends[0]
                .league_party
                .as_ref()
                .map(|party| party.id.as_str()),
            Some("party-b")
        );
        assert!(!absorb(
            &presence("party-b"),
            "self",
            &mut friends,
            &mut index
        ));
        assert!(absorb(
            "<presence from='friend-id@eu1.pvp.net'><games><league_of_legends><p>invalid</p></league_of_legends></games></presence>",
            "self",
            &mut friends,
            &mut index
        ));
        assert!(friends[0].online);
        assert!(friends[0].league_party.is_none());
        absorb(&presence("party-a"), "self", &mut friends, &mut index);
        assert!(absorb(
            "<presence from='friend-id@eu1.pvp.net' type='unavailable'/>",
            "self",
            &mut friends,
            &mut index
        ));
        assert!(!friends[0].online);
        assert!(friends[0].league_party.is_none());
    }

    const SETTINGS: &str = "psl:
  authorization:
    riot-client:
      claims:
      id_token: eyJhbGciOi
      is_dpop_bound: false
      refresh_token: fixture-refresh-token
      scopes:
    other:
      refresh_token: decoy
  unrelated: true
";

    #[test]
    fn settings_value_comes_from_the_riot_client_block_only() {
        assert_eq!(
            setting_value(SETTINGS, "refresh_token").as_deref(),
            Some("fixture-refresh-token")
        );
        assert_eq!(
            setting_value(SETTINGS, "is_dpop_bound").as_deref(),
            Some("false")
        );
        assert!(
            setting_value(
                "psl:\n  authorization:\n    riot-client:\n",
                "refresh_token"
            )
            .is_none()
        );
        assert!(setting_value(SETTINGS, "missing").is_none());
        let quoted = "    riot-client:\n      refresh_token: 'quoted-value'\n";
        assert_eq!(
            setting_value(quoted, "refresh_token").as_deref(),
            Some("quoted-value")
        );
    }

    #[test]
    fn stanza_splitter_skips_stream_openers_and_keeps_self_closing() {
        let mut buffer = "<stream:stream to='eu1.pvp.net'><iq id='a'/>".to_owned();
        assert_eq!(extract_stanza(&mut buffer).as_deref(), Some("<iq id='a'/>"));
        assert!(extract_stanza(&mut buffer).is_none());

        buffer.push_str("<presence from='p@eu1.pvp.net/x'><games><lol/></games></presence><iq id='b' type='result'/>");
        let first = extract_stanza(&mut buffer).unwrap();
        assert!(first.starts_with("<presence"));
        assert!(first.contains("<lol/>"));
        assert_eq!(
            extract_stanza(&mut buffer).as_deref(),
            Some("<iq id='b' type='result'/>")
        );

        buffer.push_str("<presence from='q@eu1.pvp.net'>");
        assert!(extract_stanza(&mut buffer).is_none());
        buffer.push_str("</presence>");
        assert!(extract_stanza(&mut buffer).is_some());
    }

    #[test]
    fn summoner_icons_update_without_losing_the_last_known_icon() {
        let mut friends = Vec::new();
        let mut index = HashMap::new();
        let iq = "<iq><query xmlns='jabber:iq:riotgames:roster'><item jid='friend@chat'><id name='Friend'/><lol icon='29'/></item></query></iq>";
        assert!(absorb(iq, "self", &mut friends, &mut index));
        assert_eq!(friends[0].icon_id, Some(29));
        for encoded in [false, true] {
            let payload = r#"{"profileIconId":5027}"#;
            let payload = if encoded {
                base64::engine::general_purpose::STANDARD.encode(payload)
            } else {
                payload.to_owned()
            };
            let xml = format!(
                "<presence from='friend@chat'><games><league_of_legends><p>{payload}</p></league_of_legends></games></presence>"
            );
            absorb(&xml, "self", &mut friends, &mut index);
            assert_eq!(friends[0].icon_id, Some(5027));
        }
        absorb(
            "<presence from='friend@chat' type='unavailable'/>",
            "self",
            &mut friends,
            &mut index,
        );
        assert_eq!(friends[0].icon_id, Some(5027));
        absorb(
            "<presence from='friend@chat'><games><league_of_legends><p>{&quot;profileIconId&quot;:4294967296}</p></league_of_legends></games></presence>",
            "self",
            &mut friends,
            &mut index,
        );
        assert_eq!(friends[0].icon_id, Some(5027));
    }

    #[test]
    fn roster_iq_fills_names_and_presence_marks_online() {
        let iq = "<iq id='2' type='result'><query xmlns='jabber:iq:riotgames:roster'>\
<item jid='puuid-a@eu1.pvp.net' name='Alpha' subscription='both'><id name='Alpha' tagline='EUW'/><lol name='AlphaLol'/></item>\
<item jid='puuid-b@eu1.pvp.net' name='Bravo' subscription='both'><id name='Bravo' tagline='1234'/></item>\
<item jid='self-puuid@eu1.pvp.net' name='Me'><id name='Me' tagline='0001'/></item>\
</query></iq>";
        let mut friends = Vec::new();
        let mut index = HashMap::new();
        assert!(absorb(iq, "self-puuid", &mut friends, &mut index));
        assert_eq!(friends.len(), 2);
        assert_eq!(friends[0].name, "Alpha");
        assert_eq!(friends[0].tagline, "EUW");
        assert_eq!(friends[1].name, "Bravo");
        assert!(friends.iter().all(|friend| !friend.online));

        let online = "<presence from='puuid-b@eu1.pvp.net/RC-1'><games><lol><st>chat</st></lol></games><show>chat</show></presence>";
        assert!(absorb(online, "self-puuid", &mut friends, &mut index));
        assert_eq!(index.get("puuid-b").copied(), Some(1));
        assert!(friends[1].online);

        let away = "<presence from='puuid-b@eu1.pvp.net/RC-1'><show>away</show></presence>";
        assert!(absorb(away, "self-puuid", &mut friends, &mut index));
        assert!(!friends[1].online);

        let gone = "<presence from='puuid-a@eu1.pvp.net/RC-1' type='unavailable'/>";
        assert!(!absorb(gone, "self-puuid", &mut friends, &mut index));

        let me = "<presence from='self-puuid@eu1.pvp.net/RC-1'><games><lol/></games></presence>";
        assert!(!absorb(me, "self-puuid", &mut friends, &mut index));
    }

    #[test]
    fn chat_endpoint_prefers_affinity_then_falls_back() {
        let config: serde_json::Value = serde_json::from_str(
            r#"{"chat.host":"fallback.chat.si.riotgames.com","chat.port":5223,
                "chat.affinities":{"euw1":"euw1.chat.si.riotgames.com"}}"#,
        )
        .unwrap();
        assert_eq!(
            chat_endpoint(&config, Some("euw1")),
            Some(("euw1.chat.si.riotgames.com".into(), 5223))
        );
        assert_eq!(
            chat_endpoint(&config, Some("unknown")),
            Some(("fallback.chat.si.riotgames.com".into(), 5223))
        );
        assert_eq!(
            chat_endpoint(&config, None),
            Some(("fallback.chat.si.riotgames.com".into(), 5223))
        );
        let no_port: serde_json::Value = serde_json::from_str(r#"{"chat.host":"h"}"#).unwrap();
        assert_eq!(chat_endpoint(&no_port, None), Some(("h".into(), 5223)));
    }

    #[test]
    fn xmpp_domain_uses_region_alias_not_chat_host() {
        assert_eq!(
            xmpp_domain(Some("euw1"), "euw1.chat.si.riotgames.com"),
            "eu1.pvp.net"
        );
        assert_eq!(
            xmpp_domain(Some("na1"), "na2.chat.si.riotgames.com"),
            "na2.pvp.net"
        );
        assert_eq!(
            xmpp_domain(Some("us-br1"), "br.chat.si.riotgames.com"),
            "br1.pvp.net"
        );
        assert_eq!(xmpp_domain(Some("EUW1"), "h"), "eu1.pvp.net");
    }

    #[test]
    fn presence_hides_everything_when_appear_offline() {
        assert_eq!(
            presence(true),
            "<presence><show>offline</show><status/></presence>"
        );
        assert!(!presence(false).contains("offline"));
    }

    #[test]
    fn pas_token_accepts_json_string_or_quoted_body() {
        assert_eq!(
            pas_token(br#""abc.def.ghi""#).as_deref(),
            Some("abc.def.ghi")
        );
        assert_eq!(
            pas_token(b"\"abc.def.ghi\"").as_deref(),
            Some("abc.def.ghi")
        );
        assert_eq!(
            pas_token(b"  abc.def.ghi \n").as_deref(),
            Some("abc.def.ghi")
        );
        assert_eq!(pas_token(b"\"\""), None);
    }

    #[test]
    fn encode_escapes_token_characters() {
        assert_eq!(encode("a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(encode("a b+c/="), "a%20b%2Bc%2F%3D");
    }
}
