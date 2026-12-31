//! The dialog for new links. It comes filled in, so that Enter is all it needs.

use bloodlust_art::widgets::{
    Button, Dialog, Field, Line, Segment, below, beside, checkbox, line, segments, select, spinner,
    stepper, uncut, words,
};
use bloodlust_art::{Breadth, Look, Sign, sign, space, type_};
use bloodlust_link::protocol::{Draft, DraftEdit, DraftItem, Duplicates, Id, Kind, Msg, Start};
use rune::{El, FileDialogOptions, FileDialogResult, ScrollSpec, Tx};

use super::edit::Wrong;
use super::{MOST_CONNECTIONS, named, pair};
use crate::app::{self, State};
use crate::args;
use crate::dropped::open_links;
use crate::figures;
use crate::menu;
use crate::offer::{Form, NAME};
use crate::peek;
use crate::rail::sign_named;

const KEY: &str = "offer";
/// Rows that are seen at once of many links.
const SEEN: usize = 6;
pub(crate) fn dialog(state: &State, look: &Look) -> Option<El> {
    let draft = state.core.draft.as_deref()?;
    let form = state.form.as_ref()?;
    let title = match &*draft.items {
        [] => "Add links".to_owned(),
        [_] => "Add a link".to_owned(),
        many => format!("Add {} links", figures::grouped(many.len())),
    };
    let ready = state.can_accept();
    let cancel =
        Button::quiet(look, "offer/cancel", "Cancel").on_press(|state: &mut State| close(state));
    let later = Button::plain(look, "offer/later", "Add for later")
        .disabled(!ready)
        .on_press(|state: &mut State| state.accept(Start::Later));
    let now = Button::main(look, "offer/now", "Download")
        .disabled(!ready)
        .on_press(|state: &mut State| state.accept(Start::Now));
    // With links in it nothing has to be written, and Enter is enough.
    let now = if draft.items.is_empty() {
        now
    } else {
        now.autofocus()
    };
    let body = body(state, look, draft, form);
    let room = room(state, look, draft);
    // Beside three buttons it needs a window that is not narrow.
    let (body, beside_them) = if look.breadth() == Breadth::Narrow {
        (body.child(room.key("offer/room")), rune::el().grow(1.0))
    } else {
        (body, room)
    };
    let dialog =
        Dialog::new(look, KEY, title)
            .wide()
            .body(body)
            .foot([beside_them, cancel, later, now]);
    Some(dialog.el(|state: &mut State, _: &mut Tx| close(state)))
}

fn close(state: &mut State) {
    state.menu = None;
    state.send(Msg::CloseDraft);
}

fn body(state: &State, look: &Look, draft: &Draft, form: &Form) -> El {
    let theme = &look.theme;
    let single = draft.items.len() == 1;
    let links = Field::new(look, "offer/links", &form.links.edit, "Links, one per line")
        .placeholder("Paste links here, one per line")
        .lines(if single { 1 } else { 3 })
        .invalid(draft.items.is_empty() && !draft.problem.is_empty())
        .el(|input| {
            let input = input
                .on_edit_opt(|state: &mut State| Some(&mut state.form.as_mut()?.links.edit))
                .on_input_change(|state: &mut State, _| state.links_typed())
                .on_submit(|state: &mut State, _| state.accept(Start::Now));
            if draft.items.is_empty() {
                input.autofocus()
            } else {
                input
            }
        });
    let problem = form.unread.as_deref().unwrap_or(&draft.problem);
    let hint = if problem.is_empty() {
        words(
            "Use [01-20] in a link to add twenty at once.",
            type_::SECOND,
            theme.ink_faint,
        )
    } else {
        words(problem, type_::SECOND, theme.wound)
    };
    let twins = draft
        .items
        .iter()
        .any(|item| item.chosen && (item.twin.is_some() || item.taken));
    below(space::WIDE)
        .w_full()
        .child(below(space::TIGHT).child(links).child(hint))
        .children(match &*draft.items {
            [] => {
                let open = Button::quiet(look, "offer/file", "Open a file with links");
                let open = open.with(Sign::Folder).on_press(open_links);
                Some(rune::row().ml(-space::GAP).child(open))
            }
            [only] => Some(one(state, look, form, only)),
            many => Some(list(look, draft, many)),
        })
        // What comes and goes would else change places with what is behind it.
        .children(twins.then(|| duplicates(look, draft).key("offer/twins")))
        .child(place(state, look, draft, form).key("offer/place"))
        .child(more(state, look, draft, form).key("offer/rarer"))
}

fn one(state: &State, look: &Look, form: &Form, item: &DraftItem) -> El {
    let name = name_field(look, form);
    let about = beside(space::SNUG)
        .h(space::LINE)
        .child(sign(sign_of(state, item), 20.0, look.theme.ink_soft))
        .child(known(state, look, item).grow(1.0))
        .children(quality(state, look, item));
    below(space::TIGHT)
        .key("offer/one")
        .child(named(look, "Name", name))
        .child(about)
        .children(peek::view(state, look, item))
}

fn name_field(look: &Look, form: &Form) -> El {
    Field::new(look, NAME, &form.name.edit, "Name of the file").el(|input| {
        input
            .on_edit_opt(|state: &mut State| Some(&mut state.form.as_mut()?.name.edit))
            .on_input_change(|state: &mut State, _| state.name_typed())
            .on_submit(|state: &mut State, _| state.accept(Start::Now))
            .on_focus_change(|state: &mut State, on, _: &mut Tx| {
                if !on {
                    state.name_left();
                }
            })
    })
}

/// What the server said about a link. One answer takes the place of another at once, or their words
/// would be read through each other.
pub(crate) fn known(state: &State, look: &Look, item: &DraftItem) -> El {
    let own = answer(state, look, item).grow(1.0).min_w(0.0);
    rune::row().min_w(0.0).instant_changes().child(own)
}

fn answer(state: &State, look: &Look, item: &DraftItem) -> El {
    let theme = &look.theme;
    if let Some(fault) = &item.fault {
        return line(&*fault.title, type_::SECOND, theme.wound).help(&*fault.hint);
    }
    if item.looking {
        return beside(space::SNUG)
            .child(spinner(look, 14.0, theme.ink_soft))
            .child(line(
                "Contacting the server",
                type_::SECOND,
                theme.ink_faint,
            ));
    }
    let size = item.size.map_or_else(
        || "Unknown size".to_owned(),
        |size| state.units().size(size),
    );
    let note = if item.twin.is_some() {
        ", already in the list"
    } else if item.taken {
        ", a file with this name is there"
    } else if item.resumable == Some(false) {
        ", cannot be resumed"
    } else {
        ""
    };
    line(format!("{size}{note}"), type_::SECOND, theme.ink_soft)
}

fn quality(state: &State, look: &Look, item: &DraftItem) -> Option<El> {
    if item.variants.len() < 2 {
        return None;
    }
    let own = app::Menu::Quality(item.key);
    let open = state.menu.as_ref() == Some(&own);
    let key = format!("offer/quality/{}", item.key);
    let shown = at(&item.variants, item.variant).map_or("", |variant| variant);
    let slot = select(look, &key, "Quality", shown, open)
        .w(QUALITY)
        .shrink_by(0.0)
        .on_press(menu::opens(own, &key));
    let item_key = item.key;
    let menu = open.then(|| {
        let lines = item.variants.iter().zip(0..);
        let lines = lines.map(|(own, at)| Line::new(own).checked(at == item.variant));
        menu::under(state, look, &key, lines, move |state, at| {
            let variant = u32::try_from(at).unwrap_or(0);
            state.edit_draft(DraftEdit::Variant {
                key: item_key,
                variant,
            });
        })
    });
    Some(rune::el().shrink_by(0.0).child(slot).children(menu))
}

const QUALITY: f32 = 216.0;

fn at(all: &[String], at: u32) -> Option<&String> {
    all.get(usize::try_from(at).ok()?)
}

fn sign_of(state: &State, item: &DraftItem) -> Sign {
    let own = state
        .core
        .categories
        .iter()
        .find(|own| Some(own.id) == item.category);
    match own {
        Some(category) => sign_named(&category.sign),
        None if item.kind == Kind::Stream || !item.variants.is_empty() => Sign::Film,
        None => Sign::Document,
    }
}

/// Many links: which of them, their names and what is known.
fn list(look: &Look, draft: &Draft, items: &[DraftItem]) -> El {
    let theme = &look.theme;
    let chosen = usize::try_from(draft.chosen).unwrap_or(0);
    let all = match chosen {
        0 => Some(false),
        _ if chosen >= items.len() => Some(true),
        _ => None,
    };
    let more = all != Some(true);
    let head = beside(space::SNUG)
        .h(space::LINE)
        .child(
            checkbox(look, "offer/all", "All of them", all)
                .on_press(move |state: &mut State| state.edit_draft(DraftEdit::ChooseAll(more))),
        )
        .child(rune::el().grow(1.0))
        .child(uncut(
            format!("{} chosen", figures::grouped(chosen)),
            type_::SECOND,
            theme.ink_soft,
        ));
    let keys: Vec<u32> = items.iter().map(|item| item.key).collect();
    let rows = rune::col()
        .w_full()
        .growth(look.motion.rows())
        .virtual_rows(
            items.len(),
            space::LINE,
            move |_: &State, at| format!("link/{}", keys.get(at).copied().unwrap_or(0)).into(),
            |state: &State, at| {
                let look = state.look();
                let draft = state.core.draft.as_deref();
                let item = draft.and_then(|draft| draft.items.get(at));
                item.zip(state.form.as_ref())
                    .map_or_else(rune::el, |(item, form)| row(state, &look, form, item))
            },
        );
    #[expect(clippy::cast_precision_loss, reason = "a handful")]
    let high = items.len().min(SEEN) as f32 * space::LINE;
    let rows = below(0.0)
        .key("offer/list")
        .h(high)
        .scroll(ScrollSpec::default())
        .child(rows);
    below(0.0).key("offer/many").child(head).child(rows)
}

fn row(state: &State, look: &Look, form: &Form, item: &DraftItem) -> El {
    let theme = &look.theme;
    let (key, on) = (item.key, item.chosen);
    let ink = if on { theme.ink } else { theme.ink_faint };
    let name = if form.naming == Some(key) {
        name_field(look, form).grow(1.0).min_w(0.0)
    } else {
        line(&*item.name, type_::BODY, ink)
            .help_when_truncated(&*item.name)
            .grow(1.0)
            .min_w(0.0)
    };
    let narrow = look.breadth() == Breadth::Narrow;
    let quality = quality(state, look, item);
    // Where there is no room for both, what a person can choose is more than what is only told.
    let known = (!narrow || quality.is_none()).then(|| {
        known(state, look, item)
            .w(KNOWN)
            .shrink_by(0.0)
            .key("known")
    });
    let row = beside(space::SNUG)
        .w_full()
        .h(space::LINE)
        .hover_group()
        .child(
            checkbox(look, &format!("offer/link/{key}"), "", on)
                .label(format!("Add {}", item.name))
                .min_w(space::HALL)
                .on_press(move |state: &mut State| {
                    state.edit_draft(DraftEdit::Choose { key, on: !on });
                }),
        )
        .child(sign(sign_of(state, item), 18.0, ink))
        .child(name)
        // Before the others, so that these stay in their columns where there is none.
        .children(quality)
        .children((!narrow).then(|| {
            Button::sign(look, format!("offer/rename/{key}"), Sign::Edit, "Rename")
                .on_press(move |state: &mut State, tx: &mut Tx| state.name_link(key, tx))
        }))
        .children(known);
    look.motion.row(row)
}

/// The room for what is known of a link in a list.
const KNOWN: f32 = 150.0;

fn duplicates(look: &Look, draft: &Draft) -> El {
    const WAYS: [(Duplicates, &str); 4] = [
        (Duplicates::Number, "Keep both"),
        (Duplicates::Replace, "Replace"),
        (Duplicates::Refresh, "New link"),
        (Duplicates::Skip, "Skip"),
    ];
    let items = WAYS.map(|(_, words)| Segment::words(words));
    let now = WAYS
        .iter()
        .position(|(way, _)| *way == draft.duplicates)
        .unwrap_or(0);
    let ways = segments(
        look,
        "offer/duplicates",
        "Already in the list or folder",
        &items,
        now,
        |state: &mut State, at, _: &mut Tx| {
            if let Some((way, _)) = WAYS.get(at) {
                state.edit_draft(DraftEdit::Duplicates(*way));
            }
        },
    );
    named(look, "Existing files", ways)
}

/// Where they go: the folder, the queue and the category.
fn place(state: &State, look: &Look, draft: &Draft, form: &Form) -> El {
    let usual = match &*draft.items {
        [only] => &*only.folder,
        _ => "Each into its own category",
    };
    let browse = Button::sign(look, "offer/browse", Sign::Folder, "Choose a folder")
        .on_iron()
        .on_press(|_: &mut State, tx: &mut Tx| {
            tx.open_folder(
                FileDialogOptions::new(),
                |state: &mut State, answer: FileDialogResult, _| {
                    if let Ok(Some(folder)) = answer {
                        let folder = folder.to_string_lossy().into_owned();
                        state.edit_draft(DraftEdit::Folder(Some(folder)));
                    }
                },
            );
        });
    let folder = Field::new(look, "offer/folder", &form.folder.edit, "Folder")
        .placeholder(usual)
        .trailing(browse)
        .el(|input| {
            input
                .on_edit_opt(|state: &mut State| Some(&mut state.form.as_mut()?.folder.edit))
                .on_input_change(|state: &mut State, _| state.folder_typed())
                .on_submit(|state: &mut State, _| state.accept(Start::Now))
        });
    let queue = pick(
        state,
        look,
        &Pick {
            key: "offer/queue",
            label: "Queue",
            menu: app::Menu::OfferQueue,
            none: "None",
            now: draft.queue,
            all: state
                .core
                .queues
                .iter()
                .map(|own| (own.id, own.name.clone()))
                .collect(),
        },
        DraftEdit::Queue,
    );
    let category = pick(
        state,
        look,
        &Pick {
            key: "offer/category",
            label: "Category",
            menu: app::Menu::OfferCategory,
            none: "By file type",
            now: draft.category,
            all: state
                .core
                .categories
                .iter()
                .map(|own| (own.id, own.name.clone()))
                .collect(),
        },
        DraftEdit::Category,
    );
    below(space::GAP)
        .child(named(look, "Folder", folder))
        .child(pair([
            named(look, "Queue", queue),
            named(look, "Category", category),
        ]))
}

/// One of the queues or categories, or none.
struct Pick {
    key: &'static str,
    label: &'static str,
    menu: app::Menu,
    none: &'static str,
    now: Option<Id>,
    all: Vec<(Id, String)>,
}

fn pick(state: &State, look: &Look, own: &Pick, edit: fn(Option<Id>) -> DraftEdit) -> El {
    let open = state.menu.as_ref() == Some(&own.menu);
    let shown = own.all.iter().find(|(id, _)| Some(*id) == own.now);
    let shown = shown.map_or(own.none, |(_, name)| name);
    let slot = select(look, own.key, own.label, shown, open)
        .w_full()
        .on_press(menu::opens(own.menu.clone(), own.key));
    let menu = open.then(|| {
        let none = Line::new(own.none).checked(own.now.is_none());
        let all = own.all.iter();
        let all = all.map(|(id, name)| Line::new(name).checked(Some(*id) == own.now));
        let ids: Vec<Id> = own.all.iter().map(|(id, _)| *id).collect();
        menu::under(
            state,
            look,
            own.key,
            [none].into_iter().chain(all),
            move |state, at| {
                let id = at.checked_sub(1).and_then(|at| ids.get(at)).copied();
                state.edit_draft(edit(id));
            },
        )
    });
    rune::el().w_full().child(slot).children(menu)
}

/// The rarer things, behind a press.
fn more(state: &State, look: &Look, draft: &Draft, form: &Form) -> El {
    let toggle = Button::quiet(look, "offer/more", "More")
        .with(if form.more { Sign::Up } else { Sign::Down })
        .on_press(|state: &mut State| {
            if let Some(form) = &mut state.form {
                form.more = !form.more;
            }
        })
        .expanded(form.more);
    let all = below(space::GAP).child(rune::row().child(toggle));
    // What is wrong has to be seen.
    let wrong = state.wrong_in_form();
    if !form.more && wrong.is_none() {
        return all;
    }
    let usual = state
        .core
        .settings
        .as_ref()
        .map_or(1, |settings| settings.downloads.connections);
    let lanes = if draft.connections == 0 {
        usual
    } else {
        draft.connections
    };
    let connections = stepper(
        look,
        "offer/connections",
        "Connections for one file",
        lanes,
        &lanes.to_string(),
        [1, MOST_CONNECTIONS],
        |state: &mut State, lanes, _: &mut Tx| state.edit_draft(DraftEdit::Connections(lanes)),
    );
    let limit = Field::new(look, "offer/limit", &form.limit, "Speed limit")
        .placeholder("No limit, or e.g. 2 MB/s")
        .invalid(wrong == Some(Wrong::Limit))
        .el(|input| {
            input
                .on_edit_opt(|state: &mut State| Some(&mut state.form.as_mut()?.limit))
                .on_input_change(|state: &mut State, _| state.limit_typed())
        });
    let user = Field::new(look, "offer/user", &form.user.edit, "User name").el(|input| {
        input
            .on_edit_opt(|state: &mut State| Some(&mut state.form.as_mut()?.user.edit))
            .on_input_change(|state: &mut State, _| state.login_typed())
    });
    let password = Field::new(look, "offer/password", &form.password, "Password")
        .secret()
        .el(|input| {
            input
                .on_edit_opt(|state: &mut State| Some(&mut state.form.as_mut()?.password))
                .on_input_change(|state: &mut State, _| state.login_typed())
        });
    let checksum = (draft.items.len() == 1).then(|| {
        let field = Field::new(look, "offer/checksum", &form.checksum, "Checksum")
            .placeholder("MD5, SHA-1, SHA-256 or SHA-512, to check the file at the end")
            .invalid(state.wrong_in_form() == Some(Wrong::Checksum))
            .el(|input| {
                input
                    .on_edit_opt(|state: &mut State| Some(&mut state.form.as_mut()?.checksum))
                    .on_input_change(|state: &mut State, _| state.checksum_typed())
            });
        named(look, "Checksum", field)
    });
    all.child(pair([
        named(look, "Connections for one file", connections),
        named(look, "Speed limit", limit),
    ]))
    .child(pair([
        named(look, "User name", user),
        named(look, "Password", password),
    ]))
    .children(checksum)
}

/// The words for links that need more room than there is.
pub(crate) fn lack(state: &State, draft: &Draft) -> Option<String> {
    let free = draft.free.filter(|free| *free < draft.size)?;
    let units = state.units();
    let (size, free) = (units.size(draft.size), units.size(free));
    Some(format!("{size}, but only {free} free"))
}

/// How much it is, and whether there is room for it, or what is wrong.
fn room(state: &State, look: &Look, draft: &Draft) -> El {
    let theme = &look.theme;
    let units = state.units();
    let size = (draft.size > 0).then_some(draft.size);
    // Whoever has chosen another one knows it by then.
    let missed = state.missed.as_ref().filter(|_| draft.queue.is_none());
    let (told, ink) = match (size, draft.free) {
        _ if let Some(wrong) = state.wrong_in_form() => (wrong.words().to_owned(), theme.wound),
        _ if let Some(name) = missed => (args::no_queue(name), theme.wound),
        _ if let Some(lack) = lack(state, draft) => (lack, theme.wound),
        (Some(size), Some(free)) => (format!("{} free", units.part(size, free)), theme.ink_soft),
        (Some(size), None) => (units.size(size), theme.ink_soft),
        (None, Some(free)) => (format!("{} free", units.size(free)), theme.ink_soft),
        (None, None) => (String::new(), theme.ink_soft),
    };
    line(&*told, type_::SECOND, ink)
        .help_when_truncated(&*told)
        .grow(1.0)
        .min_w(0.0)
}
