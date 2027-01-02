//! Anchored popovers and the menus of a library's own page, built on
//! `morf_kit_overlay::action_menu_at`.

use morf::prelude::*;
use morf_kit::{Tokens, Type, container, label};
use morf_kit_overlay::{
    MenuItem, MenuPlace, action_menu_at, item, popup_scrim, popup_scrim_pressed, row_id,
};

use crate::controls::{control_chrome, control_emph, control_tone};
use crate::layout::{Response, a11y_button, activated};
use crate::tokens::{CONTROL, INSET, SPACE, TEXT, TIGHT, edges, with_kit};
use crate::ui::{Plane, TextSize, TextTone, down, entry, item as list_item, region, text};

/// Opens or closes the menu `id` on a `hit` of its trigger.
pub fn toggle_menu(open: &mut Option<String>, id: &str, hit: bool) -> bool {
    if hit {
        *open = (open.as_deref() != Some(id)).then(|| id.to_owned());
    }
    open.as_deref() == Some(id)
}

/// [`toggle_menu`] for a [`popup`], which Escape and a press outside close here.
pub fn toggle_popup(ui: &Ui, open: &mut Option<String>, id: &str, hit: bool) -> bool {
    if !hit && open.as_deref() == Some(id) && ui.dismissed(&[id, &format!("{id}-popup")]) {
        *open = None;
    }
    toggle_menu(open, id, hit)
}

/// Anchors `content` as an overlay popover below `anchor` using MORF 2's `Pin`.
#[must_use]
pub fn popup(anchor: &str, content: El) -> El {
    with_kit(|t| {
        container::popover(t, [content])
            .pad(TIGHT)
            .pin(Pin::to(anchor).below())
            .id(format!("{anchor}-popup"))
    })
}

fn columns(items: &[&str]) -> usize {
    let short = items.len() > 8 && items.iter().all(|i| i.chars().count() <= 4);
    if short { 4 } else { 1 }
}

fn row_face(ui: &mut Ui, id: Id, name: &str, selected: bool, centered: bool) -> El {
    let tone = control_tone(ui, id.as_str(), selected);
    let face = row![with_kit(|t| {
        label(t, name)
            .ty(Type::Label)
            .tone(tone)
            .el()
            .lines(1)
            .min_w(0)
    })]
    .align(Align::Center)
    .h(CONTROL)
    .when(centered, |e| {
        e.justify(Justify::Center).min_w(TEXT * 3.0 + SPACE * 2.0)
    })
    .when(!centered, |e| {
        e.pad(edges(0.0, SPACE, 0.0, SPACE))
            .min_w(TEXT * 16.0)
            .max_w(TEXT * 32.0)
    });
    control_chrome(ui, id, face, control_emph(selected), a11y_button(name))
}

fn choices(
    ui: &mut Ui,
    anchor: &str,
    items: &[&str],
    selected: Option<usize>,
) -> Vec<MenuItem<usize>> {
    let centered = columns(items) > 1;
    items
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let on = selected == Some(i);
            item(*name, i)
                .selected(on)
                .face(row_face(ui, row_id(anchor, i), name, on, centered))
        })
        .collect()
}

/// The menu of `anchor` while `*open`. Returns the index picked.
pub fn menu(
    ui: &mut Ui,
    open: &mut bool,
    anchor: &str,
    items: &[&str],
    selected: Option<usize>,
) -> Response<Option<usize>> {
    let rows = choices(ui, anchor, items, selected);
    let place = MenuPlace::default()
        .columns(columns(items))
        .max_height(TEXT * 38.0);
    let (el, changed) = with_kit(|t| action_menu_at(ui, t, anchor, place, open, rows));
    Response { changed, el }
}

// ---------------------------------------------------------------------------
// The effect picker
// ---------------------------------------------------------------------------

/// One effect a [`effect_picker`] offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectKind<'a> {
    pub name: &'a str,
    /// The heading it stands under while nothing is typed: `Dynamics`, `Space`.
    pub family: &'a str,
}

/// What an [`effect_picker`] keeps between frames. Open it with [`PickerState::show`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PickerState {
    pub open: bool,
    pub query: String,
    /// The lit row, counted from the top of the rows shown.
    pub cursor: usize,
    /// Set for the frame that opens the picker, which gives its field the focus.
    pub focus_pending: bool,
}

impl PickerState {
    /// Opens the picker with an empty query, its first row lit and its field focused.
    pub fn show(&mut self) {
        *self = Self {
            open: true,
            focus_pending: true,
            ..Self::default()
        };
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }
}

/// How well `kind` answers the lower-case word `word`, the best 0. `None` when it does not.
fn rank(kind: &EffectKind<'_>, word: &str) -> Option<u8> {
    let name = kind.name.to_lowercase();
    if name.starts_with(word) {
        return Some(0);
    }
    if name
        .split(|c: char| !c.is_alphanumeric())
        .any(|part| part.starts_with(word))
    {
        return Some(1);
    }
    if name.contains(word) {
        return Some(2);
    }
    if kind.family.to_lowercase().contains(word) {
        return Some(3);
    }
    // The letters of the word in order, with others between them: `cmp` finds `Compressor`.
    let mut letters = name.chars();
    word.chars().all(|c| letters.any(|l| l == c)).then_some(4)
}

/// The places in `kinds` of the rows `query` leaves, in the order they show: by family while it is
/// empty, else the best match first. Every word of the query must match.
fn matches(kinds: &[EffectKind<'_>], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        let mut families: Vec<&str> = Vec::new();
        for kind in kinds {
            if !families.contains(&kind.family) {
                families.push(kind.family);
            }
        }
        return families
            .into_iter()
            .flat_map(|family| {
                let of = move |(_, kind): &(usize, &EffectKind<'_>)| kind.family == family;
                kinds.iter().enumerate().filter(of).map(|(i, _)| i)
            })
            .collect();
    }
    let mut found: Vec<(u8, usize)> = kinds
        .iter()
        .enumerate()
        .filter_map(|(i, kind)| {
            let ranks: Option<Vec<u8>> = words.iter().map(|word| rank(kind, word)).collect();
            Some((ranks?.into_iter().max()?, i))
        })
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(_, i)| i).collect()
}

/// Where the pointer last stood, so that only a move of it takes the lit row from the arrow keys.
#[derive(Default)]
struct Pointed(Option<Vec2>);

/// Keeps the row `row` of the scrolled `list` in view.
fn reveal(ui: &mut Ui, list: &str, row: &str) {
    let (Some(view), Some(r)) = (ui.rect(list), ui.rect(row)) else {
        return;
    };
    let over = (r.y + r.h - view.y - view.h).max(0.0);
    let under = (view.y - r.y).max(0.0);
    if over > 0.0 || under > 0.0 {
        let at = ui.scroll_y(list);
        ui.set_scroll_y(list, at + over - under);
    }
}

/// The searchable list of effects under `anchor`: type to filter, `Up` and `Down` to move, `Enter` or
/// a press to pick, `Escape` or a press outside to leave.
///
/// Returns the place in `kinds` of the effect picked, on the one frame it is, and closes `st` with it.
/// The element floats over the window, so it can stand anywhere in the tree; closed, it is empty.
pub fn effect_picker(
    ui: &mut Ui,
    t: &Tokens,
    anchor: &str,
    st: &mut PickerState,
    kinds: &[EffectKind<'_>],
) -> (El, Option<usize>) {
    let closed = || row([]).overlay();
    if !st.open {
        return (closed(), None);
    }
    let popup_id = format!("{anchor}-popup");
    let (field_id, list_id) = (format!("{popup_id}-search"), format!("{popup_id}-list"));
    let row_id = |kind: usize| format!("{popup_id}-{kind}");

    // The Enter that pressed the anchor is still down on the frame that opens the picker.
    let opening = std::mem::take(&mut st.focus_pending);
    if opening {
        ui.focus(&field_id);
        let at = ui.last_pointer();
        *ui.local::<Pointed>(&popup_id) = Pointed(at);
    }
    let pressed = |key: Key| ui.keys().iter().filter(|k| k.key == key).count();
    let (up, downs, escape) = (
        pressed(Key::Up),
        pressed(Key::Down),
        pressed(Key::Escape) > 0,
    );
    if !opening && (escape || popup_scrim_pressed(ui, popup_id.as_str())) {
        st.close();
        return (closed(), None);
    }

    let field = entry(ui, t, &field_id, "Search effects", &mut st.query);
    if field.changed {
        st.cursor = 0;
    }
    let shown = matches(kinds, &st.query);
    let last = shown.len().saturating_sub(1);
    let pointer = ui.last_pointer();
    let moved = std::mem::replace(&mut ui.local::<Pointed>(&popup_id).0, pointer) != pointer;
    if moved && let Some(at) = shown.iter().position(|&i| ui.hovered(row_id(i))) {
        st.cursor = at;
    }
    // From the last row down is the first one, and the other way round.
    let rows = shown.len().max(1);
    st.cursor = (st.cursor.min(last) + downs + rows - up % rows) % rows;
    let lit = shown.get(st.cursor).copied();
    if up + downs > 0
        && let Some(kind) = lit
    {
        reveal(ui, &list_id, &row_id(kind));
    }
    let entered = lit.filter(|_| field.submitted && !opening);
    let picked = shown
        .iter()
        .copied()
        .find(|&i| activated(ui, row_id(i)))
        .or(entered);
    if picked.is_some() {
        st.close();
        return (closed(), picked);
    }

    let grouped = st.query.trim().is_empty();
    let quiet = |s: &str| text(t, s, TextSize::Caption, TextTone::Secondary);
    let mut list: Vec<El> = Vec::with_capacity(shown.len() + 8);
    let mut under = None;
    for (at, kind) in shown.iter().filter_map(|&i| Some((i, kinds.get(i)?))) {
        if grouped && under != Some(kind.family) {
            if under.is_some() {
                list.push(morf_kit::rule(t).shrink(0));
            }
            under = Some(kind.family);
            let heading = row([quiet(kind.family)])
                .align(Align::Center)
                .pad((INSET, 0.0))
                .h(CONTROL);
            list.push(heading.shrink(0));
        }
        let name = text(t, kind.name, TextSize::Body, TextTone::Primary);
        let end = if grouped { row([]) } else { quiet(kind.family) };
        let is_lit = lit == Some(at);
        let el = list_item(t, &row_id(at), is_lit, None, name, end);
        let el = if is_lit { crate::ui::framed(t, el) } else { el };
        list.push(el.control(A11y::new(kind.name, "option")));
    }
    if list.is_empty() {
        let none = row([quiet("No effect matches")])
            .align(Align::Center)
            .pad((INSET, 0.0));
        list.push(none.h(CONTROL));
    }
    let list = col(list)
        .align(Align::Stretch)
        .max_h(TEXT * 30.0)
        .scroll_y()
        .id(&list_id);
    let search = row([field.el.grow(1.0).min_w(0)]).pad(TIGHT);
    // The search field takes all the room it gets, so the list needs a width of its own.
    let body = region(t, Plane::Popup, down(t, [search, list]))
        .w(TEXT * 20.0)
        .pin(Pin::to(anchor).below())
        .id(&popup_id);
    (popup_scrim(popup_id.as_str(), body), None)
}

#[cfg(test)]
mod tests {
    use morf_kit::testing::{Host, centre};

    use super::*;
    use crate::tokens::Look;

    const KINDS: [EffectKind<'static>; 6] = [
        EffectKind {
            name: "LP Filter",
            family: "Filter",
        },
        EffectKind {
            name: "Compressor",
            family: "Dynamics",
        },
        EffectKind {
            name: "Bus Compressor",
            family: "Dynamics",
        },
        EffectKind {
            name: "Formant Filter",
            family: "Filter",
        },
        EffectKind {
            name: "Convolution",
            family: "Space",
        },
        EffectKind {
            name: "Plate Reverb",
            family: "Space",
        },
    ];

    fn names(query: &str) -> Vec<&'static str> {
        matches(&KINDS, query)
            .iter()
            .map(|&i| KINDS[i].name)
            .collect()
    }

    #[test]
    fn an_empty_query_groups_by_family_and_a_query_ranks_the_closest_first() {
        assert_eq!(matches(&KINDS, "  "), [0, 3, 1, 2, 4, 5]);
        assert_eq!(names("comp"), ["Compressor", "Bus Compressor"]);
        assert_eq!(names("FILTER"), ["LP Filter", "Formant Filter"]);
        assert_eq!(names("cnv"), ["Convolution"], "letters in order");
        assert_eq!(names("space"), ["Convolution", "Plate Reverb"], "a family");
        assert_eq!(names("bus comp"), ["Bus Compressor"], "every word");
        assert!(names("zz").is_empty());
    }

    struct Rig {
        host: Host,
        st: PickerState,
        picked: Vec<usize>,
    }

    impl Rig {
        fn new() -> Self {
            let host = Host::sized((400.0, 500.0), &mut |_| row([]));
            let mut rig = Self {
                host,
                st: PickerState::default(),
                picked: Vec::new(),
            };
            Look::GRAPHITE.sync(&mut rig.host.bench.ui);
            rig.st.show();
            rig.step(|host, build| host.wait(0.05, build));
            rig
        }

        fn step(&mut self, act: impl FnOnce(&mut Host, &mut dyn FnMut(&mut Ui) -> El)) {
            let t = Look::GRAPHITE.kit();
            let (st, picked) = (&mut self.st, &mut self.picked);
            act(&mut self.host, &mut |ui| {
                let (el, pick) = effect_picker(ui, &t, "add", st, &KINDS);
                picked.extend(pick);
                let add = row([]).w(CONTROL).h(CONTROL).id("add");
                stack([region(&t, Plane::Stage, add).full(), el])
                    .w(400.0)
                    .h(500.0)
            });
        }

        fn key(&mut self, key: Key) {
            self.step(|host, build| host.key(key, "", build));
        }

        fn type_text(&mut self, s: &str) {
            self.step(|host, build| host.type_text(s, build));
        }
    }

    #[test]
    fn it_opens_ready_to_type_and_enter_inserts_the_best_match() {
        let mut rig = Rig::new();
        let list = rig.host.bench.rect("add-popup");
        assert!(list.w < 400.0, "as wide as a menu, not as the window");
        rig.type_text("plate");
        assert_eq!(rig.st.query, "plate", "the field has the focus at once");
        rig.key(Key::Enter);
        assert_eq!(rig.picked, [5]);
        assert_eq!(rig.st, PickerState::default(), "closed and cleared");
    }

    #[test]
    fn arrows_walk_the_rows_shown_and_go_round() {
        let mut rig = Rig::new();
        rig.key(Key::Down);
        rig.key(Key::Enter);
        assert_eq!(rig.picked, [3], "the second row of the first family");

        let mut rig = Rig::new();
        rig.key(Key::Up);
        rig.key(Key::Enter);
        assert_eq!(rig.picked, [5], "up from the first row is the last");
    }

    #[test]
    fn typing_lights_the_first_row_again_and_no_match_inserts_nothing() {
        let mut rig = Rig::new();
        rig.key(Key::Down);
        rig.key(Key::Down);
        rig.type_text("comp");
        assert_eq!(rig.st.cursor, 0);
        rig.type_text("zzz");
        rig.key(Key::Down);
        rig.key(Key::Enter);
        assert!(rig.picked.is_empty() && rig.st.open);
    }

    #[test]
    fn a_press_on_a_row_picks_it_and_one_outside_or_escape_leaves() {
        let mut rig = Rig::new();
        let at = centre(rig.host.bench.rect("add-popup-4"));
        rig.step(|host, build| host.click(at, build));
        assert_eq!((rig.picked.as_slice(), rig.st.open), (&[4][..], false));

        let mut rig = Rig::new();
        rig.key(Key::Escape);
        assert!(!rig.st.open && rig.picked.is_empty());

        let mut rig = Rig::new();
        rig.step(|host, build| host.click(Vec2::new(390.0, 490.0), build));
        assert!(!rig.st.open && rig.picked.is_empty());
    }

    #[test]
    fn the_enter_that_opens_the_picker_does_not_pick() {
        let mut rig = Rig::new();
        rig.st.show();
        rig.key(Key::Enter);
        assert!(rig.st.open && rig.picked.is_empty());
    }
}
