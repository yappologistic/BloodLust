//! Local per-job HTTP/CONNECT proxy for `yt-dlp`.
// Long file: includes ephemeral CA generation, HTTP/CONNECT/TLS mediation, and integration tests.
//!
//! Routing media subprocess traffic through this loopback proxy solves three things together:
//! 1. Upstream connections use BloodLust's active `Http` proxy/TLS/timeout settings without putting
//!    proxy credentials on the `yt-dlp` command line.
//! 2. Transferred bytes draw from the job's `veins::Share`, preserving shared global/queue/site
//!    bandwidth caps and live `VeinOrder::Limit` updates.
//! 3. Secret and custom request headers are injected only on same-host HTTP requests and never
//!    forwarded to third-party hosts or across cross-host redirects (CWE-201).

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{SystemTime, UNIX_EPOCH};

use bloodlust_link::protocol::{Header, Request, TroubleKind};
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose,
};
use rustls::ServerConfig;
use rustls::pki_types::PrivateKeyDer;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::sleep_until;
use tokio_rustls::TlsAcceptor;

use crate::http::{Address, Dialled, Http, basic, is_harmless, is_secret, provider};
use crate::lock;
use crate::trouble::{Result, trouble};
use crate::veins::Share;

const MAX_HEAD: usize = 64 * 1024;
const COPY_BUF: usize = 16 * 1024;
const HOP_BY_HOP: [&str; 9] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

static COUNTER: AtomicU64 = AtomicU64::new(1);

/// Running loopback proxy bound to `127.0.0.1` for a single `yt-dlp` invocation.
pub(super) struct MediaProxy {
    addr: SocketAddr,
    token: String,
    ca_pem: String,
    shutdown: watch::Sender<bool>,
    task: JoinHandle<()>,
}

/// Ephemeral in-memory CA for mediating `yt-dlp` HTTPS requests on loopback.
struct LocalCa {
    issuer: Issuer<'static, KeyPair>,
    cache: StdMutex<HashMap<String, Arc<ServerConfig>>>,
}

impl LocalCa {
    fn generate() -> Result<(Self, String)> {
        let mut params = CertificateParams::new(Vec::new())
            .map_err(|err| trouble(TroubleKind::Unable, format!("cannot build local CA: {err}")))?;
        let mut ca_dn = DistinguishedName::new();
        ca_dn.push(DnType::CommonName, "BloodLust Local Media CA");
        params.distinguished_name = ca_dn;
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let key = KeyPair::generate().map_err(|err| {
            trouble(
                TroubleKind::Unable,
                format!("cannot generate local CA key: {err}"),
            )
        })?;
        let cert = params
            .self_signed(&key)
            .map_err(|err| trouble(TroubleKind::Unable, format!("cannot sign local CA: {err}")))?;
        let pem = cert.pem();
        let issuer = Issuer::new(params, key);
        Ok((
            Self {
                issuer,
                cache: StdMutex::new(HashMap::new()),
            },
            pem,
        ))
    }

    fn server_config(&self, host: &str) -> Result<Arc<ServerConfig>> {
        let key_host = host.to_ascii_lowercase();
        if let Some(existing) = lock(&self.cache).get(&key_host) {
            return Ok(Arc::clone(existing));
        }
        let leaf_key = KeyPair::generate().map_err(|err| {
            trouble(
                TroubleKind::Unable,
                format!("cannot generate leaf key: {err}"),
            )
        })?;
        let mut leaf_params = CertificateParams::new(vec![host.to_owned()]).map_err(|err| {
            trouble(
                TroubleKind::Unable,
                format!("cannot build leaf cert: {err}"),
            )
        })?;
        let mut leaf_dn = DistinguishedName::new();
        leaf_dn.push(DnType::CommonName, host);
        leaf_params.distinguished_name = leaf_dn;
        leaf_params.is_ca = IsCa::ExplicitNoCa;
        leaf_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let leaf = leaf_params
            .signed_by(&leaf_key, &self.issuer)
            .map_err(|err| trouble(TroubleKind::Unable, format!("cannot sign leaf cert: {err}")))?;
        let der_key = PrivateKeyDer::Pkcs8(leaf_key.serialize_der().into());
        let mut config = ServerConfig::builder_with_provider(Arc::new(provider()))
            .with_safe_default_protocol_versions()
            .map_err(|err| {
                trouble(
                    TroubleKind::Unable,
                    format!("cannot build TLS config: {err}"),
                )
            })?
            .with_no_client_auth()
            .with_single_cert(vec![leaf.der().clone()], der_key)
            .map_err(|err| {
                trouble(
                    TroubleKind::Unable,
                    format!("cannot configure leaf cert: {err}"),
                )
            })?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let config = Arc::new(config);
        lock(&self.cache).insert(key_host, Arc::clone(&config));
        Ok(config)
    }
}

struct Context {
    http: Arc<Http>,
    request: Request,
    origin: Option<Address>,
    share: Option<Share>,
    expected_auth: String,
    ca: LocalCa,
}

impl MediaProxy {
    pub(super) fn start(
        runtime: &Handle,
        http: Arc<Http>,
        request: Request,
        share: Option<Share>,
    ) -> Result<Self> {
        let token = make_token();
        let expected_auth = basic(&("bl".to_owned(), token.clone()));
        let origin = Address::parse(&request.url).ok();
        let (ca, ca_pem) = LocalCa::generate()?;

        let std_listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|err| {
            trouble(
                TroubleKind::Unable,
                format!("cannot start local media proxy: {err}"),
            )
        })?;
        std_listener.set_nonblocking(true).map_err(|err| {
            trouble(
                TroubleKind::Unable,
                format!("cannot configure local media proxy: {err}"),
            )
        })?;
        let addr = std_listener.local_addr().map_err(|err| {
            trouble(
                TroubleKind::Unable,
                format!("cannot inspect local media proxy address: {err}"),
            )
        })?;

        let _guard = runtime.enter();
        let listener = TcpListener::from_std(std_listener).map_err(|err| {
            trouble(
                TroubleKind::Unable,
                format!("cannot register local media proxy: {err}"),
            )
        })?;

        let ctx = Arc::new(Context {
            http,
            request,
            origin,
            share,
            expected_auth,
            ca,
        });
        let (tx, mut rx) = watch::channel(false);
        let task = runtime.spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    _ = rx.changed() => break,
                    Some(_) = connections.join_next(), if !connections.is_empty() => {}
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break };
                        let ctx = Arc::clone(&ctx);
                        let stop = rx.clone();
                        connections.spawn(async move {
                            let _ = Box::pin(handle_client(stream, ctx, stop)).await;
                        });
                    }
                }
            }
            connections.abort_all();
            while connections.join_next().await.is_some() {}
        });

        Ok(Self {
            addr,
            token,
            ca_pem,
            shutdown: tx,
            task,
        })
    }

    /// Loopback proxy URL containing the per-job random token (written only to a private config).
    pub(super) fn url(&self) -> String {
        format!("http://bl:{}@{}", self.token, self.addr)
    }

    /// Public PEM certificate of the per-job loopback CA.
    pub(super) fn ca_pem(&self) -> &str {
        &self.ca_pem
    }
}

impl Drop for MediaProxy {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
        self.task.abort();
    }
}

fn make_token() -> String {
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let pid = std::process::id();
    let a = RandomState::new().hash_one((seq, nanos, pid, 1_u8));
    let b = RandomState::new().hash_one((nanos, pid, seq, 2_u8));
    format!("{a:016x}{b:016x}")
}

fn is_home(origin: Option<&Address>, target: &Address) -> bool {
    let Some(first) = origin else {
        return false;
    };
    first.host() == target.host()
        && first.port() == target.port()
        && (target.https() || !first.https())
}

async fn handle_client(
    mut client: TcpStream,
    ctx: Arc<Context>,
    mut stop: watch::Receiver<bool>,
) -> std::io::Result<()> {
    if *stop.borrow() {
        return Ok(());
    }
    let _ = client.set_nodelay(true);
    let (head_bytes, leftover) = tokio::select! {
        _ = stop.changed() => return Ok(()),
        res = read_head(&mut client) => res?,
    };
    if head_bytes.is_empty() {
        return Ok(());
    }

    let mut headers_buf = [httparse::EMPTY_HEADER; 64];
    let mut parsed = httparse::Request::new(&mut headers_buf);
    let Ok(httparse::Status::Complete(_)) = parsed.parse(&head_bytes) else {
        let _ = client
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };

    let Some(method) = parsed.method else {
        return Ok(());
    };
    let Some(path) = parsed.path else {
        return Ok(());
    };

    let mut auth_ok = false;
    let mut content_length: u64 = 0;
    let mut incoming: Vec<(String, String)> = Vec::new();
    for h in parsed.headers {
        let value = String::from_utf8_lossy(h.value).trim().to_owned();
        if h.name.eq_ignore_ascii_case("proxy-authorization") {
            if value == ctx.expected_auth {
                auth_ok = true;
            }
            continue;
        }
        if h.name.eq_ignore_ascii_case("content-length")
            && let Ok(len) = value.parse::<u64>()
        {
            content_length = len;
        }
        incoming.push((h.name.to_owned(), value));
    }

    if !auth_ok {
        let _ = client
            .write_all(
                b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"BloodLust\"\r\nConnection: close\r\n\r\n",
            )
            .await;
        return Ok(());
    }

    if method.eq_ignore_ascii_case("CONNECT") {
        let target_url = format!("https://{path}/");
        let Ok(connect_addr) = Address::parse(&target_url) else {
            let _ = client
                .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
                .await;
            return Ok(());
        };
        let Ok(server_cfg) = ctx.ca.server_config(connect_addr.host()) else {
            let _ = client
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                .await;
            return Ok(());
        };
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
        client.flush().await?;

        let acceptor = TlsAcceptor::from(server_cfg);
        let tls_stream = tokio::select! {
            _ = stop.changed() => return Ok(()),
            res = acceptor.accept(client) => res?,
        };
        return handle_https_tunnel(tls_stream, &connect_addr, &ctx, stop).await;
    }

    let Ok(addr) = Address::parse(path) else {
        let _ = client
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };
    let Ok(Dialled {
        wire: mut upstream,
        proxy,
    }) = ctx.http.dial_plain(&addr).await
    else {
        let _ = client
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };

    let home = is_home(ctx.origin.as_ref(), &addr);
    let out_head = build_http_head(
        method,
        &addr,
        proxy.as_deref(),
        &incoming,
        &ctx.request,
        home,
    );
    upstream.write_all(out_head.as_bytes()).await?;
    if !leftover.is_empty() {
        upstream.write_all(&leftover).await?;
    }
    let remaining_body = content_length.saturating_sub(leftover.len() as u64);
    if remaining_body > 0 {
        let mut limited = (&mut client).take(remaining_body);
        let _ = tokio::io::copy(&mut limited, &mut upstream).await;
    }
    upstream.flush().await?;

    let mut share = ctx.share.clone();
    tokio::select! {
        _ = stop.changed() => {}
        _ = copy_throttled(&mut upstream, &mut client, share.as_mut()) => {
            let _ = client.shutdown().await;
        }
    }
    Ok(())
}

async fn handle_https_tunnel<S>(
    mut client: S,
    connect_addr: &Address,
    ctx: &Context,
    mut stop: watch::Receiver<bool>,
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (head_bytes, leftover) = tokio::select! {
        _ = stop.changed() => return Ok(()),
        res = read_head(&mut client) => res?,
    };
    if head_bytes.is_empty() {
        return Ok(());
    }

    let mut headers_buf = [httparse::EMPTY_HEADER; 64];
    let mut parsed = httparse::Request::new(&mut headers_buf);
    let Ok(httparse::Status::Complete(_)) = parsed.parse(&head_bytes) else {
        let _ = client
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };
    let Some(method) = parsed.method else {
        return Ok(());
    };
    let Some(target) = parsed.path else {
        return Ok(());
    };

    let mut content_length: u64 = 0;
    let mut incoming: Vec<(String, String)> = Vec::new();
    for h in parsed.headers {
        let value = String::from_utf8_lossy(h.value).trim().to_owned();
        if h.name.eq_ignore_ascii_case("content-length")
            && let Ok(len) = value.parse::<u64>()
        {
            content_length = len;
        }
        incoming.push((h.name.to_owned(), value));
    }

    let full_url = if target.starts_with("https://") || target.starts_with("http://") {
        target.to_owned()
    } else if target.starts_with('/') {
        format!("https://{}{target}", connect_addr.authority())
    } else {
        format!("https://{}/{target}", connect_addr.authority())
    };
    let Ok(addr) = Address::parse(&full_url) else {
        let _ = client
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };

    let Ok(Dialled {
        wire: mut upstream,
        proxy,
    }) = ctx.http.dial_plain(&addr).await
    else {
        let _ = client
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };

    let home = is_home(ctx.origin.as_ref(), &addr);
    let out_head = build_http_head(
        method,
        &addr,
        proxy.as_deref(),
        &incoming,
        &ctx.request,
        home,
    );
    upstream.write_all(out_head.as_bytes()).await?;
    if !leftover.is_empty() {
        upstream.write_all(&leftover).await?;
    }
    let remaining_body = content_length.saturating_sub(leftover.len() as u64);
    if remaining_body > 0 {
        let mut limited = (&mut client).take(remaining_body);
        let _ = tokio::io::copy(&mut limited, &mut upstream).await;
    }
    upstream.flush().await?;

    let mut share = ctx.share.clone();
    tokio::select! {
        _ = stop.changed() => {}
        _ = copy_throttled(&mut upstream, &mut client, share.as_mut()) => {
            let _ = client.shutdown().await;
        }
    }
    Ok(())
}

/// Reduces a referrer URL for `dest` using the same rules as `http/mod.rs`:
/// same origin keeps path+query, cross-origin keeps only scheme+authority+`/`,
/// and HTTPS referrers are suppressed on plain-HTTP destinations.
fn reduce_referer(raw: &str, dest: &Address) -> Option<String> {
    let page = Address::parse(raw).ok()?;
    if !dest.https() && page.https() {
        return None;
    }
    let scheme = if page.https() { "https" } else { "http" };
    let path = if page.origin() == dest.origin() {
        page.target()
    } else {
        "/".to_owned()
    };
    let referer = format!("{scheme}://{}{path}", page.authority());
    valid_header("Referer", &referer).then_some(referer)
}

fn build_http_head(
    method: &str,
    addr: &Address,
    proxy_login: Option<&str>,
    incoming: &[(String, String)],
    request: &Request,
    home: bool,
) -> String {
    let mut head = String::with_capacity(512);
    if let Some(login) = proxy_login {
        let whole = addr.as_str().split('#').next().unwrap_or_default();
        head.push_str(method);
        head.push(' ');
        head.push_str(whole);
        head.push_str(" HTTP/1.1\r\n");
        if !login.is_empty() {
            head.push_str("Proxy-Authorization: ");
            head.push_str(login);
            head.push_str("\r\n");
        }
    } else {
        head.push_str(method);
        head.push(' ');
        head.push_str(&addr.target());
        head.push_str(" HTTP/1.1\r\n");
    }

    let mut has_host = false;
    let mut incoming_referer: Option<&str> = None;
    let mut forwarded_names: Vec<String> = Vec::new();
    for (name, value) in incoming {
        if HOP_BY_HOP.iter().any(|hop| name.eq_ignore_ascii_case(hop)) {
            continue;
        }
        if name.eq_ignore_ascii_case("referer") {
            incoming_referer = Some(value.as_str());
            continue;
        }
        if !home && is_secret(name) {
            continue;
        }
        if name.eq_ignore_ascii_case("host") {
            has_host = true;
        }
        if valid_header(name, value) {
            head.push_str(name);
            head.push_str(": ");
            head.push_str(value);
            head.push_str("\r\n");
            forwarded_names.push(name.to_ascii_lowercase());
        }
    }

    if !has_host {
        head.push_str("Host: ");
        head.push_str(&addr.authority());
        head.push_str("\r\n");
    }

    let referer_source = (!request.referrer.is_empty())
        .then_some(request.referrer.as_str())
        .or(incoming_referer);
    if let Some(raw_ref) = referer_source
        && let Some(reduced) = reduce_referer(raw_ref, addr)
    {
        head.push_str("Referer: ");
        head.push_str(&reduced);
        head.push_str("\r\n");
        forwarded_names.push("referer".to_owned());
    }

    if home {
        let has_login = !request.user.is_empty();
        if has_login && !forwarded_names.iter().any(|n| n == "authorization") {
            let auth = basic(&(request.user.clone(), request.password.clone()));
            head.push_str("Authorization: ");
            head.push_str(&auth);
            head.push_str("\r\n");
            forwarded_names.push("authorization".to_owned());
        }
        for Header { name, value } in &request.headers {
            let lower = name.to_ascii_lowercase();
            if HOP_BY_HOP.iter().any(|hop| lower == *hop)
                || matches!(
                    lower.as_str(),
                    "host"
                        | "range"
                        | "if-range"
                        | "content-length"
                        | "accept-encoding"
                        | "expect"
                        | "user-agent"
                        | "referer"
                )
                || (has_login && lower == "authorization")
                || forwarded_names.iter().any(|n| n == &lower)
            {
                continue;
            }
            if !is_harmless(name) && valid_header(name, value) {
                head.push_str(name);
                head.push_str(": ");
                head.push_str(value);
                head.push_str("\r\n");
                forwarded_names.push(lower);
            }
        }
    }

    head.push_str("Connection: close\r\n\r\n");
    head
}

fn valid_header(name: &str, value: &str) -> bool {
    !value.is_empty()
        && !value.contains(['\r', '\n', '\0'])
        && !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.!#$%&'*+^`|~".contains(&byte))
}

async fn read_head<S: AsyncRead + Unpin>(stream: &mut S) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 2048];
    loop {
        if let Some(pos) = find_header_end(&buf) {
            let leftover = buf.split_off(pos);
            return Ok((buf, leftover));
        }
        if buf.len() >= MAX_HEAD {
            return Ok((Vec::new(), Vec::new()));
        }
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Ok((Vec::new(), Vec::new()));
        }
        if let Some(slice) = chunk.get(..n) {
            buf.extend_from_slice(slice);
        }
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

async fn copy_throttled<R, W>(
    reader: &mut R,
    writer: &mut W,
    mut share: Option<&mut Share>,
) -> std::io::Result<u64>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut total: u64 = 0;
    let mut buf = vec![0_u8; COPY_BUF];
    let mut granted: usize = 0;

    loop {
        let mut cap = buf.len();
        if let Some(share_ref) = share.as_deref_mut()
            && share_ref.is_limited()
        {
            while granted == 0 {
                if !share_ref.is_limited() {
                    break;
                }
                let (at, bytes) = share_ref.take();
                tokio::select! {
                    () = sleep_until(at) => {
                        granted = bytes;
                    }
                    () = share_ref.changed() => {}
                }
            }
            if granted > 0 {
                cap = cap.min(granted);
            }
        } else {
            granted = 0;
        }

        let Some(target) = buf.get_mut(..cap) else {
            break;
        };
        let n = reader.read(target).await?;
        if n == 0 {
            break;
        }
        granted = granted.saturating_sub(n);
        if let Some(slice) = buf.get(..n) {
            writer.write_all(slice).await?;
        }
        total = total.saturating_add(n as u64);
    }
    writer.flush().await?;
    Ok(total)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use bloodlust_link::protocol::{Network, Proxy, ProxyMode};

    use super::*;

    async fn start_recording_server(
        body: &'static str,
        status_line: &'static str,
        extra_header: Option<String>,
    ) -> std::io::Result<(SocketAddr, Arc<Mutex<Vec<String>>>, JoinHandle<()>)> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_bg = Arc::clone(&seen);
        let task = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let seen_bg = Arc::clone(&seen_bg);
                let extra_header = extra_header.clone();
                tokio::spawn(async move {
                    let Ok((head, _)) = read_head(&mut sock).await else {
                        return;
                    };
                    let text = String::from_utf8_lossy(&head).into_owned();
                    if let Ok(mut guard) = seen_bg.lock() {
                        guard.push(text);
                    }
                    let mut resp = format!(
                        "{status_line}\r\nContent-Length: {}\r\nConnection: close\r\n",
                        body.len()
                    );
                    if let Some(h) = extra_header {
                        resp.push_str(&h);
                        resp.push_str("\r\n");
                    }
                    resp.push_str("\r\n");
                    resp.push_str(body);
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        Ok((addr, seen, task))
    }

    async fn proxy_get(proxy_url: &str, target_url: &str) -> std::io::Result<String> {
        let parsed = Address::parse(proxy_url).map_err(|e| std::io::Error::other(e.detail))?;
        let mut stream = TcpStream::connect((parsed.host(), parsed.port())).await?;
        let auth = parsed.login().map_or_default(|login| basic(&login));
        let req = format!(
            "GET {target_url} HTTP/1.1\r\nHost: example\r\nProxy-Authorization: {auth}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await?;
        stream.flush().await?;
        let mut out = Vec::new();
        stream.read_to_end(&mut out).await?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    #[tokio::test]
    async fn authorization_stays_on_owning_host_across_media_and_redirect() -> std::io::Result<()> {
        let (host_b_addr, seen_b, task_b) =
            start_recording_server("MEDIA_BYTES", "HTTP/1.1 200 OK", None).await?;
        let media_url = format!("http://localhost:{}/video.mp4", host_b_addr.port());

        let (host_a_addr, seen_a, task_a) =
            start_recording_server("<html>page</html>", "HTTP/1.1 200 OK", None).await?;
        let (redir_addr, seen_redir, task_redir) = start_recording_server(
            "",
            "HTTP/1.1 302 Found",
            Some(format!("Location: {media_url}")),
        )
        .await?;

        let http = Arc::new(Http::new(Network {
            user_agent: String::new(),
            proxy: Proxy {
                mode: ProxyMode::None,
                ..Proxy::default()
            },
            patience: 10,
            trust_all: false,
        }));

        // Case 1: Page on host A references media on host B.
        let page_url = format!("http://127.0.0.1:{}/watch", host_a_addr.port());
        let request = Request {
            url: page_url.clone(),
            headers: vec![Header {
                name: "Authorization".to_owned(),
                value: "Bearer dummy-secret-token".to_owned(),
            }],
            user_agent: String::new(),
            referrer: String::new(),
            user: String::new(),
            password: String::new(),
            same_as: String::new(),
        };
        let proxy = MediaProxy::start(&Handle::current(), Arc::clone(&http), request, None)
            .map_err(|e| std::io::Error::other(e.detail))?;

        let resp_a = proxy_get(&proxy.url(), &page_url).await?;
        assert!(resp_a.contains("<html>page</html>"));
        let resp_b = proxy_get(&proxy.url(), &media_url).await?;
        assert!(resp_b.contains("MEDIA_BYTES"));

        // Case 2: Redirect from host A' to host B.
        let redir_url = format!("http://127.0.0.1:{}/go", redir_addr.port());
        let redir_req = Request {
            url: redir_url.clone(),
            headers: vec![Header {
                name: "Authorization".to_owned(),
                value: "Bearer redirect-secret-token".to_owned(),
            }],
            user_agent: String::new(),
            referrer: String::new(),
            user: String::new(),
            password: String::new(),
            same_as: String::new(),
        };
        let redir_proxy = MediaProxy::start(&Handle::current(), http, redir_req, None)
            .map_err(|e| std::io::Error::other(e.detail))?;

        let resp_redir = proxy_get(&redir_proxy.url(), &redir_url).await?;
        assert!(resp_redir.contains("302 Found"));
        let resp_after = proxy_get(&redir_proxy.url(), &media_url).await?;
        assert!(resp_after.contains("MEDIA_BYTES"));

        if let Ok(guard) = seen_a.lock() {
            assert!(
                guard
                    .iter()
                    .any(|h| h.contains("Authorization: Bearer dummy-secret-token"))
            );
        }
        if let Ok(guard) = seen_redir.lock() {
            assert!(
                guard
                    .iter()
                    .any(|h| h.contains("Authorization: Bearer redirect-secret-token"))
            );
        }
        if let Ok(guard) = seen_b.lock() {
            assert_eq!(guard.len(), 2);
            for req_head in guard.iter() {
                assert!(!req_head.to_ascii_lowercase().contains("authorization:"));
                assert!(!req_head.contains("dummy-secret-token"));
                assert!(!req_head.contains("redirect-secret-token"));
            }
        }

        task_a.abort();
        task_b.abort();
        task_redir.abort();
        Ok(())
    }

    #[test]
    fn referer_policy_reduces_cross_origin_and_suppresses_https_to_http() {
        let https_same = Address::parse("https://example.com/video").ok();
        let https_other = Address::parse("https://cdn.example.com/seg.ts").ok();
        let http_other = Address::parse("http://cdn.example.com/seg.ts").ok();
        let http_same = Address::parse("http://example.com/video").ok();

        let ref_https = "https://example.com/private/page?token=abc";
        let ref_http = "http://example.com/private/page?token=abc";

        assert_eq!(
            https_same
                .as_ref()
                .and_then(|d| reduce_referer(ref_https, d)),
            Some("https://example.com/private/page?token=abc".to_owned())
        );
        assert_eq!(
            https_other
                .as_ref()
                .and_then(|d| reduce_referer(ref_https, d)),
            Some("https://example.com/".to_owned())
        );
        assert_eq!(
            http_other
                .as_ref()
                .and_then(|d| reduce_referer(ref_https, d)),
            None
        );
        assert_eq!(
            http_same.as_ref().and_then(|d| reduce_referer(ref_http, d)),
            Some("http://example.com/private/page?token=abc".to_owned())
        );
    }

    #[test]
    fn https_home_injects_auth_and_cookies_only_on_exact_host() {
        let origin = Address::parse("https://example.com/watch?v=1").ok();
        let exact = Address::parse("https://example.com/api/stream").ok();
        let subdomain = Address::parse("https://cdn.example.com/chunk.ts").ok();
        let downgrade = Address::parse("http://example.com/watch?v=1").ok();

        let request = Request {
            url: "https://example.com/watch?v=1".to_owned(),
            headers: vec![
                Header {
                    name: "Authorization".to_owned(),
                    value: "Bearer top-secret".to_owned(),
                },
                Header {
                    name: "Cookie".to_owned(),
                    value: "sid=exact-only".to_owned(),
                },
            ],
            user_agent: String::new(),
            referrer: "https://example.com/watch?v=1&secret=42".to_owned(),
            user: String::new(),
            password: String::new(),
            same_as: String::new(),
        };

        if let Some(addr) = exact.as_ref() {
            let head = build_http_head(
                "GET",
                addr,
                None,
                &[],
                &request,
                is_home(origin.as_ref(), addr),
            );
            assert!(head.contains("Authorization: Bearer top-secret"));
            assert!(head.contains("Cookie: sid=exact-only"));
            assert!(head.contains("Referer: https://example.com/watch?v=1&secret=42"));
        }
        if let Some(addr) = subdomain.as_ref() {
            let head = build_http_head(
                "GET",
                addr,
                None,
                &[],
                &request,
                is_home(origin.as_ref(), addr),
            );
            assert!(!head.contains("top-secret"));
            assert!(!head.contains("exact-only"));
            assert!(head.contains("Referer: https://example.com/\r\n"));
        }
        if let Some(addr) = downgrade.as_ref() {
            let head = build_http_head(
                "GET",
                addr,
                None,
                &[],
                &request,
                is_home(origin.as_ref(), addr),
            );
            assert!(!head.contains("top-secret"));
            assert!(!head.contains("exact-only"));
            assert!(!head.to_ascii_lowercase().contains("referer:"));
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires yt-dlp in PATH and exercises live CONNECT + ephemeral CA mediation"]
    async fn media_proxy_mediates_ytdlp_https_probe() -> std::io::Result<()> {
        use std::fs;
        use std::process::Command;

        // 1. Self-signed upstream cert valid for both localhost and 127.0.0.1.
        let mut ca_params = CertificateParams::new(Vec::new()).map_err(std::io::Error::other)?;
        let mut ca_dn = DistinguishedName::new();
        ca_dn.push(DnType::CommonName, "BloodLust Test Upstream CA");
        ca_params.distinguished_name = ca_dn;
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let ca_key = KeyPair::generate().map_err(std::io::Error::other)?;
        let issuer = Issuer::new(ca_params, ca_key);

        let leaf_key = KeyPair::generate().map_err(std::io::Error::other)?;
        let mut leaf_params =
            CertificateParams::new(vec!["localhost".to_owned(), "127.0.0.1".to_owned()])
                .map_err(std::io::Error::other)?;
        let mut leaf_dn = DistinguishedName::new();
        leaf_dn.push(DnType::CommonName, "localhost");
        leaf_params.distinguished_name = leaf_dn;
        leaf_params.is_ca = IsCa::ExplicitNoCa;
        leaf_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let leaf = leaf_params
            .signed_by(&leaf_key, &issuer)
            .map_err(std::io::Error::other)?;

        let mut srv_cfg = ServerConfig::builder_with_provider(Arc::new(provider()))
            .with_safe_default_protocol_versions()
            .map_err(std::io::Error::other)?
            .with_no_client_auth()
            .with_single_cert(
                vec![leaf.der().clone()],
                PrivateKeyDer::Pkcs8(leaf_key.serialize_der().into()),
            )
            .map_err(std::io::Error::other)?;
        srv_cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        let acceptor = TlsAcceptor::from(Arc::new(srv_cfg));

        // 2. Local HTTPS server: /start (on localhost) redirects cross-origin to 127.0.0.1/master.m3u8.
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let captured: Arc<StdMutex<Vec<String>>> = Arc::new(StdMutex::new(Vec::new()));
        let captured_bg = Arc::clone(&captured);
        let srv_task = tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                let captured_bg = Arc::clone(&captured_bg);
                tokio::spawn(async move {
                    let Ok(mut tls) = acceptor.accept(sock).await else {
                        return;
                    };
                    let Ok((head, _)) = read_head(&mut tls).await else {
                        return;
                    };
                    if head.is_empty() {
                        return;
                    }
                    let head_text = String::from_utf8_lossy(&head).into_owned();
                    let first_line = head_text.lines().next().unwrap_or_default().to_owned();
                    lock(&captured_bg).push(head_text);

                    let resp = if first_line.starts_with("GET /start") {
                        format!(
                            "HTTP/1.1 302 Found\r\nLocation: https://127.0.0.1:{port}/master.m3u8\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                    } else {
                        let body = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\nseg0.ts\n#EXT-X-ENDLIST\n";
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    };
                    let _ = tls.write_all(resp.as_bytes()).await;
                    let _ = tls.shutdown().await;
                });
            }
        });

        // 3. Start MediaProxy with secrets and a sensitive query-bearing Referer for localhost.
        let start_url = format!("https://localhost:{port}/start?secret=1");
        let http = Arc::new(Http::new(Network {
            user_agent: String::new(),
            proxy: Proxy {
                mode: ProxyMode::None,
                ..Proxy::default()
            },
            patience: 10,
            trust_all: true,
        }));
        let request = Request {
            url: start_url.clone(),
            headers: vec![
                Header {
                    name: "Authorization".to_owned(),
                    value: "Bearer smoke-token".to_owned(),
                },
                Header {
                    name: "Cookie".to_owned(),
                    value: "sid=smoke-cookie".to_owned(),
                },
            ],
            user_agent: String::new(),
            referrer: start_url.clone(),
            user: String::new(),
            password: String::new(),
            same_as: String::new(),
        };
        let proxy = MediaProxy::start(&Handle::current(), http, request, None)
            .map_err(|e| std::io::Error::other(e.detail))?;

        let ca_path =
            std::env::temp_dir().join(format!("bloodlust-smoke-ca-{}.pem", std::process::id()));
        fs::write(&ca_path, proxy.ca_pem())?;

        let proxy_url = proxy.url();
        let ca_path_bg = ca_path.clone();
        let url_bg = start_url.clone();
        let out = tokio::task::spawn_blocking(move || {
            Command::new("yt-dlp")
                .env("SSL_CERT_FILE", &ca_path_bg)
                .env("REQUESTS_CA_BUNDLE", &ca_path_bg)
                .env("CURL_CA_BUNDLE", &ca_path_bg)
                .args([
                    "--ignore-config",
                    "--compat-options",
                    "no-certifi",
                    "--proxy",
                    &proxy_url,
                    "--dump-single-json",
                    "--no-warnings",
                    &url_bg,
                ])
                .output()
        })
        .await
        .map_err(std::io::Error::other)??;

        let _ = fs::remove_file(&ca_path);
        srv_task.abort();

        assert!(
            out.status.success(),
            "yt-dlp failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        let seen = lock(&captured).clone();
        let home_req = seen
            .iter()
            .find(|h| h.starts_with("GET /start"))
            .expect("origin localhost request was never received");
        assert!(home_req.contains("Authorization: Bearer smoke-token"));
        assert!(home_req.contains("Cookie: sid=smoke-cookie"));
        assert!(home_req.contains(&format!("Referer: {start_url}\r\n")));

        let cross_req = seen
            .iter()
            .find(|h| h.starts_with("GET /master.m3u8"))
            .expect("redirected 127.0.0.1 request was never received");
        assert!(!cross_req.contains("smoke-token"));
        assert!(!cross_req.contains("smoke-cookie"));
        assert!(cross_req.contains(&format!("Referer: https://localhost:{port}/\r\n")));
        Ok(())
    }
}
