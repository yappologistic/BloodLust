//! What the window knows, and what happens when a person or the core changes it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bloodlust_art::{Around, Hand, Look};
use bloodlust_host::door::{Answer, Knock};
use bloodlust_link::State as Core;
use bloodlust_link::protocol::{Download, Event, Id, Msg, Omen, Pulse, Quality, Settings};
use rune::{QuitReason, QuitResponse, TextEdit, Tx};

use crate::args;
use crate::bridge::{Bridge, Dead, Incoming};
use crate::desk::{Desk, ends};
use crate::dialogs::Ask;
use crate::drag::Over;
use crate::echo::Told;
use crate::familiar::Familiar;
use crate::figures::Units;
use crate::keyring::Keyring;
use crate::list::select::{Reach, Selection};
use crate::list::{Filter, List, Query, Sort};
use crate::menu::About;
use crate::moves::Moves;
use crate::offer::Form;
use crate::pages::covens::Covens;
use crate::pages::sanctum::{Choice, Sanctum};
use crate::peek::Peek;
use crate::seals::Seals;
use crate::stir::{Passing, Stir};
use crate::tag::Tag;
use crate::toasts::Toasts;
use crate::window;

/// The places of the window, in the order they are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    Hunt,
    Crypt,
    Covens,
    Sanctum,
}

impl Page {
    pub(crate) const ALL: [Self; 4] = [Self::Hunt, Self::Crypt, Self::Covens, Self::Sanctum];

    /// The key of the page on screen, and with `rail/` before it of the way there.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Hunt => "hunt",
            Self::Crypt => "crypt",
            Self::Covens => "covens",
            Self::Sanctum => "sanctum",
        }
    }
}

/// The menu that is open. There is never more than one.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Menu {
    /// How the list is sorted and drawn.
    List,
    /// What can be done with some downloads.
    Rows(About),
    RowsQueue(About),
    RowsCategory(About),
    /// In the dialog for new links: the queue, the category, and the quality of one of them.
    OfferQueue,
    OfferCategory,
    Quality(u32),
    /// Which columns the table has.
    Columns([f32; 2]),
    /// What happens when the open queue is done.
    QueueAfter,
    /// One of the slots of the settings.
    Setting(Choice),
}

impl Menu {
    /// Whether it hangs in the dialog for new links.
    pub(crate) fn is_of_offer(&self) -> bool {
        matches!(
            self,
            Self::OfferQueue | Self::OfferCategory | Self::Quality(_)
        )
    }
}

pub(crate) struct State {
    /// All that passes by itself is timed from here.
    born: Instant,
    /// What the core said last.
    pub(crate) core: Core,
    /// `None` until the window is there, and in its first moment nobody can have pressed anything.
    pub(crate) bridge: Option<Bridge>,
    /// The settings that the core has been told, and has not answered yet.
    told: Told<Settings>,
    /// Those at the door while the core has not said yet what there is.
    pub(crate) knocks: Vec<Knock>,
    /// Browsers that wait for the qualities of a stream, by the number of the question.
    pub(crate) asked: HashMap<u64, Answer<Vec<Quality>>>,
    pub(crate) questions: u64,
    /// The program is about to end.
    pub(crate) ending: bool,
    /// The core stopped.
    pub(crate) dead: Option<Dead>,
    /// What a download is held over that somebody is dragging.
    pub(crate) over: Option<Over>,
    /// The details lie over the list, where the window has no room for them beside it.
    pub(crate) details: bool,
    /// Nobody has used it on this computer yet.
    pub(crate) new: bool,
    pub(crate) page: Page,
    pub(crate) list: List,
    pub(crate) query: Query,
    pub(crate) search: TextEdit,
    pub(crate) selection: Selection,
    /// The download that the core was asked to tell more about.
    watching: Option<Id>,
    pub(crate) moves: Moves,
    pub(crate) menu: Option<Menu>,
    /// What the window asks or shows over the page.
    pub(crate) ask: Option<Ask>,
    pub(crate) toasts: Toasts,
    pub(crate) keyring: Keyring,
    pub(crate) seals: Seals,
    pub(crate) passing: Passing,
    pub(crate) desk: Desk,
    pub(crate) sanctum: Sanctum,
    /// What is written in the dialog for new links, while it is open.
    pub(crate) form: Option<Form>,
    /// What is behind the link in it.
    pub(crate) peek: Option<Peek>,
    /// How often somebody has looked behind a link.
    pub(crate) peeks: u64,
    /// A queue that somebody wanted for the links in the dialog, and that is not there.
    pub(crate) missed: Option<String>,
    pub(crate) covens: Covens,
    pub(crate) familiar: Familiar,
    pub(crate) tag: Tag,
    /// Of the watch that runs beside a countdown.
    pub(crate) hand: Hand,
    /// How wide the slot is that the open menu hangs under.
    pub(crate) slot: f32,
    /// How wide a page is between its margins in this run of the view.
    pub(crate) room: Cell<f32>,
    /// The size of the window, and since when it has it, in milliseconds since 1970.
    pub(crate) size: Cell<(Option<(f32, f32)>, i64)>,
    look: RefCell<Rc<Look>>,
}

impl State {
    pub(crate) fn new() -> Self {
        let around = Around {
            dark: true,
            size: crate::SIZE,
            pixels: 1.0,
            reduced_motion: false,
            liquid: false,
            active: false,
            settled: true,
        };
        Self {
            born: Instant::now(),
            core: Core::default(),
            bridge: None,
            told: Told::default(),
            knocks: Vec::new(),
            asked: HashMap::new(),
            questions: 0,
            ending: false,
            dead: None,
            over: None,
            details: false,
            new: false,
            page: Page::default(),
            list: List::default(),
            query: Query::default(),
            search: TextEdit::default(),
            selection: Selection::default(),
            watching: None,
            moves: Moves::default(),
            menu: None,
            ask: None,
            toasts: Toasts::default(),
            keyring: Keyring::default(),
            seals: Seals::default(),
            passing: Passing::default(),
            desk: Desk::default(),
            sanctum: Sanctum::default(),
            form: None,
            peek: None,
            peeks: 0,
            missed: None,
            covens: Covens::default(),
            familiar: Familiar::default(),
            tag: Tag::default(),
            hand: Hand::default(),
            slot: 0.0,
            room: Cell::default(),
            size: Cell::default(),
            look: RefCell::new(Rc::new(Look::new("system", "full", &around))),
        }
    }

    /// Tells the core what the person wants.
    pub(crate) fn send(&self, msg: Msg) {
        if let Some(bridge) = &self.bridge {
            bridge.send(msg);
        }
    }

    /// Colours, sizes and motion for this run of the view.
    pub(crate) fn look(&self) -> Rc<Look> {
        Rc::clone(&self.look.borrow())
    }

    /// How a window looks that has this around it.
    pub(crate) fn look_of(&self, around: &Around) -> Look {
        let own = self.core.settings.as_ref().map(|settings| &settings.look);
        own.map_or_else(
            || Look::new("system", "full", around),
            |own| Look::new(&own.theme, &own.motion, around),
        )
    }

    /// Works out how this run of the view of the large window looks.
    pub(crate) fn look_around(&self, around: &Around) -> Rc<Look> {
        let look = Rc::new(self.look_of(around));
        self.look.replace(Rc::clone(&look));
        look
    }

    /// Whether ordinary words stand in the place of the vampire's.
    pub(crate) fn plain(&self) -> bool {
        let settings = self.core.settings.as_ref();
        settings.is_some_and(|settings| settings.look.plain_words)
    }

    pub(crate) fn units(&self) -> Units {
        let look = self.core.settings.as_ref().map(|settings| &settings.look);
        look.map_or_else(Units::default, |look| Units {
            decimal: look.decimal_units,
            bits: look.bits,
        })
    }

    /// Starts the core again after it stopped. It tells everything anew.
    pub(crate) fn restart(&mut self) {
        self.dead = None;
        // What it has not answered it never will.
        self.told = Told::default();
        let gone: Vec<Id> = self.core.downloads.keys().copied().collect();
        // They come again, so a dialog about one of them stays.
        self.take_in(Vec::new(), gone);
        self.apply(Event::Draft(None));
        if let Some(bridge) = &self.bridge {
            bridge.restart();
        }
    }

    pub(crate) fn go(&mut self, page: Page) {
        if page != self.page {
            self.page = page;
            self.details = false;
            self.selection.clear();
            self.ask_list();
            // Files can be moved and deleted by anybody.
            if page == Page::Crypt {
                self.send(Msg::LookForFiles);
            }
        }
    }

    pub(crate) fn filter(&mut self, filter: Filter) {
        self.query.filter = filter;
        self.ask_list();
    }

    /// The list for what the page wants to know now.
    pub(crate) fn ask_list(&mut self) {
        let query = match self.page {
            Page::Crypt => Query {
                filter: Filter::Finished,
                sort: Sort::Finished,
                down: true,
                search: self.query.search.clone(),
                ..Query::default()
            },
            // There is no queue 0, so without one nothing is shown and nothing can be chosen.
            Page::Covens => Query {
                queue: Some(self.covens.open().unwrap_or(0)),
                ..Query::default()
            },
            Page::Hunt | Page::Sanctum => self.query.clone(),
        };
        let before = self.list.shown().to_vec();
        self.list.ask(&query);
        self.keep_chosen(&before);
    }

    /// The list was this before.
    fn keep_chosen(&mut self, before: &[Id]) {
        let stays = |id| self.list.shows(id);
        self.selection.keep(before, self.list.shown(), stays);
        self.watch();
    }

    /// The one that the panel is about.
    pub(crate) fn watched(&self) -> Option<&Arc<Download>> {
        let id = self.selection.one(self.list.shown())?;
        self.core.downloads.get(&id)
    }

    /// A press on a row.
    pub(crate) fn press(&mut self, id: Id, tx: &mut Tx) {
        let mods = tx.mods();
        let reach = Reach::of(mods.shift, mods.cmd);
        self.selection.press(id, reach, self.list.shown());
        self.watch();
    }

    /// The menu about a row, or about all that are chosen when the row is one of them.
    pub(crate) fn choose_for_menu(&mut self, id: Id, at: [f32; 2]) {
        if !self.selection.has(id) {
            self.selection.only(id);
            self.watch();
        }
        self.menu = Some(Menu::Rows(About::new(self, self.chosen(), at)));
    }

    /// What the window opens and closes at a place, one at a time.
    pub(crate) fn toggle_menu(&mut self, menu: Menu) {
        self.menu = (self.menu.as_ref() != Some(&menu)).then_some(menu);
    }

    /// The menu under the slot with this key, as wide as it.
    pub(crate) fn toggle_under(menu: Menu, key: String, tx: &mut Tx) {
        tx.read_layout(key, move |state: &mut Self, place, _| {
            state.slot = place.map_or(0.0, |[_, _, wide, _]| wide);
            state.toggle_menu(menu);
        });
    }

    /// Something of the settings, once they are there.
    pub(crate) fn setting<T>(&self, read: impl FnOnce(&mut Settings) -> T) -> Option<T> {
        // The places are named by `&mut`, so that one function reads and writes each of them.
        let mut settings = (**self.core.settings.as_ref()?).clone();
        Some(read(&mut settings))
    }

    /// Changes the settings. What is seen changes at once, and the core puts it in order and
    /// saves it.
    pub(crate) fn change(&mut self, change: impl FnOnce(&mut Settings)) {
        self.try_out(change, true);
    }

    /// Changes the settings as something is dragged. The core hears of it when that is done.
    pub(crate) fn try_out(&mut self, change: impl FnOnce(&mut Settings), done: bool) {
        let units = self.units();
        let Some(settings) = &mut self.core.settings else {
            return;
        };
        change(Arc::make_mut(settings));
        if done {
            let settings = Settings::clone(settings);
            self.told.say(settings.clone());
            self.send(Msg::SetSettings(settings));
        }
        self.rewrite_texts(units);
    }

    /// Sorts by this, or the other way round when it does already.
    pub(crate) fn sort(&mut self, sort: Sort) {
        self.query.down = if self.query.sort == sort {
            !self.query.down
        } else {
            sort.starts_down()
        };
        self.query.sort = sort;
        self.ask_list();
    }

    /// Only this category, or all of them again.
    pub(crate) fn pick_category(&mut self, category: Id) {
        let only = Some(category);
        // On another page nobody sees what is in the list, and wants to.
        self.query.category = if self.query.category == only && self.page == Page::Hunt {
            None
        } else {
            only
        };
        self.page = Page::Hunt;
        self.ask_list();
    }

    pub(crate) fn search_changed(&mut self) {
        self.search.text.clone_into(&mut self.query.search);
        self.ask_list();
    }

    /// Whoever changes what is chosen calls this. When the panel is about another one then, the
    /// core has to tell about that.
    pub(crate) fn watch(&mut self) {
        let id = self.selection.one(self.list.shown());
        if id == self.watching {
            return;
        }
        self.watching = id;
        if let Some(download) = self.watched() {
            self.moves.watch(download);
        }
        self.send(Msg::Watch { id });
    }

    /// Every window calls this before it draws. What passes by itself is the same in all of them,
    /// but the time that they give begins with each of them anew.
    pub(crate) fn poll(&mut self, _: f64, tx: &mut Tx) -> bool {
        self.poll_at(self.born.elapsed().as_secs_f64(), tx)
    }

    /// Takes in all that has come since the last frame. Whether a view has to run for it.
    pub(crate) fn poll_at(&mut self, now: f64, tx: &mut Tx) -> bool {
        let filled = self.core.settings.is_some();
        let (mut changed, mut stir) = (false, Stir::default());
        while let Some(incoming) = self.bridge.as_ref().and_then(Bridge::poll) {
            changed |= match incoming {
                Incoming::Event(event) => {
                    stir.hear(&event);
                    self.hear_for_tag(&event);
                    self.apply(event)
                }
                // At the end of a session the core may get to know of it first.
                Incoming::Died(_) if self.ending => false,
                Incoming::Died(dead) => {
                    self.stopped(dead);
                    stir.pass();
                    true
                }
                Incoming::Knock(knock) => {
                    self.knock(knock);
                    false
                }
                Incoming::Asked(call) => {
                    self.keyring.asked(call);
                    false
                }
                Incoming::Answered(call) => {
                    self.keyring.answered(call);
                    false
                }
                Incoming::Inside(number, files) => {
                    self.peeked(number, files);
                    true
                }
                Incoming::Found(number, files) => {
                    self.found_files(number, files);
                    true
                }
                Incoming::Leave => {
                    tx.quit();
                    false
                }
            };
        }
        self.let_in();
        self.tend_tag(tx);
        let toasts = if self.is_covered() {
            self.toasts.wait();
            (false, None)
        } else {
            self.toasts.pass(now)
        };
        let passed = [
            toasts,
            self.seals.pass(now),
            self.passing.pass(now),
            self.keyring.pass(now),
        ];
        let flows = self.moves.pass(now, self.core.pulse.running > 0);
        let next = passed.iter().filter_map(|(_, next)| *next).chain(flows);
        if let Some(next) = next.reduce(f64::min) {
            tx.wake_after(Duration::from_secs_f64((next - now).max(0.0)));
        }
        if passed.iter().any(|(turned, _)| *turned) {
            stir.pass();
            changed = true;
        }
        // The first list is simply there.
        if changed && filled && !self.passing.are_many() {
            stir.give(tx);
        }
        changed
    }

    /// The core is gone, and nothing runs any more.
    pub(crate) fn stopped(&mut self, dead: Dead) {
        self.dead = Some(dead);
        self.keyring = Keyring::default();
        self.asked.clear();
        self.apply(Event::Pulse(Pulse::default()));
        self.apply(Event::Countdown(None));
    }

    /// Downloads that are new or changed, and those that are not there any more.
    fn take_in(&mut self, changed: Vec<Download>, gone: Vec<Id>) {
        let ids: Vec<Id> = changed.iter().map(|download| download.id).collect();
        let ends = ends(&self.core.downloads, &changed);
        self.moves.forget(&gone);
        self.leaves(&gone);
        // Two microseconds for ten thousand of them.
        let before = self.list.shown().to_vec();
        self.list.remove(&gone);
        self.core.apply(Event::Downloads { changed, gone });
        let units = self.units();
        let changed: Vec<Arc<Download>> = ids
            .iter()
            .filter_map(|id| self.core.downloads.get(id).cloned())
            .collect();
        self.list.put(changed.iter().map(|download| &**download));
        for download in &changed {
            self.moves.change(download, units);
        }
        self.keep_chosen(&before);
        self.passing.start(&before, self.list.shown());
        self.seals.press(&ends.finished);
        self.announce(&ends);
    }

    /// Takes in what the core says. Whether a view has to run for it.
    pub(crate) fn apply(&mut self, event: Event) -> bool {
        match event {
            Event::Pulse(pulse) => {
                let was = self.core.pulse.clone();
                self.core.apply(Event::Pulse(pulse));
                let now = Arc::clone(&self.core.pulse);
                let units = self.units();
                self.moves.pulse(&now, &self.core.downloads, units);
                if now.running == 0 {
                    self.desk.nothing_runs();
                }
                let other = (was.running, was.waiting) != (now.running, now.waiting);
                if other {
                    self.stay_awake();
                }
                other
            }
            Event::Detail(detail) => {
                // One that was on its way while another was chosen.
                if self.watching == Some(detail.id) {
                    self.moves.detail(&detail);
                }
                let same = |old: &Arc<_>| -> bool {
                    let old: &bloodlust_link::protocol::Detail = old;
                    old.id == detail.id && old.log == detail.log
                };
                let quiet = self.core.detail.as_ref().is_some_and(same);
                self.core.apply(Event::Detail(detail));
                !quiet
            }
            Event::Qualities { number, all } => {
                if let Some(answer) = self.asked.remove(&number) {
                    answer.send(all);
                }
                false
            }
            Event::Omen(Omen::Finished { id, name }) => {
                let file = self.finished_after_all(id, &name);
                self.tell_origins(file.into_iter().collect());
                false
            }
            Event::Downloads { changed, gone } => {
                // Menus and questions stay about what they were opened for.
                self.menu = self.menu.take().and_then(|menu| menu.without(&gone));
                self.ask = self.ask.take().and_then(|ask| ask.without(&gone));
                self.take_in(changed, gone);
                true
            }
            Event::Order(order) => {
                let before = self.list.shown().to_vec();
                self.core.apply(Event::Order(order));
                self.list.order(&self.core.order);
                self.passing.start(&before, self.list.shown());
                true
            }
            Event::Update(update) => {
                self.tell_newer(&update);
                self.core.apply(Event::Update(update));
                true
            }
            // The answer to what has been changed once more since.
            Event::Settings(settings) if self.told.is_old(&settings) => false,
            Event::Settings(settings) => {
                let (old, before) = (self.core.settings.clone(), self.units());
                self.core.apply(Event::Settings(settings));
                self.rewrite_texts(before);
                self.settle(old.as_deref());
                let pulse = Arc::clone(&self.core.pulse);
                let units = self.units();
                self.moves.rewrite(&pulse, &self.core.downloads, units);
                true
            }
            Event::Queues(queues) => {
                let before = Arc::clone(&self.core.queues);
                self.core.apply(Event::Queues(queues));
                self.queues_changed(&before);
                true
            }
            Event::Draft(draft) => {
                self.core.apply(Event::Draft(draft));
                self.draft_changed();
                true
            }
            Event::Countdown(countdown) => {
                // Whoever it concerns has to see it.
                if countdown.is_some() {
                    window::show();
                }
                self.core.apply(Event::Countdown(countdown));
                true
            }
            other => {
                if let Some(Event::Notice(notice)) = self.core.apply(other) {
                    self.toasts.add(notice);
                }
                true
            }
        }
    }
}

impl State {
    /// The system hands over an address of ours that a page called.
    pub(crate) fn called(&mut self, address: &str, tx: &mut Tx) {
        window::show();
        let links = args::links_of_call(address);
        if !links.is_empty() {
            self.knock(Knock::Offer {
                offer: args::offer_of_page(links),
                queue: None,
                browser: false,
            });
            tx.request_poll();
        }
    }

    /// Asks first when a person ends it while something runs. The system is never held up.
    pub(crate) fn may_quit(&mut self, reason: QuitReason, _: &mut Tx) -> QuitResponse {
        self.leave_fields();
        // Not the pulse: the last one still counts what has just finished.
        let busy = self.list.total().of(Filter::Running) > 0;
        if reason != QuitReason::User || !busy || self.dead.is_some() {
            return QuitResponse::Quit;
        }
        window::show();
        let before = match self.ask.take() {
            // It was asked already.
            Some(Ask::Quit(before)) => before,
            before => before.map(Box::new),
        };
        self.ask = Some(Ask::Quit(before));
        QuitResponse::Defer
    }
}
