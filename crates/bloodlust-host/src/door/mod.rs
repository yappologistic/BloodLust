//! The door: how other programs on this computer hand links to a BloodLust that runs.
//!
//! There are two ways in, and both speak HTTP on `127.0.0.1`. Our own program finds port and key
//! in a file that only this person can read. A browser's extension gets both from the settings,
//! and only while the person wants that. A web page can knock too, so every call needs the key,
//! and calls that say they come from a page are refused before that.

mod claim;
mod client;
mod serve;

use std::fs::{self, File};
use std::io::{self, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bloodlust_link::protocol::{Download, Id, Link, Offer, Quality};
use serde::{Deserialize, Serialize};
use tokio::runtime::{Builder, Runtime};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

pub use self::claim::{Claim, Hold, claim};
pub use self::client::Client;
use self::serve::Way;
use crate::lock;

/// Says where our own way in is.
const FILE: &str = "door.json";
/// A key that is shorter than this can be guessed.
const SHORTEST_KEY: usize = 16;

/// What somebody at the door wants.
#[derive(Debug)]
pub enum Knock {
    Offer {
        offer: Offer,
        /// The name of the queue it is for, when it was given as a name.
        queue: Option<String>,
        browser: bool,
    },
    /// All of them when there are none.
    Pause(Vec<Id>),
    /// All of them when there are none.
    Resume(Vec<Id>),
    Show,
    Downloads(Answer<Vec<Download>>),
    /// Their names. Only our own program asks for them.
    Queues(Answer<Vec<String>>),
    /// Which ones a stream has, so that a person can choose in the browser.
    Qualities(Link, Answer<Vec<Quality>>),
}

/// Somebody waits for this.
#[derive(Debug)]
pub struct Answer<T>(oneshot::Sender<T>);

impl<T> Answer<T> {
    pub fn send(self, answer: T) {
        // Who asked may be gone already.
        let _ = self.0.send(answer);
    }
}

type Hear = dyn Fn(Knock) + Send + Sync;

/// Open until it is dropped.
pub struct Door {
    hear: Arc<Hear>,
    file: PathBuf,
    browser: Mutex<Option<JoinHandle<()>>>,
    /// Always there until the drop, which takes it.
    runtime: Option<Runtime>,
}

/// Port and key, as they stand in the file.
#[derive(Debug, Serialize, Deserialize)]
struct Sign {
    port: u16,
    key: String,
}

impl Door {
    /// Opens our own way in. `hear` is called on another thread and must return soon.
    pub fn open(data_dir: &Path, hear: impl Fn(Knock) + Send + Sync + 'static) -> io::Result<Self> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .thread_stack_size(256 * 1024)
            .thread_name("door")
            .enable_all()
            .build()?;
        let hear: Arc<Hear> = Arc::new(hear);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let sign = Sign {
            port: listener.local_addr()?.port(),
            key: fresh_key()?,
        };
        let way = Way::new(sign.port, &sign.key, false, Arc::clone(&hear));
        drop(start(&runtime, listener, way)?);
        let file = data_dir.join(FILE);
        write_private(&file, &serde_json::to_vec(&sign)?)?;
        Ok(Self {
            hear,
            file,
            browser: Mutex::new(None),
            runtime: Some(runtime),
        })
    }

    /// Opens the way for browsers with this port and key, in place of an earlier one, or closes it.
    pub fn browser(&self, port_and_key: Option<(u16, &str)>) -> io::Result<()> {
        let Some(runtime) = &self.runtime else {
            return Ok(());
        };
        let mut open = lock(&self.browser);
        if let Some(task) = open.take() {
            task.abort();
            // Until it is gone its port is taken.
            let _ = runtime.block_on(task);
        }
        if let Some((port, key)) = port_and_key {
            if key.len() < SHORTEST_KEY {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the key is too short",
                ));
            }
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
            let port = listener.local_addr()?.port();
            let way = Way::new(port, key, true, Arc::clone(&self.hear));
            *open = Some(start(runtime, listener, way)?);
        }
        Ok(())
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        // If it stays, whoever reads it finds nobody there.
        let _ = fs::remove_file(&self.file);
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(Duration::from_millis(500));
        }
    }
}

fn start(runtime: &Runtime, listener: TcpListener, way: Way) -> io::Result<JoinHandle<()>> {
    listener.set_nonblocking(true)?;
    let _runtime = runtime.enter();
    let listener = tokio::net::TcpListener::from_std(listener)?;
    Ok(runtime.spawn(serve::serve(listener, Arc::new(way))))
}

/// A key that nobody can guess: 32 letters and digits.
pub fn fresh_key() -> io::Result<String> {
    let mut bytes = [0; 16];
    let random = crate::http::provider().secure_random;
    random
        .fill(&mut bytes)
        .map_err(|_| io::Error::other("the system gives no random numbers"))?;
    Ok(crate::hex(&bytes))
}

/// Puts a file there in one step, for nobody else to read.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    // One that is there already is from a program that crashed here.
    let _ = fs::remove_file(&new);
    options.open(&new)?.write_all(bytes)?;
    fs::rename(new, path)
}
