//! The veins: connections that carry bytes from servers into open files, as the core orders it.
//!
//! All that is open stands in one [`Table`] behind one lock. Whatever changes it also reports the
//! change before it lets go of the lock, so reports come in the order in which things happened: a
//! lane begins, moves, and ends, and a file is closed after the last word about each of its lanes.
//! The bytes themselves never meet that lock.

mod buffer;
mod cipher;
mod disk;
mod lane;
mod limit;
mod reins;
mod source;

use std::collections::HashMap;
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use bloodlust_link::protocol::{Allocate, Answer, End, Place, Trouble, VeinOrder, VeinReport};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::spawn_blocking;
use tokio::time::{Instant, MissedTickBehavior, interval};

use self::buffer::Buffers;
use self::lane::{Draw, Lane, Stop};
use self::limit::Groups;
pub(crate) use self::limit::Share;
use self::reins::Reins;
use crate::http::Http;
use crate::lock;
use crate::media::{self, MediaJob, MediaStop};
use crate::trouble::disk as disk_trouble;

/// How often the places are told.
const BEAT: Duration = Duration::from_millis(100);
/// How often what came is brought to the disk.
const KEEP: Duration = Duration::from_secs(5);

type Report = dyn Fn(VeinReport) + Send + Sync;

pub(crate) struct Veins {
    shared: Arc<Shared>,
    runtime: Handle,
}

struct Shared {
    http: Arc<Http>,
    data: Arc<PathBuf>,
    groups: Groups,
    buffers: Buffers,
    report: Box<Report>,
    table: Mutex<Table>,
    /// The table has become empty.
    empty: Condvar,
}

#[derive(Default)]
struct Table {
    flows: HashMap<u64, Flow>,
    media: HashMap<u64, MediaRunning>,
    /// The task that tells the places runs.
    beats: bool,
}

struct MediaRunning {
    lane: u64,
    stop: MediaStop,
}

/// An open file, or one that is being opened or closed.
struct Flow {
    file: watch::Sender<Option<Arc<File>>>,
    share: Share,
    lanes: HashMap<u64, Running>,
    /// Lanes that ended since the last time everything was brought to the disk.
    ended: Vec<Place>,
    /// When everything was, or began to be, on the disk.
    kept: Instant,
    /// A thread works on the file: it is opened, or brought to the disk.
    busy: bool,
    leaving: Option<Leaving>,
}

/// The flow ends when its last lane has.
enum Leaving {
    Close { length: Option<u64> },
    Broken(Trouble),
}

struct Running {
    reins: Arc<Reins>,
    /// The places that were told last.
    moved: u64,
    kept: u64,
}

impl Veins {
    pub(crate) fn start(
        runtime: Handle,
        http: Arc<Http>,
        data: Arc<PathBuf>,
        report: impl Fn(VeinReport) + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            http,
            data,
            groups: Groups::new(),
            buffers: Buffers::default(),
            report: Box::new(report),
            table: Mutex::default(),
            empty: Condvar::new(),
        });
        Self { shared, runtime }
    }

    /// Returns at once. What comes of it is reported.
    pub(crate) fn order(&self, order: VeinOrder) {
        let _runtime = self.runtime.enter();
        let shared = &self.shared;
        match order {
            VeinOrder::Open {
                flow,
                path,
                size,
                allocate,
                groups,
            } => shared.open(flow, path.into(), size, allocate, &groups),
            VeinOrder::Draw {
                flow,
                lane,
                request,
                from,
                until,
                to,
                size,
                whole,
                cipher,
            } => {
                let draw = Draw {
                    request,
                    from,
                    until,
                    to,
                    size,
                    whole,
                    cipher,
                };
                shared.draw(flow, lane, draw);
            }
            VeinOrder::DrawMedia {
                flow,
                lane,
                path,
                request,
                selector,
                ext,
                audio_only,
                limit: _,
                groups,
            } => {
                let job = MediaJob {
                    request,
                    part_path: path.into(),
                    selector,
                    ext,
                    audio_only,
                };
                shared.draw_media(flow, lane, job, &groups);
            }
            VeinOrder::Trim { flow, lane, until } => shared.trim(flow, lane, until),
            VeinOrder::Halt { flow, lane } => {
                let table = lock(&shared.table);
                if let Some(running) = table.media.get(&flow)
                    && running.lane == lane
                {
                    running.stop.halt();
                    return;
                }
                let lanes = table.flows.get(&flow).map(|flow| &flow.lanes);
                if let Some(running) = lanes.and_then(|lanes| lanes.get(&lane)) {
                    running.reins.halt();
                }
            }
            VeinOrder::Close { flow, length } => {
                {
                    let table = lock(&shared.table);
                    if let Some(running) = table.media.get(&flow) {
                        running.stop.halt();
                        return;
                    }
                }
                shared.leave(flow, Leaving::Close { length });
            }
            VeinOrder::CancelProbe { .. } => {}
            VeinOrder::Limit { group, rate } => shared.groups.limit(group, rate),
            VeinOrder::Network(network) => shared.http.set(network),
        }
    }

    /// Ends all lanes and closes all files, and waits for that, but not for ever.
    pub(crate) fn close(&self, patience: Duration) {
        let _runtime = self.runtime.enter();
        let flows: Vec<u64> = {
            let table = lock(&self.shared.table);
            for running in table.media.values() {
                running.stop.halt();
            }
            table.flows.keys().copied().collect()
        };
        for flow in flows {
            self.shared.leave(flow, Leaving::Close { length: None });
        }
        let table = lock(&self.shared.table);
        let waited = self
            .shared
            .empty
            .wait_timeout_while(table, patience, |table| {
                !table.flows.is_empty() || !table.media.is_empty()
            });
        drop(waited.unwrap_or_else(PoisonError::into_inner));
    }
}

impl Shared {
    /// Only with the table in hand, for the order of the reports.
    fn tell(&self, _: &MutexGuard<'_, Table>, report: VeinReport) {
        (self.report)(report);
    }

    fn open(
        self: &Arc<Self>,
        id: u64,
        path: PathBuf,
        size: Option<u64>,
        allocate: Allocate,
        groups: &[u64],
    ) {
        let flow = Flow {
            file: watch::Sender::new(None),
            share: self.groups.share(groups),
            lanes: HashMap::new(),
            ended: Vec::new(),
            kept: Instant::now(),
            busy: true,
            leaving: None,
        };
        lock(&self.table).flows.insert(id, flow);
        let shared = Arc::clone(self);
        spawn_blocking(move || {
            let opened = disk::open(&path, size, allocate);
            let mut table = lock(&shared.table);
            let Some(flow) = table.flows.get_mut(&id) else {
                return;
            };
            flow.busy = false;
            match opened {
                Ok((file, length)) => {
                    flow.file.send_replace(Some(Arc::new(file)));
                    shared.tell(&table, VeinReport::Opened { flow: id, length });
                }
                Err(error) => flow.leave(Leaving::Broken(disk_trouble(&error))),
            }
            shared.finish(&mut table, id);
        });
    }

    fn draw_media(self: &Arc<Self>, flow: u64, lane: u64, job: MediaJob, groups: &[u64]) {
        let stop = MediaStop::new();
        let share = self.groups.share(groups);
        let runtime = Handle::current();
        lock(&self.table).media.insert(
            flow,
            MediaRunning {
                lane,
                stop: stop.clone(),
            },
        );
        let shared = Arc::clone(self);
        let data = Arc::clone(&self.data);
        let http = Arc::clone(&self.http);
        spawn_blocking(move || {
            let url = job.request.url.clone();
            let mut began = false;
            let mut reported_total: Option<u64> = None;
            let mut last_beat: Option<Instant> = None;
            let mut last_done: u64 = 0;

            let result = media::download(
                &job,
                Some(data.as_path()),
                &http,
                &runtime,
                share,
                &stop,
                |progress| {
                    last_done = progress.done;
                    let total_grew = progress
                        .total
                        .is_some_and(|t| reported_total.is_none_or(|prev| t > prev));
                    if !began || total_grew {
                        began = true;
                        if let Some(t) = progress.total {
                            reported_total = Some(t);
                        }
                        let table = lock(&shared.table);
                        shared.tell(
                            &table,
                            VeinReport::Began {
                                flow,
                                lane,
                                answer: Answer {
                                    status: 200,
                                    url: url.clone(),
                                    size: progress.total,
                                    ..Answer::default()
                                },
                            },
                        );
                        shared.tell(
                            &table,
                            VeinReport::Moved(vec![Place {
                                flow,
                                lane,
                                at: progress.done,
                            }]),
                        );
                        last_beat = Some(Instant::now());
                    } else if last_beat.is_none_or(|at| at.elapsed() >= BEAT) {
                        let table = lock(&shared.table);
                        shared.tell(
                            &table,
                            VeinReport::Moved(vec![Place {
                                flow,
                                lane,
                                at: progress.done,
                            }]),
                        );
                        last_beat = Some(Instant::now());
                    }
                },
            );

            let mut table = lock(&shared.table);
            match result {
                Ok(final_len) => {
                    if !began {
                        shared.tell(
                            &table,
                            VeinReport::Began {
                                flow,
                                lane,
                                answer: Answer {
                                    status: 200,
                                    url,
                                    size: Some(final_len),
                                    ..Answer::default()
                                },
                            },
                        );
                    }
                    shared.tell(
                        &table,
                        VeinReport::Ended {
                            flow,
                            lane,
                            at: final_len,
                            end: End::Full,
                        },
                    );
                }
                Err(_) if stop.is_halted() => {
                    shared.tell(
                        &table,
                        VeinReport::Ended {
                            flow,
                            lane,
                            at: last_done,
                            end: End::Halted,
                        },
                    );
                }
                Err(trouble) => {
                    shared.tell(
                        &table,
                        VeinReport::Ended {
                            flow,
                            lane,
                            at: last_done,
                            end: End::Failed(trouble),
                        },
                    );
                }
            }
            table.media.remove(&flow);
            shared.tell(&table, VeinReport::Closed { flow });
            if table.flows.is_empty() && table.media.is_empty() {
                shared.empty.notify_all();
            }
        });
    }

    fn draw(self: &Arc<Self>, flow: u64, lane: u64, draw: Draw) {
        let mut table = lock(&self.table);
        let Some(open) = table.flows.get_mut(&flow) else {
            return;
        };
        if open.leaving.is_some() {
            return;
        }
        // With a cipher the places are counted in bytes that were written.
        let reins = Arc::new(if draw.cipher.is_some() {
            Reins::new(0, None)
        } else {
            Reins::new(draw.from, draw.until)
        });
        let running = Running {
            moved: reins.at(),
            kept: reins.at(),
            reins: Arc::clone(&reins),
        };
        open.lanes.insert(lane, running);
        let run = Lane {
            shared: Arc::clone(self),
            flow,
            id: lane,
            reins: Arc::clone(&reins),
            share: open.share.clone(),
            file: open.file.subscribe(),
        };
        if !table.beats {
            table.beats = true;
            tokio::spawn(Arc::clone(self).beat());
        }
        drop(table);
        let shared = Arc::clone(self);
        tokio::spawn(async move {
            let stop = run.run(draw).await;
            shared.ended(flow, lane, &reins, stop);
        });
    }

    fn began(&self, flow: u64, lane: u64, answer: Answer) {
        let table = lock(&self.table);
        self.tell(&table, VeinReport::Began { flow, lane, answer });
    }

    fn trim(&self, flow: u64, lane: u64, until: u64) {
        let table = lock(&self.table);
        let lanes = table.flows.get(&flow).map(|flow| &flow.lanes);
        if let Some(running) = lanes.and_then(|lanes| lanes.get(&lane)) {
            let until = running.reins.trim(until);
            self.tell(&table, VeinReport::Trimmed { flow, lane, until });
        }
    }

    fn ended(self: &Arc<Self>, id: u64, lane: u64, reins: &Reins, stop: Stop) {
        let mut table = lock(&self.table);
        let Some(flow) = table.flows.get_mut(&id) else {
            return;
        };
        flow.lanes.remove(&lane);
        let at = reins.at();
        flow.ended.push(Place { flow: id, lane, at });
        let end = match stop {
            // It may have been cut down to what it had, a moment before something went wrong.
            Stop::End(_) if reins.room() == 0 => End::Full,
            Stop::End(end) => end,
            Stop::Disk(trouble) => {
                flow.leave(Leaving::Broken(trouble));
                End::Halted
            }
        };
        let flow = id;
        self.tell(
            &table,
            VeinReport::Ended {
                flow,
                lane,
                at,
                end,
            },
        );
        self.finish(&mut table, id);
    }

    fn leave(self: &Arc<Self>, id: u64, how: Leaving) {
        let mut table = lock(&self.table);
        if let Some(flow) = table.flows.get_mut(&id) {
            flow.leave(how);
            self.finish(&mut table, id);
        }
    }

    /// Closes the file of a flow that is leaving, when nobody uses it any more.
    fn finish(self: &Arc<Self>, table: &mut MutexGuard<'_, Table>, id: u64) {
        let Some(flow) = table.flows.get_mut(&id) else {
            return;
        };
        if flow.busy || !flow.lanes.is_empty() {
            return;
        }
        let Some(how) = flow.leaving.take() else {
            return;
        };
        flow.busy = true;
        let file = flow.file.send_replace(None);
        let shared = Arc::clone(self);
        spawn_blocking(move || {
            let length = match how {
                Leaving::Close { length } => length,
                Leaving::Broken(_) => None,
            };
            let closed = file.map_or(Ok(()), |file| disk::close(&file, length));
            let report = match (how, closed) {
                (Leaving::Broken(trouble), _) => VeinReport::Broken { flow: id, trouble },
                (Leaving::Close { .. }, Ok(())) => VeinReport::Closed { flow: id },
                (Leaving::Close { .. }, Err(error)) => VeinReport::Broken {
                    flow: id,
                    trouble: disk_trouble(&error),
                },
            };
            let mut table = lock(&shared.table);
            table.flows.remove(&id);
            shared.tell(&table, report);
            shared.groups.tidy();
            if table.flows.is_empty() && table.media.is_empty() {
                shared.empty.notify_all();
            }
        });
    }

    /// Tells where the lanes are, and brings what they wrote to the disk, for as long as there are
    /// any.
    async fn beat(self: Arc<Self>) {
        let mut beat = interval(BEAT);
        beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            beat.tick().await;
            let mut table = lock(&self.table);
            let mut moved = Vec::new();
            let mut quiet = true;
            for (id, flow) in &mut table.flows {
                for (lane, running) in &mut flow.lanes {
                    let at = running.reins.at();
                    if at != running.moved {
                        running.moved = at;
                        moved.push(Place {
                            flow: *id,
                            lane: *lane,
                            at,
                        });
                    }
                }
                quiet &= flow.lanes.is_empty() && flow.ended.is_empty();
                self.keep(*id, flow);
            }
            if !moved.is_empty() {
                self.tell(&table, VeinReport::Moved(moved));
            }
            if quiet {
                table.beats = false;
                return;
            }
        }
    }

    /// Brings what was written to the disk when it is time, and says so.
    fn keep(self: &Arc<Self>, id: u64, flow: &mut Flow) {
        if flow.busy || flow.leaving.is_some() || flow.kept.elapsed() < KEEP {
            return;
        }
        let Some(file) = flow.file.borrow().clone() else {
            return;
        };
        let mut still = Vec::new();
        for (lane, running) in &mut flow.lanes {
            let at = running.reins.at();
            if at != running.kept {
                running.kept = at;
                still.push(Place {
                    flow: id,
                    lane: *lane,
                    at,
                });
            }
        }
        flow.kept = Instant::now();
        if still.is_empty() && flow.ended.is_empty() {
            return;
        }
        let mut places = std::mem::take(&mut flow.ended);
        flow.busy = true;
        let shared = Arc::clone(self);
        spawn_blocking(move || {
            let kept = file.sync_data();
            drop(file);
            let mut table = lock(&shared.table);
            let Some(flow) = table.flows.get_mut(&id) else {
                return;
            };
            flow.busy = false;
            match kept {
                Ok(()) => {
                    // A lane that ended meanwhile is told the next time, with its last place.
                    still.retain(|place| flow.lanes.contains_key(&place.lane));
                    places.append(&mut still);
                    shared.tell(&table, VeinReport::Kept(places));
                }
                Err(error) => flow.leave(Leaving::Broken(disk_trouble(&error))),
            }
            shared.finish(&mut table, id);
        });
    }
}

impl Flow {
    /// Ends all lanes. A file that broke stays broken, whatever is asked for afterwards.
    fn leave(&mut self, how: Leaving) {
        if !matches!(self.leaving, Some(Leaving::Broken(_))) {
            self.leaving = Some(how);
        }
        for running in self.lanes.values() {
            running.reins.halt();
        }
    }
}
