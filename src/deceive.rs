use std::{
    collections::HashMap,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener as StdTcpListener, ToSocketAddrs},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, SystemTime},
};

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD},
};
use native_tls::{Identity, TlsAcceptor as NativeTlsAcceptor, TlsConnector as NativeTlsConnector};
use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    time::timeout,
};
use tokio_native_tls::{TlsAcceptor, TlsConnector};

pub const LOCALHOST_DOMAIN: &str = "deceive-localhost.molenzwiebel.xyz";
const CONFIG_HOST: &str = "clientconfig.rpg.riotgames.com";
const GEO_PAS_HOST: &str = "riot-geo.pas.si.riotgames.com";
const GEO_PAS_PATH: &str = "/pas/v1/service/chat";
const CERT_HOST: &str = "mln.cx";
const CERT_PATH: &str = "/deceive/localhost.pfx";
const CERT_FILE: &str = "localhostCert.pfx";
const CERT_MAX_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const CERT_LIMIT: usize = 64 * 1024;
pub(crate) const CONFIG_LIMIT: usize = 2 * 1024 * 1024;
const HEADER_LIMIT: usize = 64 * 1024;
const MAX_PENDING: usize = 1024 * 1024;
const PRESENCE_MARKER: &[u8] = b"<presence";
const PRESENCE_CLOSE: &[u8] = b"</presence>";
const REMOVED_GAMES: &[&str] = &[
    "league_of_legends",
    "bacon",
    "lion",
    "keystone",
    "riot_client",
    "teamfighttactics",
    "valorant",
];

struct Shared {
    chat_port: u16,
    upstream: Mutex<Option<(String, u16)>>,
}

pub struct Session {
    config_port: u16,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Session {
    pub fn start(cache_dir: &Path) -> io::Result<Self> {
        if !localhost_resolution_ok() {
            return Err(io::Error::other(format!(
                "Cannot appear offline because {LOCALHOST_DOMAIN} does not resolve to 127.0.0.1 on this PC. Switch DNS (for example to 1.1.1.1) or add '127.0.0.1 {LOCALHOST_DOMAIN}' to the Windows hosts file, then retry, or turn off Appear as offline."
            )));
        }
        let identity = load_identity(cache_dir)?;
        let acceptor = NativeTlsAcceptor::new(identity).map_err(|e| {
            io::Error::other(format!("Could not configure the local chat proxy: {e}"))
        })?;
        let chat_listener = bind_loopback()?;
        let chat_port = chat_listener.local_addr()?.port();
        let config_listener = bind_loopback()?;
        let config_port = config_listener.local_addr()?.port();
        chat_listener.set_nonblocking(true)?;
        config_listener.set_nonblocking(true)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (stop, stop_rx) = oneshot::channel();
        let shared = Arc::new(Shared {
            chat_port,
            upstream: Mutex::new(None),
        });
        let acceptor = Arc::new(TlsAcceptor::from(acceptor));
        let thread = thread::Builder::new()
            .name("qswitch-deceive".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let chat_listener = match TcpListener::from_std(chat_listener) {
                        Ok(listener) => listener,
                        Err(error) => {
                            log::error!("deceive.start.failed listener=chat error={error}");
                            return;
                        }
                    };
                    let config_listener = match TcpListener::from_std(config_listener) {
                        Ok(listener) => listener,
                        Err(error) => {
                            log::error!("deceive.start.failed listener=config error={error}");
                            return;
                        }
                    };
                    tokio::spawn(config_loop(config_listener, shared.clone()));
                    tokio::spawn(chat_loop(chat_listener, acceptor, shared));
                    let _ = stop_rx.await;
                });
            })?;
        log::info!("deceive.started config_port={config_port} chat_port={chat_port}");
        Ok(Self {
            config_port,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    pub fn config_port(&self) -> u16 {
        self.config_port
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        log::info!("deceive.stopped config_port={}", self.config_port);
    }
}

fn bind_loopback() -> io::Result<StdTcpListener> {
    StdTcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
}

pub(crate) fn localhost_resolution_ok() -> bool {
    (LOCALHOST_DOMAIN, 443)
        .to_socket_addrs()
        .map(|addresses| {
            addresses
                .into_iter()
                .any(|address| address.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST))
        })
        .unwrap_or(false)
}

fn cert_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join(CERT_FILE)
}

fn load_identity(cache_dir: &Path) -> io::Result<Identity> {
    let path = cert_path(cache_dir);
    let cached = std::fs::read(&path)
        .ok()
        .filter(|bytes| !bytes.is_empty() && bytes.len() <= CERT_LIMIT);
    if let Some(bytes) = &cached {
        let fresh = std::fs::metadata(&path)
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_some_and(|age| age < CERT_MAX_AGE);
        if fresh && let Ok(identity) = Identity::from_pkcs12(bytes, "") {
            return Ok(identity);
        }
    }
    match fetch_certificate() {
        Ok(bytes) => {
            let identity = Identity::from_pkcs12(&bytes, "").map_err(|e| {
                io::Error::other(format!("Downloaded Deceive certificate is invalid: {e}"))
            })?;
            if let Err(error) =
                std::fs::create_dir_all(cache_dir).and_then(|()| std::fs::write(&path, &bytes))
            {
                log::warn!("deceive.cert.cache_failed error={error}");
            }
            Ok(identity)
        }
        Err(error) => {
            if let Some(bytes) = cached {
                log::warn!("deceive.cert.refresh_failed cache_fallback=1 error={error}");
                Identity::from_pkcs12(&bytes, "").map_err(|e| {
                    io::Error::other(format!(
                        "Could not load the cached Deceive certificate: {e}"
                    ))
                })
            } else {
                Err(io::Error::new(
                    error.kind(),
                    format!("Could not download the Deceive proxy certificate: {error}"),
                ))
            }
        }
    }
}

fn fetch_certificate() -> io::Result<Vec<u8>> {
    let (status, bytes) =
        crate::riot::https_get_status(CERT_HOST, 443, CERT_PATH, &[], CERT_LIMIT)?;
    if status != 200 {
        return Err(io::Error::other(format!(
            "Certificate download returned HTTP {status}."
        )));
    }
    Ok(bytes)
}

struct RewrittenConfig {
    body: Vec<u8>,
    upstream: Option<(String, u16)>,
}

pub(crate) fn parse_affinity_from_pas(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?.trim();
    let token =
        serde_json::from_str::<String>(text).unwrap_or_else(|_| text.trim_matches('"').to_owned());
    let payload = token.split('.').nth(1)?.trim_end_matches('=');
    let decoded = URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| STANDARD_NO_PAD.decode(payload))
        .ok()?;
    let value: Value = serde_json::from_slice(&decoded).ok()?;
    value.get("affinity")?.as_str().map(str::to_owned)
}

fn rewrite_client_config(
    body: &[u8],
    local_port: u16,
    auth: Option<&str>,
) -> io::Result<RewrittenConfig> {
    let mut root: Value = serde_json::from_slice(body)
        .map_err(|_| io::Error::other("Client configuration is not valid JSON."))?;
    let config = root
        .as_object_mut()
        .ok_or_else(|| io::Error::other("Client configuration is not a JSON object."))?;

    let fallback_host = config
        .get("chat.host")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if config.contains_key("chat.host") {
        config.insert("chat.host".into(), Value::String(LOCALHOST_DOMAIN.into()));
    }

    let original_port = config
        .get("chat.port")
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok());
    if config.contains_key("chat.port") {
        config.insert("chat.port".into(), Value::from(local_port));
    }

    let mut affinity_hosts = HashMap::new();
    let mut has_affinities = false;
    if let Some(Value::Object(affinities)) = config.get_mut("chat.affinities") {
        has_affinities = true;
        for (key, value) in affinities.iter() {
            if let Some(host) = value.as_str() {
                affinity_hosts.insert(key.clone(), host.to_owned());
            }
        }
        for value in affinities.values_mut() {
            *value = Value::String(LOCALHOST_DOMAIN.into());
        }
    }

    let affinity_enabled = config
        .get("chat.affinity.enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let affinity = (affinity_enabled && has_affinities)
        .then(|| auth.and_then(fetch_affinity))
        .flatten();
    let upstream_host = affinity
        .as_deref()
        .and_then(|key| affinity_hosts.get(key).cloned())
        .or(fallback_host);
    let upstream = match (upstream_host, original_port) {
        (Some(host), Some(port)) if port != 0 => Some((host, port)),
        _ => None,
    };
    let body = serde_json::to_vec(&root)
        .map_err(|_| io::Error::other("Could not encode client configuration."))?;
    Ok(RewrittenConfig { body, upstream })
}

fn fetch_affinity(auth: &str) -> Option<String> {
    let headers = [("Authorization".to_owned(), auth.to_owned())];
    let (status, body) =
        crate::riot::https_get_status(GEO_PAS_HOST, 443, GEO_PAS_PATH, &headers, 64 * 1024).ok()?;
    if !(200..300).contains(&status) {
        log::warn!("deceive.affinity.unavailable status={status}");
        return None;
    }
    let affinity = parse_affinity_from_pas(&body);
    if affinity.is_none() {
        log::warn!("deceive.affinity.unreadable");
    }
    affinity
}

struct HttpRequest {
    method: String,
    target: String,
    headers: HashMap<String, String>,
}

async fn read_http_request(stream: &mut TcpStream) -> io::Result<HttpRequest> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    let end = loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Client closed the config request.",
            ));
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(position) = find_subslice(&buffer, b"\r\n\r\n") {
            break position;
        }
        if buffer.len() > HEADER_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Config request headers are too large.",
            ));
        }
    };
    let head = std::str::from_utf8(&buffer[..end])
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Config request is not valid."))?;
    let mut lines = head.split("\r\n");
    let mut parts = lines
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Missing request line."))?
        .split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or_default().to_owned();
    let version = parts.next().unwrap_or_default();
    if parts.next().is_some() || !version.starts_with("HTTP/") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Malformed request line.",
        ));
    }
    let mut headers = HashMap::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        if !name.is_empty() && !value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
            headers.entry(name).or_insert_with(|| value.to_owned());
        }
    }
    Ok(HttpRequest {
        method,
        target,
        headers,
    })
}

fn valid_config_path(target: &str) -> bool {
    target.starts_with('/') && target.len() <= 1024 && target.bytes().all(|b| b.is_ascii_graphic())
}

async fn write_http_response(stream: &mut TcpStream, status: u32, body: &[u8]) -> io::Result<()> {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Status",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    let _ = stream.shutdown().await;
    Ok(())
}

async fn serve_config(mut stream: TcpStream, shared: Arc<Shared>) -> io::Result<()> {
    let request = timeout(Duration::from_secs(15), read_http_request(&mut stream))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Config request timed out."))??;
    if request.method != "GET" {
        return write_http_response(&mut stream, 405, b"").await;
    }
    if !valid_config_path(&request.target) {
        return write_http_response(&mut stream, 400, b"").await;
    }
    let auth = request.headers.get("authorization").cloned();
    let mut forward_headers = Vec::new();
    for (header_name, canonical) in [
        ("user-agent", "User-Agent"),
        ("x-riot-entitlements-jwt", "X-Riot-Entitlements-JWT"),
        ("authorization", "Authorization"),
    ] {
        if let Some(value) = request.headers.get(header_name) {
            forward_headers.push((canonical.to_owned(), value.clone()));
        }
    }
    let path = request.target.clone();
    let upstream = tokio::task::spawn_blocking(move || {
        crate::riot::https_get_status(CONFIG_HOST, 443, &path, &forward_headers, CONFIG_LIMIT)
    })
    .await
    .map_err(|e| io::Error::other(format!("Config request task failed: {e}")))??;
    let (status, body) = upstream;
    let (out_status, out_body) = if !(200..300).contains(&status) {
        (status, body)
    } else {
        let chat_port = shared.chat_port;
        let rewritten = tokio::task::spawn_blocking(move || {
            rewrite_client_config(&body, chat_port, auth.as_deref())
        })
        .await
        .map_err(|e| io::Error::other(format!("Config rewrite task failed: {e}")))?;
        match rewritten {
            Ok(rewritten) => {
                if let Some(upstream) = rewritten.upstream
                    && let Ok(mut current) = shared.upstream.lock()
                {
                    *current = Some(upstream);
                }
                (status, rewritten.body)
            }
            Err(error) => {
                log::error!("deceive.config.rewrite_failed error={error}");
                (502, Vec::new())
            }
        }
    };
    write_http_response(&mut stream, out_status, &out_body).await
}

async fn config_loop(listener: TcpListener, shared: Arc<Shared>) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let shared = shared.clone();
                tokio::spawn(async move {
                    if let Err(error) = serve_config(stream, shared).await {
                        log::warn!("deceive.config.request_failed error={error}");
                    }
                });
            }
            Err(error) => {
                log::warn!("deceive.config.accept_failed error={error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn marker_prefix_suffix(bytes: &[u8]) -> usize {
    let max = (PRESENCE_MARKER.len() - 1).min(bytes.len());
    for length in (1..=max).rev() {
        if bytes[bytes.len() - length..] == PRESENCE_MARKER[..length] {
            return length;
        }
    }
    0
}

fn rewrite_presence_stanza(stanza: &[u8]) -> Option<Vec<u8>> {
    let text = match std::str::from_utf8(stanza) {
        Ok(text) => text,
        Err(_) => {
            log::warn!("deceive.presence.invalid_utf8");
            return None;
        }
    };
    let document = match roxmltree::Document::parse(text) {
        Ok(document) => document,
        Err(_) => {
            log::warn!("deceive.presence.invalid_xml");
            return None;
        }
    };
    let root = document.root_element();
    if root.tag_name().name() != "presence" {
        return Some(stanza.to_vec());
    }
    if root.attribute("to").is_some() {
        return Some(stanza.to_vec());
    }
    let mut edits: Vec<(Range<usize>, &'static str)> = Vec::new();
    for child in root.children().filter(|node| node.is_element()) {
        match child.tag_name().name() {
            "show" => edits.push((child.range(), "<show>offline</show>")),
            "status" => edits.push((child.range(), "")),
            "games" => {
                for game in child.children().filter(|node| node.is_element()) {
                    if REMOVED_GAMES.contains(&game.tag_name().name()) {
                        edits.push((game.range(), ""));
                    }
                }
            }
            _ => {}
        }
    }
    if edits.is_empty() {
        return Some(stanza.to_vec());
    }
    edits.sort_by_key(|(range, _)| range.start);
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    for (range, replacement) in edits {
        if range.start < cursor || range.end > text.len() {
            continue;
        }
        output.push_str(&text[cursor..range.start]);
        output.push_str(replacement);
        cursor = range.end;
    }
    output.push_str(&text[cursor..]);
    Some(output.into_bytes())
}

fn forward_client_bytes(pending: &mut Vec<u8>) -> Vec<u8> {
    let mut output = Vec::new();
    loop {
        let Some(position) = find_subslice(pending, PRESENCE_MARKER) else {
            let keep = marker_prefix_suffix(pending);
            let flush = pending.len() - keep;
            output.extend_from_slice(&pending[..flush]);
            pending.drain(..flush);
            break;
        };
        let marker_end = position + PRESENCE_MARKER.len();
        if marker_end >= pending.len() {
            output.extend_from_slice(&pending[..position]);
            pending.drain(..position);
            break;
        }
        if !matches!(
            pending[marker_end],
            b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n'
        ) {
            output.extend_from_slice(&pending[..marker_end]);
            pending.drain(..marker_end);
            continue;
        }
        output.extend_from_slice(&pending[..position]);
        pending.drain(..position);
        let Some(tag_end) = pending.iter().position(|byte| *byte == b'>') else {
            break;
        };
        if tag_end == 0 {
            output.push(pending.remove(0));
            continue;
        }
        if pending[tag_end - 1] == b'/' {
            let stanza: Vec<u8> = pending.drain(..=tag_end).collect();
            if let Some(rewritten) = rewrite_presence_stanza(&stanza) {
                output.extend_from_slice(&rewritten);
            }
            continue;
        }
        let Some(close_offset) = find_subslice(&pending[tag_end + 1..], PRESENCE_CLOSE) else {
            break;
        };
        let end = tag_end + 1 + close_offset + PRESENCE_CLOSE.len();
        let stanza: Vec<u8> = pending.drain(..end).collect();
        if let Some(rewritten) = rewrite_presence_stanza(&stanza) {
            output.extend_from_slice(&rewritten);
        }
    }
    output
}

async fn serve_chat(
    stream: TcpStream,
    acceptor: Arc<TlsAcceptor>,
    shared: Arc<Shared>,
) -> io::Result<()> {
    let client = timeout(Duration::from_secs(30), acceptor.accept(stream))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Client TLS handshake timed out."))?
        .map_err(|error| io::Error::other(format!("Client TLS handshake failed: {error}")))?;
    let upstream = shared
        .upstream
        .lock()
        .ok()
        .and_then(|current| current.clone())
        .ok_or_else(|| {
            io::Error::other("Chat was requested before the configuration was patched.")
        })?;
    let tcp = timeout(
        Duration::from_secs(20),
        TcpStream::connect((upstream.0.as_str(), upstream.1)),
    )
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Chat server connection timed out."))?
    .map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Cannot connect to the chat server: {error}"),
        )
    })?;
    let connector = NativeTlsConnector::new().map_err(|error| {
        io::Error::other(format!("Could not configure the chat TLS client: {error}"))
    })?;
    let connector = TlsConnector::from(connector);
    let server = timeout(Duration::from_secs(20), connector.connect(&upstream.0, tcp))
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "Chat server TLS handshake timed out.",
            )
        })?
        .map_err(|error| io::Error::other(format!("Chat server TLS handshake failed: {error}")))?;
    let (mut client_read, mut client_write) = tokio::io::split(client);
    let (mut server_read, mut server_write) = tokio::io::split(server);
    let client_to_server = async {
        let mut pending = Vec::new();
        let mut buffer = [0u8; 16384];
        loop {
            let read = client_read.read(&mut buffer).await?;
            if read == 0 {
                break;
            }
            pending.extend_from_slice(&buffer[..read]);
            if pending.len() > MAX_PENDING {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Client XMPP stream did not contain a complete stanza.",
                ));
            }
            let outgoing = forward_client_bytes(&mut pending);
            if !outgoing.is_empty() {
                server_write.write_all(&outgoing).await?;
            }
        }
        if !pending.is_empty() {
            let _ = server_write.write_all(&pending).await;
        }
        let _ = server_write.shutdown().await;
        Ok::<(), io::Error>(())
    };
    let server_to_client = async {
        let mut buffer = [0u8; 16384];
        loop {
            let read = server_read.read(&mut buffer).await?;
            if read == 0 {
                break;
            }
            client_write.write_all(&buffer[..read]).await?;
        }
        let _ = client_write.shutdown().await;
        Ok::<(), io::Error>(())
    };
    tokio::select! {
        result = client_to_server => {
            if let Err(error) = result {
                log::debug!("deceive.chat.client_direction_closed error={error}");
            }
        }
        result = server_to_client => {
            if let Err(error) = result {
                log::debug!("deceive.chat.server_direction_closed error={error}");
            }
        }
    }
    Ok(())
}

async fn chat_loop(listener: TcpListener, acceptor: Arc<TlsAcceptor>, shared: Arc<Shared>) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let acceptor = acceptor.clone();
                let shared = shared.clone();
                tokio::spawn(async move {
                    if let Err(error) = serve_chat(stream, acceptor, shared).await {
                        log::warn!("deceive.chat.connection_failed error={error}");
                    }
                });
            }
            Err(error) => {
                log::warn!("deceive.chat.accept_failed error={error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_config_rewrites_chat_endpoints_and_keeps_fallback_host() {
        let body = br#"{
            "chat.host": "chat.example.invalid",
            "chat.port": 5223,
            "chat.affinity.enabled": false,
            "chat.affinities": {"eu": "eu-chat.example.invalid", "na": "na-chat.example.invalid"},
            "unrelated": true
        }"#;
        let rewritten = rewrite_client_config(body, 45678, Some("fixture-token")).unwrap();
        let value: Value = serde_json::from_slice(&rewritten.body).unwrap();
        assert_eq!(value["chat.host"], LOCALHOST_DOMAIN);
        assert_eq!(value["chat.port"], 45678);
        assert_eq!(value["chat.affinities"]["eu"], LOCALHOST_DOMAIN);
        assert_eq!(value["chat.affinities"]["na"], LOCALHOST_DOMAIN);
        assert_eq!(value["unrelated"], true);
        assert_eq!(
            rewritten.upstream,
            Some(("chat.example.invalid".into(), 5223))
        );
        assert!(!String::from_utf8_lossy(&rewritten.body).contains("fixture-token"));
    }

    #[test]
    fn client_config_affinity_payload_selects_upstream_host() {
        let uuid = "00000000-0000-0000-0000-000000000000";
        let jid = "41c322a1-b328-495b-a004-5ccd3e45eae8@eu1.pvp.net";
        let _ = (uuid, jid);
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#);
        let payload = URL_SAFE_NO_PAD.encode(br#"{"affinity":"eu"}"#);
        let jwt = format!("{header}.{payload}.signature");
        assert_eq!(
            parse_affinity_from_pas(jwt.as_bytes()).as_deref(),
            Some("eu")
        );
        let quoted = format!("\"{jwt}\"");
        assert_eq!(
            parse_affinity_from_pas(quoted.as_bytes()).as_deref(),
            Some("eu")
        );
        assert!(parse_affinity_from_pas(b"not-a-token").is_none());
        assert!(parse_affinity_from_pas(b"a.!!!.c").is_none());
    }

    #[test]
    fn client_config_rejects_invalid_payloads() {
        assert!(rewrite_client_config(b"not json", 1234, None).is_err());
        assert!(rewrite_client_config(b"[]", 1234, None).is_err());
        let rewritten =
            rewrite_client_config(br#"{"chat.host":"h","chat.port":1}"#, 99, None).unwrap();
        assert_eq!(rewritten.upstream, Some(("h".into(), 1)));
        let missing_port = rewrite_client_config(br#"{"chat.host":"h"}"#, 99, None).unwrap();
        assert_eq!(missing_port.upstream, None);
    }

    #[test]
    fn presence_offline_rewrite_hides_games_and_show() {
        let stanza = b"<presence id='p1'><show>chat</show><status>Ready</status><games><league_of_legends><st>chat</st></league_of_legends><valorant><st>chat</st><p>fixture</p></valorant><bacon><st>chat</st></bacon><custom><st>chat</st></custom></games><priority>1</priority></presence>";
        let rewritten = rewrite_presence_stanza(stanza).unwrap();
        let text = String::from_utf8(rewritten).unwrap();
        assert!(text.contains("<show>offline</show>"));
        assert!(!text.contains("<status>"));
        assert!(!text.contains("league_of_legends"));
        assert!(!text.contains("valorant"));
        assert!(!text.contains("<bacon>"));
        assert!(text.contains("<custom><st>chat</st></custom>"));
        assert!(text.contains("id='p1'"));
        assert!(text.contains("<priority>1</priority>"));
        let document = roxmltree::Document::parse(&text).unwrap();
        assert!(document.root_element().tag_name().name() == "presence");
    }

    #[test]
    fn presence_rewrite_keeps_directed_presence_and_self_closing_forms() {
        let directed =
            b"<presence to='room@muc.example'><show>chat</show><status>Here</status></presence>";
        assert_eq!(
            rewrite_presence_stanza(directed).unwrap(),
            directed.to_vec()
        );
        let self_closing = b"<presence id='empty'/>";
        assert_eq!(
            rewrite_presence_stanza(self_closing).unwrap(),
            self_closing.to_vec()
        );
        assert!(rewrite_presence_stanza(b"<presence><broken></presence>").is_none());
        assert_eq!(
            rewrite_presence_stanza(b"<message><body>hi</body></message>").unwrap(),
            b"<message><body>hi</body></message>"
        );
    }

    #[test]
    fn stream_buffer_handles_split_markers_and_multiple_stanzas() {
        let mut pending = Vec::new();
        pending.extend_from_slice(b"<stream:stream><pres");
        assert_eq!(forward_client_bytes(&mut pending), b"<stream:stream>");
        assert_eq!(pending, b"<pres");

        pending.extend_from_slice(b"ence id='a'><show>chat</show></presence><iq id='x'/><presence id='b'><show>chat</show></presence>");
        let output = forward_client_bytes(&mut pending);
        let text = String::from_utf8(output).unwrap();
        assert_eq!(text.matches("<show>offline</show>").count(), 2);
        assert!(text.contains("<iq id='x'/>"));
        assert!(pending.is_empty());

        let mut split_close = b"<presence id='c'><show>chat</show></pres".to_vec();
        let first = forward_client_bytes(&mut split_close);
        assert!(first.is_empty());
        split_close.extend_from_slice(b"ence>");
        let second = forward_client_bytes(&mut split_close);
        let text = String::from_utf8(second).unwrap();
        assert!(text.contains("<show>offline</show>"));
        assert!(split_close.is_empty());
    }

    #[test]
    fn marker_prefix_suffix_keeps_partial_markers() {
        assert_eq!(marker_prefix_suffix(b"abc<"), 1);
        assert_eq!(marker_prefix_suffix(b"abc<pre"), 4);
        assert_eq!(marker_prefix_suffix(b"abc<pres"), 5);
        assert_eq!(marker_prefix_suffix(b"abc<prex"), 0);
        assert_eq!(marker_prefix_suffix(b"abc>"), 0);
    }

    #[test]
    fn config_path_validation_rejects_injection() {
        assert!(valid_config_path("/v1/config?x=1"));
        for path in [
            "",
            "http://elsewhere/",
            "/v1/config x",
            "/v1/config\r\nX: y",
            "no-slash",
        ] {
            assert!(!valid_config_path(path), "{path:?}");
        }
    }
}
