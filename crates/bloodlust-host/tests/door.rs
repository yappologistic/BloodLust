//! The door as others find it: our own client, and whatever else knocks.
#![expect(clippy::unwrap_used, reason = "a test stops where it is")]

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use bloodlust_host::door::{Claim, Client, Door, Knock, claim, fresh_key};
use bloodlust_link::protocol::{Download, Header, Link, Offer, Quality, Status, Via};

const KEY: &str = "0123456789abcdef";

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("bloodlust-door-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A door that tells what it hears, and answers with two downloads, one of them with secrets.
fn door(folder: &Folder) -> (Door, Receiver<Knock>) {
    let (heard, hears) = channel();
    let hear = move |knock| match knock {
        Knock::Downloads(answer) => answer.send(vec![
            Download {
                status: Status::Finished,
                name: "old.iso".into(),
                ..Download::default()
            },
            Download {
                name: "crypt.iso".into(),
                user: "carmilla".into(),
                headers: vec![Header {
                    name: "Cookie".into(),
                    value: "secret".into(),
                }],
                ..Download::default()
            },
        ]),
        Knock::Queues(answer) => answer.send(vec!["Night".into(), "Coven 13".into()]),
        other => heard.send(other).unwrap(),
    };
    (Door::open(&folder.0, hear).unwrap(), hears)
}

/// Opens the way for browsers at a port that is free now.
fn browser(door: &Door) -> u16 {
    loop {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        if door.browser(Some((port, KEY))).is_ok() {
            return port;
        }
    }
}

/// Status and everything after it.
fn say(port: u16, text: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream.write_all(text.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let (line, rest) = answer.split_once("\r\n").unwrap();
    (
        line.split(' ').nth(1).unwrap().parse().unwrap(),
        rest.to_owned(),
    )
}

fn call(port: u16, line: &str, headers: &str, body: &str) -> (u16, String) {
    let length = body.len();
    say(
        port,
        &format!(
            "{line} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {length}\r\n{headers}\r\n{body}"
        ),
    )
}

fn offer() -> Offer {
    Offer {
        via: Via::Drop,
        links: vec![Link {
            url: "https://example.org/a.zip".into(),
            ..Link::default()
        }],
        ..Offer::default()
    }
}

#[test]
fn our_own_program_is_heard() {
    let folder = Folder::new("own");
    assert!(Client::find(&folder.0).is_none());
    let (door, hears) = door(&folder);
    let client = Client::find(&folder.0).unwrap();
    client.offer(&offer(), Some("Night")).unwrap();
    let Knock::Offer {
        offer: heard,
        queue,
        browser: false,
    } = hears.recv().unwrap()
    else {
        panic!("not an offer");
    };
    assert_eq!((heard.via, heard.links), (Via::Command, offer().links));
    assert_eq!(queue.as_deref(), Some("Night"));
    client.pause(&[]).unwrap();
    assert!(matches!(hears.recv().unwrap(), Knock::Pause(ids) if ids.is_empty()));
    client.resume(&[3, 4]).unwrap();
    assert!(matches!(hears.recv().unwrap(), Knock::Resume(ids) if ids == [3, 4]));
    client.show().unwrap();
    assert!(matches!(hears.recv().unwrap(), Knock::Show));
    let downloads = client.downloads().unwrap();
    let [old, crypt] = downloads.as_slice() else {
        panic!("{downloads:?}");
    };
    assert_eq!(
        (old.name.as_str(), crypt.name.as_str()),
        ("old.iso", "crypt.iso")
    );
    assert!(crypt.headers.is_empty() && crypt.user.is_empty());
    assert_eq!(client.queues().unwrap(), ["Night", "Coven 13"]);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(folder.0.join("door.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    drop(door);
    assert!(client.show().is_err());
    assert!(Client::find(&folder.0).is_none());
    assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 0);
}

#[test]
fn a_browser_gets_in_with_its_key_only_and_only_while_it_may() {
    let folder = Folder::new("browser");
    let (door, hears) = door(&folder);
    let port = browser(&door);
    let key = format!("Authorization: Bearer {KEY}\r\n");
    let body = serde_json::json!({ "offer": offer(), "queue": null }).to_string();
    let extension = "Origin: chrome-extension://abcdef\r\n";

    let (status, answer) = call(port, "GET /", extension, "");
    assert_eq!(status, 200);
    assert!(answer.ends_with(&format!(
        r#"{{"name":"BloodLust","version":"{}"}}"#,
        env!("CARGO_PKG_VERSION")
    )));
    assert!(answer.contains("Access-Control-Allow-Origin: chrome-extension://abcdef\r\n"));
    let (status, answer) = call(port, "OPTIONS /offer", extension, "");
    assert_eq!(status, 204);
    assert!(answer.contains("Access-Control-Allow-Headers: Authorization, Content-Type\r\n"));

    for headers in [
        extension.to_owned() + &key,
        "Origin: moz-extension://1-2\r\n".to_owned() + &key,
        key.clone(),
    ] {
        assert_eq!(call(port, "POST /offer", &headers, &body).0, 204);
        let knock = hears.recv().unwrap();
        assert!(
            matches!(knock, Knock::Offer { offer, browser: true, .. } if offer.via == Via::Browser)
        );
    }

    // Only what is not over.
    let (status, answer) = call(port, "GET /downloads", &key, "");
    assert!(status == 200 && answer.contains("crypt.iso") && !answer.contains("old.iso"));

    let wrong = |headers: &str| call(port, "POST /offer", headers, &body).0;
    assert_eq!(wrong(""), 401);
    assert_eq!(wrong(&key.replace("cdef", "cdee")), 401);
    assert_eq!(wrong(&key.replace("cdef", "cde")), 401);
    assert_eq!(wrong(&key.replace("Bearer ", "")), 401);
    assert_eq!(wrong(&format!("Origin: https://example.org\r\n{key}")), 403);
    assert_eq!(wrong(&format!("Origin: null\r\n{key}")), 403);
    let elsewhere = format!("POST /show HTTP/1.1\r\nHost: example.org:{port}\r\n{key}\r\n");
    assert_eq!(say(port, &elsewhere).0, 403);
    for path in ["GET /nothing", "GET /queues"] {
        assert_eq!(call(port, path, &key, "").0, 404);
    }
    assert_eq!(call(port, "POST /offer", &key, "{}").0, 400);
    assert_eq!(call(port, "POST /pause", &key, "{}").0, 400);
    assert_eq!(say(port, "nonsense\r\n\r\n").0, 400);
    assert_eq!(
        say(
            port,
            &format!("GET / HTTP/1.1\r\nA: {}", "a".repeat(16 * 1024))
        )
        .0,
        400
    );
    let large = format!(
        "POST /offer HTTP/1.1\r\nHost: localhost:{port}\r\nContent-Length: 40000000\r\n{key}\r\n"
    );
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(large.as_bytes()).unwrap();
    let mut status = [0; 12];
    stream.read_exact(&mut status).unwrap();
    assert_eq!(&status, b"HTTP/1.1 413");
    drop(stream);
    assert!(hears.try_recv().is_err());

    // Another key at the same port, and then nothing.
    let other = fresh_key().unwrap();
    assert_ne!(other, fresh_key().unwrap());
    door.browser(Some((port, &other))).unwrap();
    assert_eq!(wrong(&key), 401);
    assert_eq!(
        call(
            port,
            "POST /show",
            &format!("Authorization: Bearer {other}\r\n"),
            ""
        )
        .0,
        204
    );
    assert!(door.browser(Some((port, "short"))).is_err());
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    door.browser(None).unwrap();
    // Our own way is not touched by any of this.
    Client::find(&folder.0).unwrap().show().unwrap();
}

/// The browser sends no more links at once, and a site that somebody has used for long may have so
/// many cookies.
#[test]
fn all_links_of_a_page_fit_through_with_their_cookies() {
    let folder = Folder::new("large");
    let (door, hears) = door(&folder);
    let port = browser(&door);
    let links = (0..2000).map(|at| Link {
        url: format!("https://example.org/{at}"),
        headers: vec![Header {
            name: "Cookie".into(),
            value: "a".repeat(8000),
        }],
        ..Link::default()
    });
    let offer = Offer {
        links: links.collect(),
        ..Offer::default()
    };
    let body = serde_json::json!({ "offer": offer, "queue": null }).to_string();
    let key = format!("Authorization: Bearer {KEY}\r\n");
    assert_eq!(call(port, "POST /offer", &key, &body).0, 204);
    assert!(
        matches!(hears.recv().unwrap(), Knock::Offer { offer, .. } if offer.links.len() == 2000)
    );
}

#[test]
fn a_browser_with_the_key_hears_which_qualities_a_stream_has() {
    let folder = Folder::new("qualities");
    let (door, hears) = door(&folder);
    let port = browser(&door);
    let key = format!("Authorization: Bearer {KEY}\r\n");
    let link = Link {
        url: "https://example.org/s.m3u8".into(),
        ..Link::default()
    };
    let body = serde_json::to_string(&link).unwrap();
    assert_eq!(call(port, "POST /qualities", "", &body).0, 401);
    let ask = || {
        let (key, body) = (key.clone(), body.clone());
        std::thread::spawn(move || call(port, "POST /qualities", &key, &body))
    };
    let asks = ask();
    let Knock::Qualities(heard, answer) = hears.recv().unwrap() else {
        panic!("not a question");
    };
    assert_eq!(heard, link);
    answer.send(vec![Quality {
        label: "720p".into(),
        url: "https://example.org/2.m3u8".into(),
    }]);
    let (status, answer) = asks.join().unwrap();
    assert_eq!(status, 200);
    assert!(answer.ends_with(r#"[{"label":"720p","url":"https://example.org/2.m3u8"}]"#));
    // Without the core there is nobody who could tell.
    let asks = ask();
    drop(hears.recv().unwrap());
    assert_eq!(asks.join().unwrap().0, 503);
}

#[test]
fn whoever_has_no_key_leaves_nothing_in_the_memory() {
    let folder = Folder::new("heavy");
    let (door, _hears) = door(&folder);
    let port = browser(&door);
    assert_eq!(call(port, "GET /", "", "").0, 200);
    assert_eq!(call(port, "GET /", "", "x").0, 413);
}

#[test]
fn a_browser_that_went_mad_is_slowed_down() {
    let folder = Folder::new("rate");
    let (door, _hears) = door(&folder);
    let port = browser(&door);
    let key = format!("Authorization: Bearer {KEY}\r\n");
    // More than it has at once, and enough that it cannot regain them all on the way.
    let refused = (0..1000).any(|_| call(port, "GET /downloads", &key, "").0 == 429);
    assert!(refused);
    let client = Client::find(&folder.0).unwrap();
    assert!((0..100).all(|_| client.downloads().is_ok()));
}

#[test]
fn many_at_the_same_time_are_all_heard() {
    let folder = Folder::new("many");
    let (_door, hears) = door(&folder);
    let client = Arc::new(Client::find(&folder.0).unwrap());
    let calls: Vec<_> = (0..100)
        .map(|_| {
            let client = Arc::clone(&client);
            std::thread::spawn(move || client.offer(&offer(), None).unwrap())
        })
        .collect();
    for call in calls {
        call.join().unwrap();
    }
    assert_eq!(hears.try_iter().count(), 100);
}

#[test]
fn a_second_start_finds_the_first() {
    let folder = Folder::new("claim");
    let data = folder.0.join("new");
    let Claim::First(hold) = claim(&data) else {
        panic!("nobody was there before");
    };
    // The first is not at its door yet when the second comes.
    let second = {
        let data = data.clone();
        std::thread::spawn(move || claim(&data))
    };
    let (heard, hears) = channel();
    let door = Door::open(&data, move |knock| heard.send(knock).unwrap()).unwrap();
    let Claim::Second(client) = second.join().unwrap() else {
        panic!("the folder is taken");
    };
    client.show().unwrap();
    assert!(matches!(hears.recv().unwrap(), Knock::Show));

    // One that is about to end is waited for.
    drop(door);
    let next = std::thread::spawn(move || claim(&data));
    drop(hold);
    assert!(matches!(next.join().unwrap(), Claim::First(_)));
}

#[cfg(unix)]
#[test]
fn nobody_else_looks_into_our_folder() {
    use std::os::unix::fs::PermissionsExt;

    let rights = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let folder = Folder::new("rights");
    fs::set_permissions(&folder.0, fs::Permissions::from_mode(0o755)).unwrap();
    let data = folder.0.join("made/by us");
    let hold = claim(&data);
    assert!(matches!(hold, Claim::First(_)));
    let _door = Door::open(&data, |_| ()).unwrap();
    assert_eq!(rights(&data), 0o700);
    for file in fs::read_dir(&data).unwrap() {
        let path = file.unwrap().path();
        assert_eq!(rights(&path), 0o600, "{}", path.display());
    }

    // A folder that people made themselves may hold more than our files.
    assert!(matches!(claim(&folder.0), Claim::First(_)));
    assert_eq!(rights(&folder.0), 0o755);
}
