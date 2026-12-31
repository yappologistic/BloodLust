//! What the window and the core say to each other.
//!
//! One message is one line of JSON. The window sends [`Msg`], the core answers with [`Event`].
//! The core owns every rule and every word about a download. The window owns pixels, the network,
//! the open part files and the operating system. `core/protocol.blood` declares the same types, and
//! `core/fixtures/` holds one line for each, which the tests of both sides read.
//!
//! Sizes and places in files are bytes, times are milliseconds since 1970 in UTC, speeds are bytes
//! a second. A range has its first byte and the byte after its last.

// Long file: it is the one place in which everything that both programs agree on can be read.

use serde::{Deserialize, Serialize};

/// Names a download for as long as it is in the list, and never another one.
pub type Id = u64;

/// From the window to the core.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Msg {
    /// Always first: where the core may write, and what it runs on.
    Hello(Hello),

    /// Links that came from somewhere. Answered with a [`Draft`], or, when `quiet`, added at once.
    Offer(Offer),
    /// Something in the open draft was changed.
    EditDraft(DraftEdit),
    /// Add what is chosen in the draft, and close it.
    AcceptDraft {
        start: Start,
    },
    CloseDraft,
    /// List the files in the zip that the item `key` of the draft leads to. The window hears the
    /// answer from the host, under this number.
    LookInside {
        number: u64,
        key: u32,
    },
    /// Find the files that the page at the item `key` leads to, answered in the same way. With `deep`
    /// also those of the pages that it leads to at its own site.
    FindFiles {
        number: u64,
        key: u32,
        deep: bool,
    },
    /// Put the files that were found on the page at the item `key` into the draft. Those of its own
    /// host are asked for with the same login and headers.
    OfferFound {
        key: u32,
        files: Vec<FoundFile>,
    },

    /// Start or go on, also after a failure.
    Resume {
        ids: Vec<Id>,
    },
    Pause {
        ids: Vec<Id>,
    },
    ResumeAll,
    PauseAll,
    /// From the first byte, over what is there.
    Restart {
        ids: Vec<Id>,
    },
    /// Take them off the list. With `files`, what they wrote goes to the trash.
    Remove {
        ids: Vec<Id>,
        files: bool,
    },
    /// Bring back what the last [`Msg::Remove`] took off the list. Files are not brought back.
    UndoRemove,
    /// Take every finished one off the list. The files stay.
    ClearFinished,
    /// Change one download.
    EditDownload {
        id: Id,
        change: DownloadChange,
    },
    /// Put them into this queue, or into none.
    SetQueue {
        ids: Vec<Id>,
        queue: Option<Id>,
    },
    SetCategory {
        ids: Vec<Id>,
        category: Option<Id>,
    },
    /// Move them in front of another one, or to the end. The order is the order of starting.
    Reorder {
        ids: Vec<Id>,
        before: Option<Id>,
    },
    /// Work out the checksum of a finished file.
    Verify {
        id: Id,
        algorithm: Algorithm,
        /// What it should be, or empty to only work it out.
        expected: String,
    },
    /// See again which finished files are still there.
    LookForFiles,
    /// The download whose [`Detail`] the window shows, or none.
    Watch {
        id: Option<Id>,
    },

    /// Add it when its id is 0, change it otherwise.
    SaveQueue(Queue),
    /// Its downloads stay in the list, in no queue.
    RemoveQueue {
        id: Id,
    },
    StartQueue {
        id: Id,
    },
    StopQueue {
        id: Id,
    },
    SaveCategory(Category),
    RemoveCategory {
        id: Id,
    },
    ResetCategories,
    SaveSite(Site),
    RemoveSite {
        id: Id,
    },

    SetSettings(Settings),
    /// One group back to its defaults.
    ResetSettings {
        part: SettingsPart,
    },
    /// Leave the computer on after all. Answers [`Event::Countdown`].
    CancelAfter,
    /// Do at once what is counted down to. Without a countdown nothing happens.
    AfterNow,

    /// Ask whether there is a newer version.
    CheckUpdate,

    /// The answer to [`Event::Host`], once for each.
    Host {
        id: u64,
        reply: HostReply,
    },
    /// What the veins report. These may come many times a second.
    Vein(VeinReport),
    /// Write everything that is not written yet and leave. The end of input means the same, but then
    /// nobody can answer any more. The core closes the open files first and waits at most two
    /// seconds for [`VeinReport::Closed`], so orders and reports go on until its output ends.
    Quit,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub app_version: String,
    /// The folder where the core keeps its files.
    pub data_dir: String,
    /// The system's download folder.
    pub download_dir: String,
    /// `linux`, `macos` or `windows`.
    pub os: String,
    /// Minutes east of UTC now, for the schedules of queues.
    pub utc_offset: i32,
}

/// Where links came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Via {
    #[default]
    Window,
    Browser,
    Clipboard,
    Drop,
    Command,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub via: Via,
    /// Any text. Links are found in it, and patterns such as `part[01-20].rar` are spelled out.
    pub text: String,
    /// Links that are known to be links, with what the browser knows about them.
    pub links: Vec<Link>,
    /// Add them without a question, with the defaults for whatever is empty here.
    pub quiet: bool,
    pub folder: Option<String>,
    pub queue: Option<Id>,
    /// Only with `quiet`.
    pub start: Start,
}

/// A file that was found on a page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundFile {
    pub url: String,
    /// The page that leads to it, which may be one behind the first.
    pub page: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub url: String,
    /// What the source calls the file, or empty.
    pub name: String,
    /// The page the link was on, or empty.
    pub page: String,
    /// Sent with every request for it: cookies, for example.
    pub headers: Vec<Header>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Start {
    /// As soon as there is a free place.
    #[default]
    Now,
    /// Only when a person says so.
    Later,
}

/// The items a change is about are named by [`DraftItem::key`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum DraftEdit {
    /// The text of the link field. The items are made from it again.
    Text(String),
    Choose {
        key: u32,
        on: bool,
    },
    ChooseAll(bool),
    Name {
        key: u32,
        name: String,
    },
    /// One of [`DraftItem::variants`].
    Variant {
        key: u32,
        variant: u32,
    },
    /// Where all of them go. `None` lets the categories decide.
    Folder(Option<String>),
    Queue(Option<Id>),
    Category(Option<Id>),
    /// For all of them, as [`DownloadChange`] has it.
    Connections(u32),
    Limit(u64),
    Login {
        user: String,
        password: String,
    },
    /// Only with one item. As [`DownloadChange`] has it.
    Checksum(String),
    /// What to do with the items that are in the list already or whose file is there.
    Duplicates(Duplicates),
    /// Ask the servers again about those that failed.
    LookAgain,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Duplicates {
    /// Keep both, with a number after the name of the new one.
    #[default]
    Number,
    /// Write over the file and take the old download off the list.
    Replace,
    /// Give the link to the download that is there, which goes on with it.
    Refresh,
    Skip,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum DownloadChange {
    /// Also of the file, when it is finished.
    Name(String),
    /// Also moves what is there. Only while it does not run.
    Folder(String),
    /// A new link for the same file. What is there is kept when the server has the same file.
    Url(String),
    Page(String),
    Headers(Vec<Header>),
    Login {
        user: String,
        password: String,
    },
    /// 0 for the number in the settings.
    Connections(u32),
    /// 0 for none.
    Limit(u64),
    /// Checked when it is finished. The length says which one it is. Empty for none.
    Checksum(String),
}

/// From the core to the window. Those that name a section replace it whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Event {
    /// The answer to `hello`, followed by every section once.
    Ready {
        version: String,
    },
    /// Downloads that are new or changed, and the ids of those that are gone. Both change the order
    /// by themselves: first the gone ones leave it, then each one of `changed` that is not in it
    /// yet is put at its end, as they come. No id is ever in the order twice. After the order 3, 7,
    /// with 7, 9 and 8 in `changed` and 3 in `gone`, it is 7, 9, 8. The fixtures have this case.
    Downloads {
        changed: Vec<Download>,
        gone: Vec<Id>,
    },
    /// Ids in the order of starting, each once. Sent only when it is not what
    /// [`Event::Downloads`] has made of the order before.
    Order(Vec<Id>),
    /// What moved. Five times a second while something runs, and once more when nothing does.
    Pulse(Pulse),
    /// The download that is watched, as often as [`Event::Pulse`].
    Detail(Detail),
    /// What is about to be added, or nothing.
    Draft(Option<Draft>),
    Queues(Vec<Queue>),
    Categories(Vec<Category>),
    Sites(Vec<Site>),
    Settings(Settings),
    Notice(Notice),
    /// Something that a person may want to hear of outside the window.
    Omen(Omen),
    /// The computer is about to be left. `None` when it stays on after all.
    Countdown(Option<Countdown>),
    Update(Update),
    /// Something only the window can do. It answers with [`Msg::Host`] under the same id.
    Host {
        id: u64,
        call: HostCall,
    },
    /// Work for the veins, which report with [`Msg::Vein`].
    Vein(VeinOrder),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    /// Added, and nobody asked it to start.
    #[default]
    Resting,
    /// Wants to run, and there is no free place yet.
    Waiting,
    /// The server is being asked, or the file made.
    Preparing,
    Running,
    /// Failed for a reason that may pass. It tries again at [`Download::retry_at`].
    Retrying,
    Paused,
    /// All bytes are there and the file is put together, checked or moved.
    Finishing,
    Finished,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// One file at one address.
    #[default]
    File,
    /// An HLS stream: many small files that become one.
    Stream,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    pub id: Id,
    pub kind: Kind,
    pub name: String,
    pub folder: String,
    pub url: String,
    /// The page the link was on, or empty.
    pub page: String,
    pub status: Status,
    /// Why it failed or tries again.
    pub fault: Option<Fault>,
    /// When it tries again, or 0.
    pub retry_at: i64,
    pub size: Option<u64>,
    pub done: u64,
    /// `None` until a server said so or not.
    pub resumable: Option<bool>,
    pub queue: Option<Id>,
    pub category: Option<Id>,
    pub connections: u32,
    pub limit: u64,
    pub user: String,
    pub headers: Vec<Header>,
    pub added: i64,
    /// 0 before.
    pub finished: i64,
    /// Milliseconds it has run in all.
    pub ran: u64,
    /// It is finished, and its file is not there any more.
    pub missing: bool,
    pub checksum: Option<Checksum>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Algorithm {
    Md5,
    Sha1,
    #[default]
    Sha256,
    Sha512,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checksum {
    pub algorithm: Algorithm,
    pub expected: String,
    /// Lower-case hex, or empty while it is not known.
    pub found: String,
    /// Bytes read so far while it is worked out.
    pub read: Option<u64>,
}

/// What went wrong, in words, and what to do about it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fault {
    pub kind: FaultKind,
    /// "The server wants a login".
    pub title: String,
    /// One or two sentences: what it means, and what helps.
    pub hint: String,
    /// "HTTP 401", or the words of the system. May be empty.
    pub detail: String,
}

/// What the window offers beside a fault depends on this.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FaultKind {
    /// Trying again may help.
    #[default]
    Network,
    /// A user and a password are wanted.
    Login,
    /// The link does not work any more, or not for us. A new one helps.
    Link,
    /// The file on the server is another one now, or cannot go on. Restarting helps.
    Changed,
    /// The disk is full, or the folder cannot be written to.
    Disk,
    /// The certificate of the server is not trusted.
    Trust,
    Checksum,
    /// It is something we cannot download, such as a protected stream.
    Unsupported,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pulse {
    /// Of all together.
    pub speed: u64,
    pub running: u32,
    pub waiting: u32,
    /// Of everything that runs or waits and has a size.
    pub done: u64,
    pub size: u64,
    pub beats: Vec<Beat>,
}

/// One running download.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Beat {
    pub id: Id,
    pub done: u64,
    /// The size. Of a stream it is a guess that gets better.
    pub size: Option<u64>,
    pub speed: u64,
    /// Seconds, when it can be told.
    pub left: Option<u64>,
    /// Connections that bring bytes now.
    pub lanes: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    pub id: Id,
    /// Sorted, without gaps, from 0 to the size. For a stream the places are pieces, not bytes.
    pub parts: Vec<Part>,
    /// The size, or the number of pieces.
    pub whole: Option<u64>,
    pub average: u64,
    /// What happened to it, oldest first. At most a hundred.
    pub log: Vec<LogLine>,
}

/// From `from` to `at` is there, from `at` to `until` is not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    pub from: u64,
    pub at: u64,
    pub until: u64,
    pub state: PartState,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PartState {
    /// Nobody works on it.
    #[default]
    Idle,
    Connecting,
    Flowing,
    Done,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub at: i64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub via: Via,
    /// The link field.
    pub text: String,
    pub items: Vec<DraftItem>,
    /// `None` when the categories decide.
    pub folder: Option<String>,
    pub queue: Option<Id>,
    /// `None` when the file types decide.
    pub category: Option<Id>,
    pub connections: u32,
    pub limit: u64,
    pub user: String,
    pub checksum: Option<Checksum>,
    pub duplicates: Duplicates,
    /// Bytes of the chosen ones, as far as they are known.
    pub size: u64,
    /// Free bytes where they go, when all go to one place.
    pub free: Option<u64>,
    pub chosen: u32,
    /// Why nothing can be added now, or empty.
    pub problem: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftItem {
    pub key: u32,
    pub url: String,
    pub name: String,
    pub folder: String,
    pub kind: Kind,
    pub category: Option<Id>,
    pub chosen: bool,
    /// The server is being asked.
    pub looking: bool,
    pub size: Option<u64>,
    pub resumable: Option<bool>,
    pub fault: Option<Fault>,
    /// The download that has this link, or this file, already.
    pub twin: Option<Id>,
    /// A file with this name is there, and no download has it.
    pub taken: bool,
    /// Qualities of a stream or media page, best first. Empty for a plain file.
    pub variants: Vec<String>,
    pub variant: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Queue {
    pub id: Id,
    pub name: String,
    /// How many of it run at once.
    pub at_once: u32,
    pub running: bool,
    /// When it starts and stops by itself.
    pub schedule: Schedule,
    /// Stop it when nothing in it waits any more.
    pub stop_when_empty: bool,
    /// Bytes a second for all of it, or 0.
    pub limit: u64,
    pub after: After,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub on: bool,
    /// Monday first. The day is that of `from`.
    pub days: [bool; 7],
    /// Minutes after midnight, in local time.
    pub from: u32,
    /// `None` runs until it is stopped. Before `from` it is on the next day.
    pub until: Option<u32>,
}

/// What to do with the computer when a queue, or everything, is done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum After {
    #[default]
    Nothing,
    Quit,
    Sleep,
    ShutDown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: Id,
    pub name: String,
    /// The name of a sign that the window knows.
    pub sign: String,
    /// Where its files go. Empty for the download folder, and a relative one is inside of it, so
    /// that it follows when the download folder changes.
    pub folder: String,
    /// Lower case, without a dot.
    pub extensions: Vec<String>,
    /// Hosts or addresses, `*` for anything. Empty for all.
    pub sites: Vec<String>,
}

/// What is different at some servers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    pub id: Id,
    /// `example.org` with all below it, or a pattern with `*`.
    pub host: String,
    /// For one download, 0 for the number in the settings.
    pub connections: u32,
    /// 0 for none.
    pub limit: u64,
    pub user_agent: String,
    pub user: String,
    /// The window never gets it back: it is empty here, and `has_password` says that there is one.
    pub password: String,
    pub has_password: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsPart {
    Look,
    Downloads,
    Network,
    Browser,
    System,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub look: Look,
    pub downloads: Downloads,
    pub network: Network,
    pub browser: Browser,
    pub system: System,
}

/// The window reads these and the core only keeps them, so names it does not know are fine.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    pub theme: String,
    /// `blades`, `ledger` or `windows`.
    pub list: String,
    /// Percent of the usual size.
    pub scale: u32,
    /// `full`, `calm` or `none`.
    pub motion: String,
    /// Ordinary words instead of the vampire's.
    pub plain_words: bool,
    /// Units of 1000 and not of 1024.
    pub decimal_units: bool,
    /// Speeds in bits.
    pub bits: bool,
    pub sounds: bool,
    /// The panel at the side is open.
    pub detail: bool,
    /// The columns of the ledger, in order.
    pub columns: Vec<String>,
    /// The app's own pointer over its windows, and not the arrow of the system.
    #[serde(default = "yes")]
    pub own_pointer: bool,
}

/// For what is on where nobody has said anything.
fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Downloads {
    pub folder: String,
    /// Outside of queues.
    pub at_once: u32,
    /// For one download, 1 to 32.
    pub connections: u32,
    /// No part is split into pieces smaller than this.
    pub smallest_part: u64,
    pub retries: u32,
    /// Bytes a second for all of them, used while `limited`.
    pub limit: u64,
    pub limited: bool,
    /// Bytes for all of them in `quota_hours`, or 0 for any number.
    pub quota: u64,
    /// Hours from the first byte on, 1 to 720.
    pub quota_hours: u32,
    pub allocate: Allocate,
    /// Unfinished files end in `.part`.
    pub part_ending: bool,
    /// Give files the date that the server says.
    pub server_date: bool,
    /// Put files into the folders of their categories.
    pub sort_into_categories: bool,
    /// Take finished ones off the list when their file is gone.
    pub forget_missing: bool,
    /// When everything is done. It goes back to nothing afterwards.
    pub after: After,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Allocate {
    /// The file grows as it comes.
    None,
    /// It has its size at once and takes no space yet.
    #[default]
    Sparse,
    /// The space is taken at once.
    Full,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Network {
    pub user_agent: String,
    pub proxy: Proxy,
    /// Seconds without a byte after which a connection is given up.
    pub patience: u32,
    /// Take certificates that nobody vouches for.
    pub trust_all: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proxy {
    pub mode: ProxyMode,
    /// `http://host:port`, `https://..` or `socks5://..`, without a login.
    pub address: String,
    pub user: String,
    /// As in [`Site::password`]: empty on the way to the window.
    pub password: String,
    pub has_password: bool,
    /// Hosts that are asked without it, `*` for anything.
    pub except: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProxyMode {
    None,
    /// What the system says.
    #[default]
    System,
    Manual,
}

/// The door for the browser's extension and for other programs on this computer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Browser {
    pub on: bool,
    pub port: u16,
    /// Who knows it may add downloads.
    pub key: String,
    /// Add what the browser sends without a question.
    pub quiet: bool,
    /// Ask about it in a small window of its own.
    pub small: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct System {
    /// Closing the window leaves it running, with a sign in the tray.
    pub tray: bool,
    pub start_with_system: bool,
    pub notify_finished: bool,
    pub notify_failed: bool,
    /// Offer links that are copied.
    pub watch_clipboard: bool,
    /// Do not let the computer sleep while something runs.
    pub keep_awake: bool,
    pub check_updates: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tone {
    #[default]
    Info,
    Good,
    Bad,
}

/// Something to say once.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub tone: Tone,
    pub message: String,
    /// What helps, or empty.
    pub hint: String,
    pub action: NoticeAction,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum NoticeAction {
    #[default]
    None,
    /// [`Msg::UndoRemove`] works now.
    UndoRemove,
    /// Show this download.
    Show { id: Id },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Omen {
    Finished { id: Id, name: String },
    Failed { id: Id, name: String, title: String },
    QueueDone { id: Id, name: String },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Countdown {
    pub after: After,
    /// When it happens.
    pub at: i64,
    /// "Everything is downloaded."
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub state: UpdateState,
    /// The version that is there, or empty.
    pub version: String,
    /// What is new in it.
    pub notes: String,
    /// Where a person gets it.
    pub page: String,
    pub problem: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum UpdateState {
    #[default]
    Unknown,
    Checking,
    /// This is the newest.
    Newest,
    /// There is a newer one.
    Available,
    Failed,
}

/// Metadata extracted from a web video/audio page by `yt-dlp`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInfo {
    pub title: String,
    pub formats: Vec<MediaFormat>,
}

/// One selectable quality/format entry presented in the offer dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaFormat {
    pub label: String,
    pub selector: String,
    pub ext: String,
    pub size: Option<u64>,
    pub audio_only: bool,
}

/// What the core cannot do and the window can. None of these is about a running download.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum HostCall {
    /// Ask a server about a file, without fetching it. Answered with [`HostReply::Answer`].
    Look { request: Request },
    /// Resolve a web video/audio page via `yt-dlp`. Answered with [`HostReply::Media`],
    /// [`HostReply::Done`] when unsupported, or [`HostReply::Failed`].
    ProbeMedia { id: u64, request: Request },
    /// Fetch a small text, `limit` bytes at most. Answered with [`HostReply::Text`].
    Text { request: Request, limit: u64 },
    /// The same for bytes that are no text, such as the key of a stream. Answered with
    /// [`HostReply::Bytes`]. The host answers with [`TroubleKind::Large`] when there are more than
    /// `limit`.
    Bytes { request: Request, limit: u64 },
    /// List the files in a zip without fetching it, for [`Msg::LookInside`]. The list is for the
    /// window, so it stays there, and the answer is [`HostReply::Done`].
    LookInside { number: u64, request: Request },
    /// Find the links of a page to files with one of these endings, for [`Msg::FindFiles`]. It is
    /// answered in the same way.
    FindFiles {
        number: u64,
        request: Request,
        deep: bool,
        endings: Vec<String>,
    },
    /// Free bytes of the disk that has this folder. Answered with [`HostReply::Space`].
    Space { folder: String },
    /// Put our own file into the system's trash. Another one that lies in its place by now stays:
    /// that is one of another length, a link or a folder.
    Trash { path: String, length: u64 },
    /// Give a file this date.
    Date { path: String, at: i64 },
    /// Keep a secret in the system's keyring, or forget it when it is empty.
    Keep { name: String, secret: String },
    /// Answered with [`HostReply::Secret`].
    Recall { name: String },
    /// Do it now. [`After::Quit`] closes the window.
    Leave { after: After },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum HostReply {
    Done,
    Answer(Answer),
    Media(MediaInfo),
    Text {
        answer: Answer,
        body: String,
    },
    /// The bytes in lower-case hex.
    Bytes {
        answer: Answer,
        hex: String,
    },
    Space {
        free: u64,
    },
    /// Empty when there is none.
    Secret {
        secret: String,
    },
    Failed(Trouble),
}

/// Everything a request needs. The core has put the rules for the site and the login in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub url: String,
    pub headers: Vec<Header>,
    pub user_agent: String,
    pub referrer: String,
    pub user: String,
    pub password: String,
    /// The file has to be this one still: a strong `ETag`, or the date of `Last-Modified`. Sent as
    /// `If-Range`.
    pub same_as: String,
}

/// What a server said about a file, after all redirects.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub status: u16,
    /// Where the redirects led.
    pub url: String,
    /// Of the whole file.
    pub size: Option<u64>,
    /// The server answered a question for a part with that part.
    pub ranges: bool,
    pub etag: String,
    /// As the server wrote it.
    pub modified: String,
    /// `Content-Type` and `Content-Disposition` as they came. Bytes that are not UTF-8 are read as
    /// Latin-1.
    pub media: String,
    pub disposition: String,
    /// Seconds from `Retry-After`, or 0.
    pub retry_after: u64,
}

/// Why something could not be done. The core has the words for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trouble {
    pub kind: TroubleKind,
    /// The words of the system or the library, for whoever wants to know.
    pub detail: String,
    /// The answer that was not what was wanted, for [`TroubleKind::Status`] and
    /// [`TroubleKind::Changed`].
    pub answer: Option<Answer>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TroubleKind {
    /// The address is none that can be asked.
    Address,
    /// Nobody knows the name of the host.
    Name,
    Refused,
    /// The connection was cut, or never came to be.
    #[default]
    Cut,
    Silence,
    Certificate,
    /// This system has no list of certificates that it trusts.
    NoTrust,
    Proxy,
    /// Another status than one that brings the file.
    Status,
    /// Not the file any more that [`Request::same_as`] means, or not the size that was said.
    Changed,
    /// Too many redirects, or one that leads from HTTPS to HTTP with a login.
    Redirect,
    /// What came was larger than allowed.
    Large,
    DiskFull,
    /// The system does not let us write there.
    Denied,
    /// Any other trouble with the disk.
    Disk,
    /// This system has no way to do it.
    Unable,
}

/// Work for the veins: connections that carry bytes from a server into an open file.
///
/// A `flow` is one open file and its connections, a `lane` is one connection of it. The core counts
/// both up and never uses a number twice. A file has one flow; a stream has one for each piece.
///
/// A `group` has a speed limit that all its flows share. A flow can be in several, for its download,
/// its queue and its site, and every flow is in group 0.
///
/// An order for a flow or a lane that has ended changes nothing and has no answer: its last word is
/// on the way already.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum VeinOrder {
    /// Open the file, or make it, with the folders above it. Answered with [`VeinReport::Opened`].
    /// What the file has is kept.
    Open {
        flow: u64,
        path: String,
        size: Option<u64>,
        allocate: Allocate,
        groups: Vec<u64>,
    },
    /// Fetch the bytes from `from` to `until`, or to the end, of what the server has, and write them
    /// into the open file from `to` on. All places in reports are places at the server.
    Draw {
        flow: u64,
        lane: u64,
        request: Request,
        from: u64,
        until: Option<u64>,
        to: u64,
        /// The size that the file has to have, when it is known.
        size: Option<u64>,
        /// Ask for the whole answer without a range. For servers that know none, with `from` 0.
        whole: bool,
        cipher: Option<Cipher>,
    },
    /// Download and merge a web video/audio page via `yt-dlp` and `ffmpeg` into `path`.
    DrawMedia {
        flow: u64,
        lane: u64,
        path: String,
        request: Request,
        selector: String,
        ext: String,
        audio_only: bool,
        limit: u64,
        groups: Vec<u64>,
    },
    /// This lane shall end earlier, at `until`, and is no lane with a cipher. Answered with
    /// [`VeinReport::Trimmed`].
    Trim { flow: u64, lane: u64, until: u64 },
    /// End this lane. Answered with [`VeinReport::Ended`].
    Halt { flow: u64, lane: u64 },
    /// Stop an in-flight [`HostCall::ProbeMedia`] call and its process tree. No report.
    CancelProbe { id: u64 },
    /// End all lanes, bring everything to the disk and close the file. With `length`, cut it to that
    /// first. Answered with [`VeinReport::Closed`], after the last word about each lane.
    Close { flow: u64, length: Option<u64> },
    /// Bytes a second that a group may take from now on, or 0 for as fast as it goes.
    Limit { group: u64, rate: u64 },
    /// How the network is to be used from now on. Sent once at the start and when it changed.
    Network(Network),
}

/// How one piece of a stream is encrypted: AES-128 in CBC mode with PKCS#7 padding.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cipher {
    /// 32 hex digits each.
    pub key: String,
    pub iv: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum VeinReport {
    /// `length` is what the file had before.
    Opened { flow: u64, length: u64 },
    /// The file could not be opened, or cannot be written any more. All lanes have ended, each with
    /// its [`VeinReport::Ended`] before this. The flow is closed.
    Broken { flow: u64, trouble: Trouble },
    /// The server answered, and bytes come.
    Began {
        flow: u64,
        lane: u64,
        answer: Answer,
    },
    /// Where the lanes are: every byte from the start of a lane to this place is written. Ten times
    /// a second at most, for all flows together, and only for lanes that moved.
    Moved(Vec<Place>),
    /// The same, for bytes that would survive a power cut. Every five seconds while bytes come. A
    /// lane that ended since the last time is named once more, with the place where it ended. A place
    /// in it covers everything that was written to this file before.
    /// [`VeinReport::Closed`] says it for all of them.
    Kept(Vec<Place>),
    /// The lane ends at `until` now. That is what was asked for, or the place it had claimed
    /// already, when that is further.
    Trimmed { flow: u64, lane: u64, until: u64 },
    /// The last word about a lane, but for one [`VeinReport::Kept`]. `at` is as in [`VeinReport::Moved`], or, with a cipher, the number
    /// of bytes that were written.
    Ended {
        flow: u64,
        lane: u64,
        at: u64,
        end: End,
    },
    /// Everything that was written is on the disk.
    Closed { flow: u64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub flow: u64,
    pub lane: u64,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum End {
    /// It reached its end.
    Full,
    /// It was told to stop.
    Halted,
    Failed(Trouble),
}
