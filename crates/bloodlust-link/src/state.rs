//! What the core last said, one section at a time.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::protocol::{
    Category, Countdown, Detail, Download, Draft, Event, Id, Pulse, Queue, Settings, Site, Update,
};

/// The last section of each kind. An event costs what it changes, whatever the length of the list.
///
/// Every download in `order` is in `downloads`, and the other way round.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The core's version, once it has answered.
    pub ready: Option<String>,
    pub downloads: HashMap<Id, Arc<Download>>,
    /// In the order of starting.
    pub order: Arc<Vec<Id>>,
    /// Its `done` is in the downloads as well.
    pub pulse: Arc<Pulse>,
    pub detail: Option<Arc<Detail>>,
    pub draft: Option<Arc<Draft>>,
    pub queues: Arc<Vec<Queue>>,
    pub categories: Arc<Vec<Category>>,
    pub sites: Arc<Vec<Site>>,
    /// `None` until the core has read them.
    pub settings: Option<Arc<Settings>>,
    pub countdown: Option<Countdown>,
    pub update: Arc<Update>,
}

impl State {
    /// Takes an event in, or gives back one that is no state: a notice, an omen, or work for the
    /// host.
    pub fn apply(&mut self, event: Event) -> Option<Event> {
        match event {
            Event::Ready { version } => self.ready = Some(version),
            Event::Downloads { changed, gone } => self.change(changed, gone),
            Event::Order(ids) => self.reorder(ids),
            Event::Pulse(pulse) => {
                for beat in &pulse.beats {
                    if let Some(download) = self.downloads.get_mut(&beat.id)
                        && download.done != beat.done
                    {
                        Arc::make_mut(download).done = beat.done;
                    }
                }
                self.pulse = Arc::new(pulse);
            }
            Event::Detail(detail) => self.detail = Some(Arc::new(detail)),
            Event::Draft(draft) => self.draft = draft.map(Arc::new),
            Event::Queues(queues) => self.queues = Arc::new(queues),
            Event::Categories(categories) => self.categories = Arc::new(categories),
            Event::Sites(sites) => self.sites = Arc::new(sites),
            Event::Settings(settings) => self.settings = Some(Arc::new(settings)),
            Event::Countdown(countdown) => self.countdown = countdown,
            Event::Update(update) => self.update = Arc::new(update),
            other @ (Event::Notice(_)
            | Event::Omen(_)
            | Event::Qualities { .. }
            | Event::Host { .. }
            | Event::Vein(_)) => {
                return Some(other);
            }
        }
        None
    }

    /// New ones go to the end of the order until the core says otherwise.
    fn change(&mut self, changed: Vec<Download>, gone: Vec<Id>) {
        let left: HashSet<Id> = gone
            .into_iter()
            .filter(|id| self.downloads.remove(id).is_some())
            .collect();
        if !left.is_empty() {
            Arc::make_mut(&mut self.order).retain(|id| !left.contains(id));
        }
        for download in changed {
            let id = download.id;
            if self.downloads.insert(id, Arc::new(download)).is_none() {
                Arc::make_mut(&mut self.order).push(id);
            }
        }
    }

    /// An order that names a download twice, leaves one out or knows one that is not there would
    /// show rows without content, so it is mended here.
    fn reorder(&mut self, ids: Vec<Id>) {
        let mut seen = HashSet::with_capacity(ids.len());
        let known = |id: &Id| self.downloads.contains_key(id);
        let mut order: Vec<Id> = ids
            .into_iter()
            .filter(|id| known(id) && seen.insert(*id))
            .collect();
        order.extend(self.order.iter().filter(|id| !seen.contains(id)));
        self.order = Arc::new(order);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Beat, Notice};

    fn download(id: Id, name: &str) -> Download {
        Download {
            id,
            name: name.into(),
            ..Download::default()
        }
    }

    fn change(changed: &[Id], gone: &[Id]) -> Event {
        Event::Downloads {
            changed: changed.iter().map(|id| download(*id, "a")).collect(),
            gone: gone.to_vec(),
        }
    }

    fn pulse(id: Id, done: u64) -> Event {
        let beat = Beat {
            id,
            done,
            ..Beat::default()
        };
        Event::Pulse(Pulse {
            beats: vec![beat],
            ..Pulse::default()
        })
    }

    #[test]
    fn a_pulse_moves_its_downloads_and_shares_the_others() {
        let mut state = State::default();
        assert_eq!(state.apply(change(&[1, 2], &[])), None);
        let before = state.clone();
        state.apply(pulse(2, 70));
        assert_eq!(state.downloads[&2].done, 70);
        assert_eq!(state.pulse.beats[0].done, 70);
        assert!(Arc::ptr_eq(&state.downloads[&1], &before.downloads[&1]));
        assert!(Arc::ptr_eq(&state.order, &before.order));
        assert_eq!(before.downloads[&2].done, 0);
        state.apply(pulse(9, 1));
        assert_eq!(state.downloads.len(), 2, "a beat of one that is gone");
    }

    #[test]
    fn an_event_replaces_only_its_section() {
        let mut state = State::default();
        let before = state.clone();
        let draft = Draft {
            text: "https://example.org".into(),
            ..Draft::default()
        };
        state.apply(Event::Draft(Some(draft.clone())));
        assert_eq!(state.draft.as_deref(), Some(&draft));
        assert!(Arc::ptr_eq(&state.queues, &before.queues));
        state.apply(Event::Draft(None));
        assert_eq!(state, before);
    }

    #[test]
    fn what_is_no_state_comes_back() {
        let notice = Event::Notice(Notice {
            message: "Saved".into(),
            ..Notice::default()
        });
        assert_eq!(State::default().apply(notice.clone()), Some(notice));
    }

    /// Whatever the core sends, the order names every download once and nothing else, and a model
    /// that does it the slow way agrees.
    #[test]
    fn the_order_always_fits_the_downloads() {
        let mut seed = 0x9e37_79b9_u64;
        let mut pick = |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        let mut state = State::default();
        let mut model: Vec<Id> = Vec::new();
        for _ in 0..4000 {
            let ids: Vec<Id> = (0..pick(6)).map(|_| pick(12)).collect();
            match pick(3) {
                0 => {
                    state.apply(change(&ids, &[]));
                    for id in ids {
                        if !model.contains(&id) {
                            model.push(id);
                        }
                    }
                }
                1 => {
                    state.apply(change(&[], &ids));
                    model.retain(|id| !ids.contains(id));
                }
                _ => {
                    state.apply(Event::Order(ids.clone()));
                    let mut next: Vec<Id> = Vec::new();
                    for id in ids.iter().filter(|id| model.contains(id)).chain(&model) {
                        if !next.contains(id) {
                            next.push(*id);
                        }
                    }
                    model = next;
                }
            }
            assert_eq!(*state.order, model);
            let mut there: Vec<Id> = state.downloads.keys().copied().collect();
            there.sort_unstable();
            model.sort_unstable();
            assert_eq!(there, model);
            model.clone_from(&state.order);
        }
    }
}
