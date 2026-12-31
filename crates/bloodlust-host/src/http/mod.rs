//! HTTP/1.1, as a program that fetches files in parts needs it: one connection for each part, no
//! copy between the socket and the buffer of the caller, and every answer checked against the
//! question by whoever asked.

mod address;
mod body;
mod dial;
mod ftp;
mod head;
mod pool;
mod proxy;
mod trust;
mod wire;

use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bloodlust_link::protocol::{Answer, Header, Network, Request, TroubleKind};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

pub(crate) use self::address::Address;
pub(crate) use self::body::Body;
pub(crate) use self::dial::{Dialled, basic};
use self::head::Head;
pub(crate) use self::head::{Packing, Span};
use self::pool::{Pool, Pooled};
use self::proxy::Proxies;
use self::trust::Trust;
pub(crate) use self::trust::provider;
use crate::lock;
use crate::trouble::{Result, network, trouble, unwanted};

const MAX_REDIRECTS: u32 = 10;
const MAX_HEAD: usize = 64 * 1024;

/// What the connection itself needs is not for others to set.
const OURS: [&str; 12] = [
    "host",
    "range",
    "if-range",
    "connection",
    "keep-alive",
    "content-length",
    "transfer-encoding",
    "accept-encoding",
    "te",
    "trailer",
    "upgrade",
    "expect",
];

/// Everything that is different when the settings change. Connections go with it.
pub(crate) struct Net {
    network: Network,
    proxies: Proxies,
    trust: Trust,
    pool: Arc<Pool>,
}

pub(crate) struct Http {
    net: Mutex<Arc<Net>>,
}

/// Which bytes to ask for: from the first to the one after the last, or to the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    All,
    From(u64, Option<u64>),
}

/// A question under way. It is on the heap, because the threads here have small stacks.
pub(crate) type Asking<'a> = Pin<Box<dyn Future<Output = Result<Reply>> + Send + 'a>>;

pub(crate) struct Reply {
    pub(crate) answer: Answer,
    /// What came, when it is a part.
    pub(crate) span: Option<Span>,
    pub(crate) packing: Packing,
    pub(crate) body: Body,
}

impl Reply {
    /// Not when it is packed in a way that nobody asked for.
    pub(crate) fn can_be_read(&self) -> Result<()> {
        match &self.packing {
            Packing::Other(how) => {
                let why = format!("the server packs it as {how}");
                Err(trouble(TroubleKind::Unable, why))
            }
            _ => Ok(()),
        }
    }
}

impl Http {
    pub(crate) fn new(network: Network) -> Self {
        Self {
            net: Mutex::new(Arc::new(Net::new(network))),
        }
    }

    pub(crate) fn set(&self, network: Network) {
        let mut net = lock(&self.net);
        if net.network != network {
            *net = Arc::new(Net::new(network));
        }
    }

    /// How long a server may say nothing.
    pub(crate) fn patience(&self) -> Duration {
        lock(&self.net).patience()
    }

    /// Snapshot of the currently active network settings.
    pub(crate) fn network(&self) -> Network {
        lock(&self.net).network.clone()
    }

    /// Opens an upstream connection for a plain HTTP proxy request using the active proxy rules.
    pub(crate) async fn dial_plain(&self, to: &Address) -> Result<Dialled> {
        let net = Arc::clone(&lock(&self.net));
        dial::dial(to, &net.proxies, &net.trust).await
    }

    /// Asks, follows redirects, and gives back the last answer whatever its status.
    pub(crate) fn ask<'a>(&'a self, request: &'a Request, part: Part) -> Asking<'a> {
        Box::pin(self.ask_within(request, part, |_| true))
    }

    /// The same, but a redirect to a place that is not `allowed` is not followed.
    pub(crate) async fn ask_within(
        &self,
        request: &Request,
        part: Part,
        allowed: impl Fn(&Address) -> bool,
    ) -> Result<Reply> {
        let net = Arc::clone(&lock(&self.net));
        let first = Address::parse(&request.url)?;
        if first.is_ftp() {
            return ftp::ask(&net, request, part, &first).await;
        }
        let mut to = first.clone();
        for _ in 0..=MAX_REDIRECTS {
            let question = question(&net.network, request, part, &first, &to);
            let (mut head, body) = net.exchange(&to, &question).await?;
            // One that sends another number of bytes than it says does not know what it sends.
            let size = head.answer.size;
            let fits = body.length().is_none_or(|length| Some(length) == size);
            if part == Part::All && fits && head.is_all_of_it() {
                // Some servers call it a part all the same, and that says nothing about real ones.
                head.answer.status = 200;
                head.answer.ranges = false;
            }
            let moved = matches!(head.answer.status, 301 | 302 | 303 | 307 | 308);
            if !moved || head.location.is_empty() {
                return Ok(Reply {
                    answer: head.answer,
                    span: head.span,
                    packing: head.packing,
                    body,
                });
            }
            let next = to.join(&head.location)?;
            if !allowed(&next) {
                let detail = format!("{} is another site", next.as_str());
                return Err(unwanted(TroubleKind::Redirect, detail, head.answer));
            }
            if to.https()
                && !next.https()
                && next.host() == first.host()
                && has_login(request, &first)
            {
                let detail = format!("{} is not safe for a login", next.as_str());
                return Err(unwanted(TroubleKind::Redirect, detail, head.answer));
            }
            body.drain().await;
            to = next;
        }
        Err(trouble(
            TroubleKind::Redirect,
            format!("more than {MAX_REDIRECTS} redirects"),
        ))
    }
}

impl Net {
    fn new(network: Network) -> Self {
        Self {
            proxies: Proxies::new(network.proxy.clone()),
            trust: Trust::new(network.trust_all),
            network,
            pool: Arc::default(),
        }
    }

    fn patience(&self) -> Duration {
        Duration::from_secs(self.network.patience.max(1).into())
    }

    /// One question and the head of its answer, over a connection that waits or a new one.
    async fn exchange(&self, to: &Address, question: &str) -> Result<(Head, Body)> {
        while let Some(wire) = self.pool.take(to) {
            // The server may have hung up a moment ago, without having read the question.
            match self.talk(wire, to, question).await {
                Err(Failed::Unheard) => {}
                Err(Failed::Trouble(trouble)) => return Err(trouble),
                Ok(answer) => return Ok(answer),
            }
        }
        let dialled = dial::dial(to, &self.proxies, &self.trust).await?;
        let wire = Pooled::new(dialled, to, &self.pool);
        self.talk(wire, to, question)
            .await
            .map_err(|failed| match failed {
                Failed::Unheard => {
                    trouble(TroubleKind::Cut, "the server hung up without an answer")
                }
                Failed::Trouble(trouble) => trouble,
            })
    }

    async fn talk(
        &self,
        mut wire: Pooled,
        to: &Address,
        question: &str,
    ) -> std::result::Result<(Head, Body), Failed> {
        let patience = self.patience();
        let line = match wire.proxy() {
            Some(login) => {
                // Without a login that stands in it, and the fragment is ours alone.
                let whole = format!("http://{}{}", to.authority(), to.target());
                let login = if login.is_empty() {
                    String::new()
                } else {
                    format!("Proxy-Authorization: {login}\r\n")
                };
                format!("GET {whole} HTTP/1.1\r\n{login}")
            }
            None => format!("GET {} HTTP/1.1\r\n", to.target()),
        };
        let question = format!("{line}{question}\r\n");
        let silence = |_| Failed::Trouble(trouble(TroubleKind::Silence, "no answer in time"));
        let send = async {
            wire.wire().write_all(question.as_bytes()).await?;
            wire.wire().flush().await
        };
        let sent: io::Result<()> = timeout(patience, send).await.map_err(silence)?;
        sent.map_err(|_| Failed::Unheard)?;

        let mut bytes = Vec::with_capacity(4 * 1024);
        loop {
            let read = timeout(patience, wire.wire().read_buf(&mut bytes)).await;
            match read.map_err(silence)? {
                Ok(0) | Err(_) if bytes.is_empty() => return Err(Failed::Unheard),
                Ok(0) => return Err(Failed::Trouble(trouble(TroubleKind::Cut, "half an answer"))),
                Err(error) => return Err(Failed::Trouble(network(&error))),
                Ok(_) => {}
            }
            // Hints may come before the answer.
            while let Some((head, length)) = Head::parse(&bytes, to).map_err(Failed::Trouble)? {
                bytes.drain(..length);
                if head.answer.status >= 200 {
                    let body = Body::new(wire, &head, bytes);
                    return Ok((head, body));
                }
            }
            if bytes.len() > MAX_HEAD {
                let trouble = trouble(TroubleKind::Large, "an answer with too many words");
                return Err(Failed::Trouble(trouble));
            }
        }
    }
}

enum Failed {
    /// Not one byte came back.
    Unheard,
    Trouble(bloodlust_link::protocol::Trouble),
}

fn has_login(request: &Request, first: &Address) -> bool {
    !request.user.is_empty()
        || first.login().is_some()
        || request.headers.iter().any(|header| is_secret(&header.name))
}

pub(crate) fn is_secret(name: &str) -> bool {
    ["cookie", "authorization"]
        .iter()
        .any(|secret| name.eq_ignore_ascii_case(secret))
}

/// What tells nothing about the person. Any other line may be a key, whatever its name is. The core
/// has the same rule for links that belong together, and `core/fixtures/homes.jsonl` holds the two
/// together.
pub(crate) fn is_harmless(name: &str) -> bool {
    ["accept", "accept-language", "origin", "user-agent"]
        .iter()
        .any(|harmless| name.eq_ignore_ascii_case(harmless))
}

/// The lines after the first one. What came with the link is for its host alone, and stays behind
/// when a redirect leads to another one.
fn question(
    network: &Network,
    request: &Request,
    part: Part,
    first: &Address,
    to: &Address,
) -> String {
    let mut lines = format!("Host: {}\r\n", to.authority());
    let mut add = |name: &str, value: &str| {
        // A line break in a value would begin a line of its own.
        let fits = !value.is_empty() && !value.contains(['\r', '\n', '\0']);
        let named = !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.!#$%&'*+^`|~".contains(&byte));
        if fits && named {
            lines.extend([name, ": ", value, "\r\n"]);
        }
    };
    // A link that comes with the name of its browser may only work under that name.
    let own = |header: &&Header| header.name.eq_ignore_ascii_case("user-agent");
    let own = request.headers.iter().find(own).map(|header| &header.value);
    let agents = [own, Some(&request.user_agent), Some(&network.user_agent)];
    let agent = agents.into_iter().flatten().find(|agent| !agent.is_empty());
    add("User-Agent", agent.map_or("", String::as_str));
    // Secrets are for the site they were given for, and never for the open after HTTPS.
    let home = to.is_home_of(first);
    // As browsers do it: a page read over HTTPS is nothing to be told in the open, and another host
    // learns only the site.
    if let Ok(page) = Address::parse(&request.referrer)
        && (to.https() || !page.https())
    {
        let scheme = if page.https() { "https" } else { "http" };
        let same = page.origin() == to.origin();
        let path = if same { page.target() } else { "/".into() };
        add("Referer", &format!("{scheme}://{}{path}", page.authority()));
    }
    let given = if request.user.is_empty() {
        first.login()
    } else {
        Some((request.user.clone(), request.password.clone()))
    };
    // A redirect may bring a login of its own, for the place that it leads to.
    let brought = to.login().filter(|_| to.login() != first.login());
    let login = brought.or(given.filter(|_| home));
    if let Some(login) = &login {
        add("Authorization", &basic(login));
    }
    let has = |name: &str| {
        let mut headers = request.headers.iter();
        headers.any(|header| header.name.eq_ignore_ascii_case(name))
    };
    for Header { name, value } in &request.headers {
        let is = |other: &&str| name.eq_ignore_ascii_case(other);
        let taken = OURS.iter().any(is)
            || is(&"user-agent")
            || is(&"referer")
            || (login.is_some() && is(&"authorization"));
        if !taken && (home || is_harmless(name)) {
            add(name, value);
        }
    }
    if !has("accept") {
        add("Accept", "*/*");
    }
    add("Accept-Encoding", "identity");
    if let Part::From(from, until) = part {
        let last = until.map(|until| until.saturating_sub(1).to_string());
        add(
            "Range",
            &format!("bytes={from}-{}", last.unwrap_or_default()),
        );
        add("If-Range", &request.same_as);
    }
    lines
}

pub(crate) fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let letter = |bits: u32| {
        LETTERS
            .get(bits as usize & 63)
            .copied()
            .map_or('=', char::from)
    };
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let at = |index: usize| three.get(index).copied().map_or(0, u32::from);
        let bits = at(0) << 16 | at(1) << 8 | at(2);
        text.push(letter(bits >> 18));
        text.push(letter(bits >> 12));
        text.push(if three.len() > 1 {
            letter(bits >> 6)
        } else {
            '='
        });
        text.push(if three.len() > 2 { letter(bits) } else { '=' });
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(url: &str) -> Request {
        let header = |name: &str, value: &str| Header {
            name: name.into(),
            value: value.into(),
        };
        Request {
            url: url.into(),
            headers: vec![
                header("Cookie", "a=b"),
                header("X-Own", "1"),
                header("Range", "bytes=0-1"),
                header("X-Two", "1\r\nX-Three: 2"),
                header("Bad name", "1"),
            ],
            referrer: "https://page.example/#top".into(),
            user: "me".into(),
            password: "secret".into(),
            same_as: "\"tag\"".into(),
            ..Request::default()
        }
    }

    fn network() -> Network {
        Network {
            user_agent: "Agent".into(),
            proxy: bloodlust_link::protocol::Proxy::default(),
            patience: 1,
            trust_all: false,
        }
    }

    fn lines(from: &str, to: &str, part: Part) -> String {
        let parse = |text| Address::parse(text).unwrap();
        question(&network(), &request(from), part, &parse(from), &parse(to))
    }

    #[test]
    fn a_question_holds_what_the_server_may_know() {
        let own = "https://a.org/x";
        assert_eq!(
            lines(own, own, Part::From(5, Some(10))),
            "Host: a.org\r\nUser-Agent: Agent\r\nReferer: https://page.example/\r\n\
             Authorization: Basic bWU6c2VjcmV0\r\nCookie: a=b\r\nX-Own: 1\r\nAccept: */*\r\n\
             Accept-Encoding: identity\r\nRange: bytes=5-9\r\nIf-Range: \"tag\"\r\n"
        );
        assert_eq!(
            lines(own, "http://b.org:81/", Part::All),
            "Host: b.org:81\r\nUser-Agent: Agent\r\nAccept: */*\r\n\
             Accept-Encoding: identity\r\n"
        );
    }

    /// Its address may hold a token, and a redirect may lead anywhere.
    #[test]
    fn only_the_server_of_the_page_learns_its_whole_address() {
        let own = Address::parse("https://a.org/x").unwrap();
        let mut asked = request(own.as_str());
        asked.referrer = "https://me:word@a.org/list?token=1#top".into();
        for (to, right) in [
            ("https://a.org/y", Some("https://a.org/list?token=1")),
            ("https://a.org:81/y", Some("https://a.org/")),
            ("https://b.org/", Some("https://a.org/")),
            ("http://a.org/", None),
        ] {
            let to = Address::parse(to).unwrap();
            let lines = question(&network(), &asked, Part::All, &own, &to);
            let told = lines
                .lines()
                .find_map(|line| line.strip_prefix("Referer: "));
            assert_eq!(told, right, "{}", to.as_str());
        }
    }

    /// A line of the file that the core's tests read as well.
    #[derive(serde::Deserialize)]
    struct Case {
        /// The address that the header came with.
        given: String,
        to: String,
        header: String,
        goes: bool,
    }

    #[test]
    fn core_and_host_agree_on_what_leaves_home() {
        let cases = include_str!("../../../../core/fixtures/homes.jsonl");
        for line in cases.lines() {
            let case: Case = serde_json::from_str(line).unwrap();
            let [given, to] = [&case.given, &case.to].map(|text| Address::parse(text).unwrap());
            let asked = Request {
                url: case.given,
                headers: vec![Header {
                    name: case.header.clone(),
                    value: "its own".into(),
                }],
                ..Request::default()
            };
            let lines = question(&network(), &asked, Part::All, &given, &to).to_ascii_lowercase();
            let wanted = format!("{}: its own\r\n", case.header.to_ascii_lowercase());
            assert_eq!(lines.contains(&wanted), case.goes, "{line}");
        }
    }

    #[test]
    fn the_name_of_the_browser_that_a_link_came_from_wins() {
        let own = "https://a.org/x";
        let to = Address::parse(own).unwrap();
        let mut asked = request(own);
        asked.user_agent = "Site".into();
        for (name, right) in [("", "Site"), ("Browser", "Browser")] {
            asked.headers.push(Header {
                name: "user-agent".into(),
                value: name.into(),
            });
            let lines = question(&network(), &asked, Part::All, &to, &to);
            let agents: Vec<_> = lines
                .lines()
                .filter(|line| line.contains("gent: "))
                .collect();
            assert_eq!(agents, [format!("User-Agent: {right}")]);
            asked.headers.pop();
        }
    }

    #[test]
    fn base64_is_what_everybody_writes() {
        for (bytes, text) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
        ] {
            assert_eq!(base64(bytes.as_bytes()), text);
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xbf]), "+/+/");
    }
}
