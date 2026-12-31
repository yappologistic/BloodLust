//! Those at the door: the browser, or another start of this program.

use bloodlust_host::door::Knock;
use bloodlust_link::protocol::{Msg, Queue};

use crate::app::State;
use crate::{args, window};

impl State {
    /// Somebody is at the door, and waits there until the core can answer.
    pub(crate) fn knock(&mut self, knock: Knock) {
        // A person who has sent a link sees here why nothing comes of it.
        if matches!(knock, Knock::Show) || (is_for_core(&knock) && self.dead.is_some()) {
            window::show();
        }
        self.knocks.push(knock);
    }

    /// Somebody at the door: the browser, or another start of this program.
    fn answer(&mut self, knock: Knock) {
        match knock {
            Knock::Offer {
                mut offer,
                queue,
                browser,
            } => {
                if browser {
                    let settings = self.core.settings.as_ref();
                    offer.quiet = settings.is_some_and(|settings| settings.browser.quiet);
                }
                if let Some(name) = queue {
                    let own = |queue: &&Queue| args::is_name(&queue.name, &name);
                    offer.queue = self.core.queues.iter().find(own).map(|queue| queue.id);
                    // Nothing starts outside of the queue that it was meant for, so there is a
                    // question first.
                    if offer.queue.is_none() {
                        offer.quiet = false;
                        self.missed = Some(name);
                    }
                }
                if !offer.quiet && browser {
                    self.ask_for_browser();
                } else if !offer.quiet {
                    self.ask_in_window();
                }
                self.send(Msg::Offer(offer));
            }
            Knock::Pause(ids) if ids.is_empty() => self.send(Msg::PauseAll),
            Knock::Pause(ids) => self.send(Msg::Pause { ids }),
            Knock::Resume(ids) if ids.is_empty() => self.send(Msg::ResumeAll),
            Knock::Resume(ids) => self.send(Msg::Resume { ids }),
            // It was shown as it came.
            Knock::Show => {}
            Knock::Queues(answer) => {
                let names = self.core.queues.iter().map(|own| own.name.clone());
                answer.send(names.collect());
            }
            Knock::Qualities(link, answer) => {
                // Without the core nobody can tell, and the browser hears so when this is dropped.
                if self.dead.is_none() {
                    self.questions += 1;
                    self.asked.insert(self.questions, answer);
                    let number = self.questions;
                    self.send(Msg::AskQualities { number, link });
                }
            }
            Knock::Downloads(answer) => {
                let all = self
                    .core
                    .order
                    .iter()
                    .filter_map(|id| self.core.downloads.get(id));
                answer.send(all.map(|download| (**download).clone()).collect());
            }
        }
    }

    /// Answers all that can be answered now.
    pub(crate) fn let_in(&mut self) {
        // Until the settings are there nobody knows the name of a queue. What the core has to do
        // waits until there is one, and what is in the list is known without it.
        if self.core.settings.is_some() {
            let dead = self.dead.is_some();
            let (wait, now) = std::mem::take(&mut self.knocks)
                .into_iter()
                .partition(|knock| dead && is_for_core(knock));
            self.knocks = wait;
            for knock in now {
                self.answer(knock);
            }
        }
    }
}

/// Whether the core has to do something about it that a person waits to see.
fn is_for_core(knock: &Knock) -> bool {
    !matches!(
        knock,
        Knock::Show | Knock::Downloads(_) | Knock::Queues(_) | Knock::Qualities(..)
    )
}
