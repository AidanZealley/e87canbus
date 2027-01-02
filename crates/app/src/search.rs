//! One box that finds anything by its words: docs, messages, units, modules and investigations.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::PathBuf;

use cancraft_core::can::Bus;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_engine::{Investigation, State};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::command::{Command, CommandGroup, CommandItem, CommandState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{Icon, IndexPath, Sizable as _, WindowExt as _, h_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    Keystroke, ParentElement as _, Render, SharedString, Styled as _, StyledText, Window, actions,
    div, px,
};

use crate::car::{Part, module_node};
use crate::docs::Docs;
use crate::docs::library::Library;
use crate::investigations::words;
use crate::known::{Key, known};
use crate::live::Live;
use crate::look::{self, Look as _};
use crate::shell::{Place, module_icon, place_icon};
use crate::shortcut;

actions!(search, [ChooseInNewTab]);

/// The kit's own, which also gives the arrows and Enter their meaning.
const CONTEXT: &str = "Command";

/// Of each kind. More words narrow it down better than a longer list.
const SHOWN: usize = 5;

pub fn bind_keys(cx: &mut App) {
    let keys = [shortcut(
        "secondary-enter",
        ChooseInNewTab,
        Some(CONTEXT),
        cx,
    )];
    cx.bind_keys(keys);
}

/// Where a result leads.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Doc {
        page: PathBuf,
        /// Where in the page's text the words are.
        words: Range<usize>,
    },
    Message(Key),
    /// On the Car page.
    Part(Part),
    /// By name.
    Profile(String),
    Place(Place),
}

/// Someone chose a result.
pub struct Chosen {
    pub target: Target,
    pub new_tab: bool,
}

pub struct Search {
    live: Entity<Live>,
    docs: Entity<Docs>,
    /// The words, and which result is highlighted.
    command: Entity<CommandState>,
    /// What those words find.
    groups: Vec<Group>,
}

impl EventEmitter<Chosen> for Search {}

#[derive(Debug, PartialEq)]
struct Group {
    name: &'static str,
    icon: IconName,
    hits: Vec<Hit>,
    /// How many there are, shown or not.
    total: usize,
}

#[derive(Debug, Clone, PartialEq)]
struct Hit {
    text: String,
    /// What tells it from others like it.
    about: String,
    target: Target,
}

impl Search {
    pub fn new(
        live: Entity<Live>,
        docs: Entity<Docs>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            live,
            docs,
            command: cx.new(|cx| CommandState::new(window, cx)),
            groups: Vec::new(),
        }
    }

    /// Shows the box over whatever is on screen, empty.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        self.docs.update(cx, |docs, cx| docs.reload(window, cx));
        self.groups.clear();
        self.command.update(cx, |command, cx| {
            command.set_query("", window, cx);
            command.focus(window, cx);
        });
        let search = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .close_button(false)
                .p_0()
                .w(look::SEARCH)
                .margin_top(look::SEARCH_TOP)
                .child(search.clone())
        });
        cx.notify();
    }

    fn look_for(&mut self, text: &str, cx: &mut Context<Self>) {
        let live = self.live.read(cx);
        let trace = live.trace().read(cx).latest().clone();
        let heard = trace.rows.keys().copied();
        self.groups = find(text, self.docs.read(cx).library(), live.state(), heard);
        cx.notify();
    }

    fn choose(
        &mut self,
        index: IndexPath,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // No item is outside a group, so a section is a group.
        let group = self.groups.get(index.section);
        let Some(hit) = group.and_then(|group| group.hits.get(index.row)) else {
            return;
        };
        let target = hit.target.clone();
        // First, as closing gives the keyboard back to the page being left.
        window.close_dialog(cx);
        cx.emit(Chosen { target, new_tab });
    }
}

/// Everything that has every word, by kind.
fn find(
    text: &str,
    library: &Library,
    state: &State,
    heard: impl Iterator<Item = Key>,
) -> Vec<Group> {
    let wanted: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let has = |text: &[&str]| {
        let text = text.join(" ").to_lowercase();
        wanted.iter().all(|word| text.contains(word))
    };

    let docs = library.search(text).into_iter().map(|hit| Hit {
        text: hit.excerpt,
        about: hit.place,
        target: Target::Doc {
            page: hit.path,
            words: hit.range,
        },
    });

    let listed = state.messages.messages.iter().map(|it| (it.bus, it.id));
    let keys: BTreeSet<Key> = listed.chain(heard).collect();
    let messages = keys.into_iter().filter_map(|key| {
        let (bus, id) = key;
        let known = known(state, key);
        let name = known.map(|known| known.name(state));
        let sender = known.and_then(|known| known.sender(state));
        // As people write it, and as the `cancraft` command does.
        let id = format!("{id} on {}", bus.label());
        let written = format!("{}:{}", bus, key.1);
        let (name, sender) = (name.as_deref(), sender.as_deref().unwrap_or_default());
        has(&[name.unwrap_or_default(), &id, &written, sender]).then(|| Hit {
            text: name.unwrap_or("Unknown").into(),
            about: id,
            target: Target::Message(key),
        })
    });

    let units = state.units.units.iter().filter(|unit| has(&[&unit.name]));
    let units = units.map(|unit| {
        let buses: Vec<&str> = unit.buses.iter().copied().map(Bus::label).collect();
        Hit {
            text: unit.name.clone(),
            about: buses.join(", "),
            target: Target::Part(Part::Unit(unit.key.clone())),
        }
    });

    let modules = state.definitions.iter();
    let modules = modules
        .filter(|it| has(&[&it.name, &it.description]))
        .map(|it| Hit {
            text: it.name.clone(),
            about: it.description.clone(),
            target: Target::Place(Place::Module(ModuleAddress::Can(module_node(state, it)))),
        });

    let open = state
        .investigation
        .iter()
        .map(|Investigation { info, .. }| info);
    let investigations = open.chain(&state.investigations);
    let investigations = investigations
        .filter(|it| has(&[&it.title, &it.goal]))
        .map(|it| Hit {
            text: it.title.clone(),
            about: words::day(it),
            target: Target::Place(Place::Investigations),
        });

    let profiles = state.profiles.profiles.iter();
    let profiles = profiles.filter(|it| has(&[&it.name])).map(|it| Hit {
        text: it.name.clone(),
        about: "For a button pad".into(),
        target: Target::Profile(it.name.clone()),
    });

    let groups = [
        group("Messages", place_icon(&Place::Traffic), messages),
        group("Units", place_icon(&Place::Car), units),
        group("Modules", module_icon(), modules),
        group(
            "Investigations",
            place_icon(&Place::Investigations),
            investigations,
        ),
        group("Profiles", place_icon(&Place::Profiles), profiles),
        // Last, as they mention everything. Enter goes to the thing with that name.
        group("Docs", place_icon(&Place::Docs(None)), docs),
    ];
    groups.into_iter().flatten().collect()
}

fn group(name: &'static str, icon: IconName, found: impl Iterator<Item = Hit>) -> Option<Group> {
    let mut hits: Vec<Hit> = found.collect();
    let total = hits.len();
    hits.truncate(SHOWN);
    (total > 0).then_some(Group {
        name,
        icon,
        hits,
        total,
    })
}

/// Where the words are, in order and never overlapping.
fn places(text: &str, words: &str) -> Vec<Range<usize>> {
    // Only English letters change case, so the places are the same in both.
    let text = text.to_ascii_lowercase();
    let mut found: Vec<Range<usize>> = words
        .split_whitespace()
        .flat_map(|word| {
            let word = word.to_ascii_lowercase();
            let at: Vec<usize> = text.match_indices(&word).map(|(at, _)| at).collect();
            at.into_iter().map(move |at| at..at + word.len())
        })
        .collect();
    found.sort_by_key(|range| (range.start, range.end));
    found.dedup_by(|next, before| {
        let joins = next.start <= before.end;
        if joins {
            before.end = before.end.max(next.end);
        }
        joins
    });
    found
}

fn row(hit: &Hit, icon: &IconName, words: &str) -> CommandItem {
    let (icon, text, about) = (*icon, hit.text.clone(), hit.about.clone());
    let marked = places(&text, words);
    CommandItem::new()
        .label(format!("{text}, {about}"))
        .child(move |_, cx| {
            let palette = cx.palette();
            let marks = marked.iter().map(|range| {
                let mark = gpui_kit::HighlightStyle {
                    background_color: Some(palette.found()),
                    ..Default::default()
                };
                (range.clone(), mark)
            });
            h_flex()
                .w_full()
                .min_w_0()
                .gap_2p5()
                .child(
                    Icon::new(icon)
                        .small()
                        .flex_none()
                        .text_color(palette.quiet),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(StyledText::new(text.clone()).with_highlights(marks)),
                )
                .child(
                    div()
                        .flex_none()
                        .max_w(px(220.))
                        .truncate()
                        .text_color(palette.quiet)
                        .child(about.clone()),
                )
        })
}

fn hint(keys: impl IntoIterator<Item = Kbd>, text: &'static str) -> impl IntoElement {
    h_flex().gap_1().children(keys).child(text)
}

fn key(name: &'static str) -> Kbd {
    Kbd::new(Keystroke::parse(name).expect("it is a key"))
}

impl Render for Search {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let words = self.command.read(cx).query(cx);
        let groups = self.groups.iter().map(|group| {
            let name = match group.total {
                total if total > SHOWN => {
                    SharedString::from(format!("{}, {SHOWN} of {total}", group.name))
                }
                _ => group.name.into(),
            };
            let rows = group.hits.iter().map(|hit| row(hit, &group.icon, &words));
            CommandGroup::new().label(name).items(rows)
        });
        let empty = if words.trim().is_empty() {
            "Finds docs, messages, units, modules and investigations.".to_owned()
        } else {
            "Nothing found".to_owned()
        };
        let search = cx.entity().downgrade();
        let typed = search.clone();
        let command = groups.fold(Command::new(&self.command), Command::group);
        div()
            .id("search")
            .test_support()
            .on_action(cx.listener(|this, _: &ChooseInNewTab, window, cx| {
                if let Some(index) = this.command.read(cx).selected_index() {
                    this.choose(index, true, window, cx);
                }
            }))
            .child(
                command
                    .large()
                    .bordered(false)
                    .rounded(px(12.))
                    .max_h(px(440.))
                    // Found here already, by more than the words on the row.
                    .filterable(false)
                    .placeholder("Search everything")
                    .empty(move |_, _, cx| {
                        div()
                            .px_3()
                            .py_4()
                            .text_color(cx.palette().quiet)
                            .child(empty.clone())
                    })
                    .on_query(move |words, _, cx| {
                        let _ = typed.update(cx, |this, cx| this.look_for(words, cx));
                    })
                    .on_confirm(move |index, window, cx| {
                        let _ = search.update(cx, |this, cx| this.choose(index, false, window, cx));
                    })
                    .footer(|_, window, cx| {
                        let new_tab =
                            Kbd::binding_for_action(&ChooseInNewTab, Some(CONTEXT), window);
                        h_flex()
                            .h(look::BAR)
                            .px_4()
                            .gap_4()
                            .border_t_1()
                            .border_color(cx.palette().line)
                            .text_xs()
                            .text_color(cx.palette().quiet)
                            .child(hint([key("up"), key("down")], "Move"))
                            .child(hint([key("enter")], "Open"))
                            .child(hint(new_tab, "Open in a new tab"))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use cancraft_core::can::CanId;
    use cancraft_core::catalogue::{Messages, Units};
    use cancraft_engine::InvestigationInfo;

    use super::*;

    fn found(text: &str) -> Vec<(&'static str, Vec<String>)> {
        let messages = "[[message]]\nbus = \"kcan\"\nid = \"0x316\"\nname = \"DTC button\"\n\
                        sender = \"jbe\"\nconfidence = \"reported\"\n";
        let units = "[[unit]]\nkey = \"jbe\"\nname = \"Junction box\"\nbuses = [\"kcan\"]\n\
                     address = 0\n";
        let state = State {
            messages: Messages::parse(messages).unwrap(),
            units: Units::parse(units).unwrap(),
            investigations: vec![InvestigationInfo {
                name: "2027-01-02-lights".into(),
                title: "Lights".into(),
                goal: "Which button dims them".into(),
                started_us: 0,
                ended_us: None,
                car: cancraft_engine::CarKind::Real,
            }],
            ..State::default()
        };
        let heard = [(Bus::Fcan, CanId::new(0x0C4))];
        let groups = find(text, &Library::default(), &state, heard.into_iter());
        groups
            .into_iter()
            .map(|group| {
                let hits = group.hits.into_iter().map(|hit| hit.text).collect();
                (group.name, hits)
            })
            .collect()
    }

    #[test]
    fn each_kind_is_found_by_what_it_is_known_by() {
        let hits = |texts: &[&str]| texts.iter().map(|it| (*it).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            found("BUTTON"),
            [
                ("Messages", hits(&["DTC button"])),
                ("Investigations", hits(&["Lights"]))
            ]
        );
        // Every word has to be there, wherever it is.
        assert_eq!(found("button 316"), [("Messages", hits(&["DTC button"]))]);
        assert_eq!(found("kcan:0x316"), [("Messages", hits(&["DTC button"]))]);
        // A sender's messages come with the sender.
        assert_eq!(
            found("junction"),
            [
                ("Messages", hits(&["DTC button"])),
                ("Units", hits(&["Junction box"]))
            ]
        );
        // An id nobody has named can still be looked up.
        assert_eq!(found("0c4"), [("Messages", hits(&["Unknown"]))]);
        assert!(found("nothing like this").is_empty());
        assert!(found(" ").is_empty());
    }

    #[test]
    fn a_long_list_says_how_much_is_hidden() {
        let hit = Hit {
            text: String::new(),
            about: String::new(),
            target: Target::Place(Place::Car),
        };
        let group = group("Docs", IconName::BookOpen, vec![hit; 12].into_iter()).unwrap();
        assert_eq!((group.hits.len(), group.total), (SHOWN, 12));
    }

    #[test]
    fn the_real_docs_are_searched() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let library = Library::read(&project).unwrap();
        let groups = find(
            "terminator",
            &library,
            &State::default(),
            std::iter::empty(),
        );
        assert_eq!(groups[0].name, "Docs");
        assert!(matches!(groups[0].hits[0].target, Target::Doc { .. }));
    }

    #[test]
    fn marks_never_overlap() {
        assert_eq!(places("The DTC button", "button dtc"), [4..7, 8..14]);
        assert_eq!(places("button", "butt tton").first(), Some(&(0..6)));
        assert!(places("button", "x").is_empty());
    }
}
