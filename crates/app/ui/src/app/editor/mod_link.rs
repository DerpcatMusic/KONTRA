//! Pull a modulator onto a parameter, on any page of the editor.
//!
//! [`source`] is a modulator's handle and [`target`] makes any control a destination. While a modulator
//! is in the hand, or armed by a click, only the destinations that can take it light up. A drop needs no
//! exact aim: it lands on the nearest of them within [`SNAP_REACH`], which is framed and holds the cable.
//!
//! The kit owns the gesture (`morf-kit-mod`). This module owns what is legal, which target is nearest,
//! and the edits. The editor calls [`begin`] once a frame before its views, and draws [`cable`] over them.

use kontra_design::ui;
use kontra_design::{CONTROL, HAIR, SPACE};
use kontra_protocol::edit::{EditOp, EditorModRoute, EditorSnapshot};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::Tokens;
use morf_kit::behavior::carried;
use morf_kit_mod::{
    CablePreview, ModBadgeAction, ModDepthBadge, ModPolarity, ModSourcePill, cable_overlay,
    format_depth_percent, mod_depth_badge, mod_drop_target, mod_source_pill,
};

use super::super::Action;
use super::widgets::{drag_tx_id, emit_edit, routes_into, source_slot, target_key};

/// How far from a destination a drop still lands on it.
const SNAP_REACH: f32 = CONTROL;
/// What a new route starts at.
const NEW_DEPTH: f32 = 0.5;

/// Whose parameters a page shows: `group` is the one drawn, `groups` are those an edit reaches.
#[derive(Clone, Copy)]
pub(super) struct LinkCx<'a> {
    pub(super) part: usize,
    pub(super) group: usize,
    pub(super) groups: &'a [usize],
    pub(super) snap: &'a EditorSnapshot,
}

/// The modulator in the hand.
#[derive(Debug, Clone, PartialEq)]
struct Held {
    part: usize,
    name: String,
    /// Its handle, where the cable starts.
    handle: Id,
}

/// A destination of the last frame.
#[derive(Debug, Clone, PartialEq)]
struct Socket {
    id: Id,
    key: &'static str,
    groups: Vec<usize>,
}

/// What the pull keeps between frames, one for each part.
#[derive(Default)]
pub(super) struct ModLinkState {
    /// The destinations drawn last frame, whose places are known, and those of this one.
    seen: Vec<Socket>,
    drawn: Vec<Socket>,
    held: Option<Held>,
    /// The destination a drop would land on.
    snapped: Option<Id>,
    /// The drop of this frame, and whether a pull ended in it at all.
    landed: Option<(Held, Id)>,
    ended: bool,
    inspected: Option<(usize, usize)>,
}

impl ModLinkState {
    /// The `(group, route)` whose badge was clicked since the last call.
    pub(super) fn take_inspected(&mut self) -> Option<(usize, usize)> {
        self.inspected.take()
    }
}

/// How a [`source`] looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SourceFace {
    /// A `+`, where the modulator's name already stands beside it.
    Plus,
    /// The modulator's name.
    Named,
}

// --- What may drive what ---

/// The host's own name of the destination `target`, where it can make a route to it. This list and
/// [`can_drive`] mirror `parse_mod_target` and `parse_mod_source` in `host/src/rack/edit_bridge.rs`.
fn routable(target: &str) -> Option<&'static str> {
    Some(match target_key(target).as_str() {
        "volume" => "Volume",
        "pitch" => "Pitch",
        "pan" => "Pan",
        "filter cutoff" => "Filter Cutoff",
        "filter resonance" => "Filter Resonance",
        "sample start" => "Sample Start",
        "attack time" => "Attack Time",
        "decay time" => "Decay Time",
        "release time" => "Release Time",
        "lfo rate" => "LFO Rate",
        _ => return None,
    })
}

/// Whether the host can make a route from `source`. A script's own modulators it cannot.
fn can_drive(source: &str) -> bool {
    let numbered = |prefix: &str, range: std::ops::RangeInclusive<u8>| {
        let n = source.strip_prefix(prefix).map(|n| n.trim().parse::<u8>());
        matches!(n, Some(Ok(n)) if range.contains(&n))
    };
    matches!(
        source,
        "Velocity"
            | "Release Vel"
            | "Mod Wheel (CC1)"
            | "Aftertouch"
            | "Amp Env"
            | "Key Position"
            | "Pitch Bend"
            | "MPE Slide (CC74)"
            | "Random"
            | "Constant"
    ) || numbered("LFO ", 1..=u8::MAX)
        || numbered("Envelope ", 1..=u8::MAX)
        || numbered("CC ", 0..=127)
}

/// Whether `group` can take a new route from `source`: one that is not there yet.
fn is_open(snap: &EditorSnapshot, group: usize, source: &str, target: &str) -> bool {
    can_drive(source)
        && !routes_into(snap, group, target).any(|r| r.source.eq_ignore_ascii_case(source))
}

fn accepts(snap: &EditorSnapshot, part: usize, socket: &Socket, held: &Held) -> bool {
    let open = |&group: &usize| is_open(snap, group, &held.name, socket.key);
    held.part == part && socket.groups.iter().any(open)
}

/// The destination name of the parameter `name` of the group effect in `slot`, where a route can name
/// it at all. Only the first slot's take new routes; the others still show theirs.
#[must_use]
pub(super) fn effect_target(slot: u8, name: &str) -> Option<String> {
    let first = slot == 0;
    let n = usize::from(slot) + 1;
    match target_key(name).as_str() {
        "filter cutoff" if first => Some("Filter Cutoff".to_owned()),
        "filter cutoff" => Some(format!("Filter {n} Cutoff")),
        "filter resonance" if first => Some("Filter Resonance".to_owned()),
        "filter resonance" => Some(format!("Filter {n} Reso")),
        _ => None,
    }
}

// --- The nearest destination ---

/// The part of `r` inside `pane`; `None` where it is scrolled out of view.
fn visible(r: Rect, pane: Option<Rect>) -> Option<Rect> {
    let Some(pane) = pane else {
        return Some(r);
    };
    let (x, y) = (r.x.max(pane.x), r.y.max(pane.y));
    let w = (r.x + r.w).min(pane.x + pane.w) - x;
    let h = (r.y + r.h).min(pane.y + pane.h) - y;
    (w > 0.0 && h > 0.0).then_some(Rect { x, y, w, h })
}

/// How far `p` is from `r`, zero inside it.
fn distance(p: Vec2, r: Rect) -> f32 {
    let dx = (r.x - p.x).max(p.x - r.x - r.w).max(0.0);
    let dy = (r.y - p.y).max(p.y - r.y - r.h).max(0.0);
    dx.hypot(dy)
}

/// The place of the one nearest to `p` within [`SNAP_REACH`]. Of two at one distance the smaller wins,
/// so a control inside another keeps its own drops.
fn nearest(p: Vec2, places: impl IntoIterator<Item = (Id, Rect)>) -> Option<Id> {
    places
        .into_iter()
        .map(|(id, r)| (distance(p, r), r.w * r.h, id))
        .filter(|(far, ..)| *far <= SNAP_REACH)
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)))
        .map(|(.., id)| id)
}

/// Reads the pull of this frame. Call it once a frame, before any [`source`] or [`target`].
pub(super) fn begin(ui: &Ui, part: usize, snap: &EditorSnapshot, link: &mut ModLinkState) {
    link.seen = std::mem::take(&mut link.drawn);
    link.landed = None;
    let now = carried::<Held>(ui)
        .map(|carry| carry.item.clone())
        .filter(|held| held.part == part);
    let before = std::mem::replace(&mut link.held, now);
    let let_go = before.filter(|_| link.held.is_none());
    link.ended = let_go.is_some();
    // The runtime drops the payload on Escape with the button still down: that is no drop.
    let dropped = let_go.filter(|_| !ui.last_buttons().primary && !ui.key_down(Key::Escape));

    let aim = link.held.as_ref().or(dropped.as_ref());
    link.snapped = aim.zip(ui.last_pointer()).and_then(|(held, p)| {
        let pane = ui.rect(format!("ed-{part}-main-scroll"));
        let open = link.seen.iter().filter(|s| accepts(snap, part, s, held));
        nearest(
            p,
            open.filter_map(|s| Some((s.id, visible(ui.rect(s.id)?, pane)?))),
        )
    });
    link.landed = dropped.zip(link.snapped);
}

// --- The two ends ---

/// The handle of the modulator `name`: pull it onto a destination, or click it and then the
/// destination. `Escape` lets go.
pub(super) fn source(
    ui: &mut Ui,
    t: &Tokens,
    cx: LinkCx<'_>,
    (id, name): (&str, &str),
    face: SourceFace,
) -> El {
    let from_here = |r: &&EditorModRoute| r.group == cx.group && r.source == name;
    let routes = cx.snap.mod_routes.iter().filter(from_here).count();
    let tip = format!("Pull {name} onto a control, or click it and then the control");
    let label = match face {
        SourceFace::Plus => "+",
        SourceFace::Named => name,
    };
    let spec = ModSourcePill::new(id, label)
        .tone_slot(source_slot(name))
        .route_count(routes)
        .tooltip(Some(&tip));
    let held = Held {
        part: cx.part,
        name: name.to_owned(),
        handle: Id::from(id),
    };
    let (el, _) = mod_source_pill(ui, t, &spec, held);
    el.radius(0)
        .shrink(0)
        .control(A11y::new(format!("Modulation source {name}"), "button"))
}

/// `el` as the destination `target`, with the depth of its strongest route at its right edge.
///
/// `target` is a name [`target_key`] knows; an effect's parameter gets its own from [`effect_target`].
/// The badge drags the depth, a click on it inspects the route and a right click removes it.
pub(super) fn target(
    ui: &mut Ui,
    t: &Tokens,
    cx: LinkCx<'_>,
    link: &mut ModLinkState,
    (id, target): (&str, &str),
    el: El,
    out: &mut Vec<Action>,
) -> El {
    let badge = depth_badge(ui, t, cx, link, (id, target), out);
    let body = row([el.grow(1.0).min_w(0)].into_iter().chain(badge))
        .align(Align::Center)
        .w(Len::Fill);
    let Some(key) = routable(target) else {
        return body.min_w(0);
    };
    let socket = Socket {
        id: Id::from(id),
        key,
        groups: cx.groups.to_vec(),
    };
    let drop = mod_drop_target(ui, t, socket.id, body, |held: &Held| {
        accepts(cx.snap, cx.part, &socket, held)
    });
    // One rule for where a pull lands: the snap. The kit answers for a click on an armed source.
    let connected = match &link.landed {
        Some((held, at)) if *at == socket.id => Some(held.clone()),
        _ => drop.connected.filter(|_| !link.ended),
    };
    if let Some(held) = connected {
        for &group in cx.groups {
            if is_open(cx.snap, group, &held.name, key) {
                let op = EditOp::AddModRoute {
                    group,
                    source: held.name.clone(),
                    target: key.to_owned(),
                    depth: NEW_DEPTH,
                };
                emit_edit(out, cx.part, 0, op);
            }
        }
    }
    let snapped = link.held.is_some() && link.snapped == Some(socket.id);
    link.drawn.push(socket);
    let el = if snapped {
        ui::framed(t, drop.el)
    } else {
        drop.el
    };
    el.min_w(0)
}

fn depth_badge(
    ui: &mut Ui,
    t: &Tokens,
    cx: LinkCx<'_>,
    link: &mut ModLinkState,
    (id, target): (&str, &str),
    out: &mut Vec<Action>,
) -> Option<El> {
    let group = cx.group;
    let badge_id = |r: &EditorModRoute| format!("{id}-mod-{}", r.index);
    let routes: Vec<&EditorModRoute> = routes_into(cx.snap, group, target).collect();
    // A badge in the hand stays, also when its depth falls under another route's.
    let r = routes
        .iter()
        .find(|r| ui.active(badge_id(r)))
        .or_else(|| {
            routes.iter().max_by(|a, b| {
                let heard = b.bypassed.cmp(&a.bypassed);
                heard.then(a.depth.abs().total_cmp(&b.depth.abs()))
            })
        })
        .copied()?;
    let more = match routes.len() {
        1 => String::new(),
        n => format!(", {} more", n - 1),
    };
    let tip = format!(
        "{} to {}: {}{more} (drag depth, right-click remove)",
        r.source,
        r.target,
        format_depth_percent(r.depth, ModPolarity::Bipolar)
    );
    let spec = ModDepthBadge::new(badge_id(r), r.depth)
        .polarity(ModPolarity::Bipolar)
        .tone_slot(source_slot(&r.source))
        .tooltip(Some(&tip))
        .a11y_label(&r.source)
        .audible(!r.bypassed);
    let (badge, action) = mod_depth_badge(ui, t, &spec);
    let route = r.index;
    match action {
        ModBadgeAction::SetDepth(depth) | ModBadgeAction::CommitDepth(depth) => {
            let op = EditOp::SetModRouteDepth {
                group,
                route,
                depth,
            };
            emit_edit(out, cx.part, drag_tx_id(cx.part, 31, group, route), op);
        }
        ModBadgeAction::Remove => {
            emit_edit(out, cx.part, 0, EditOp::RemoveModRoute { group, route });
        }
        ModBadgeAction::Inspect => link.inspected = Some((group, route)),
        ModBadgeAction::None => {}
    }
    Some(badge.shrink(0))
}

/// The cable in the hand, from the pulled handle to the pointer or the destination it snaps to. It lies
/// over the element `over`.
pub(super) fn cable(ui: &Ui, t: &Tokens, over: &str, link: &ModLinkState) -> El {
    let preview = || {
        let held = link.held.as_ref()?;
        let (origin, from) = (ui.rect(over)?, ui.rect(held.handle)?);
        let snapped = link.snapped.and_then(|id| ui.rect(id));
        let p = ui.last_pointer()?;
        let to = snapped.map_or((p.x, p.y), |r| {
            // The nearest point of the destination, a little inside its frame.
            let inside = |v: f32, at: f32, len: f32| {
                let edge = (SPACE + HAIR).min(len * 0.5);
                v.clamp(at + edge, at + len - edge)
            };
            (inside(p.x, r.x, r.w), inside(p.y, r.y, r.h))
        });
        Some(CablePreview {
            from: Point::new(
                from.x + from.w * 0.5 - origin.x,
                from.y + from.h * 0.5 - origin.y,
            ),
            to: Point::new(to.0 - origin.x, to.1 - origin.y),
            compatible: true,
            snapped: snapped.is_some(),
            accent_slot: source_slot(&held.name),
        })
    };
    cable_overlay(t, &[], preview())
}

#[cfg(test)]
mod tests {
    use kontra_design::Look;
    use kontra_design::ui::Plane;
    use morf_kit::testing::{Bench, centre};

    use super::*;

    const LFO: &str = "lfo";
    /// Three destinations under each other, a wide space between them: the last takes no route.
    const TARGETS: [(&str, &str); 3] = [("a", "vol"), ("b", "Pan"), ("c", "Filter 3 Cutoff")];
    const STEP: f32 = 100.0;

    struct Rig {
        bench: Bench,
        snap: EditorSnapshot,
        link: ModLinkState,
        groups: Vec<usize>,
        out: Vec<Action>,
    }

    impl Rig {
        fn new(routes: &[(&str, &str, f32)]) -> Self {
            let mut bench = Bench::new((400.0, 400.0));
            Look::GRAPHITE.sync(&mut bench.ui);
            let route =
                |(index, &(source, target, depth)): (usize, &(&str, &str, f32))| EditorModRoute {
                    index,
                    source: source.into(),
                    target: target.into(),
                    depth,
                    ..EditorModRoute::default()
                };
            let snap = EditorSnapshot {
                mod_routes: routes.iter().enumerate().map(route).collect(),
                ..EditorSnapshot::default()
            };
            let mut rig = Self {
                bench,
                snap,
                link: ModLinkState::default(),
                groups: vec![0],
                out: Vec::new(),
            };
            rig.step(|bench, build| bench.frame(Input::default(), build));
            rig.step(|bench, build| bench.frame(Input::default(), build));
            rig
        }

        fn step(&mut self, act: impl FnOnce(&mut Bench, &mut dyn FnMut(&mut Ui) -> El)) {
            let t = Look::GRAPHITE.kit();
            let cx = LinkCx {
                part: 0,
                group: 0,
                groups: &self.groups,
                snap: &self.snap,
            };
            let (link, out) = (&mut self.link, &mut self.out);
            act(&mut self.bench, &mut |ui| {
                begin(ui, 0, cx.snap, link);
                let handle = source(ui, &t, cx, (LFO, "LFO 1"), SourceFace::Plus);
                let mut rows = vec![row([handle]).h(STEP)];
                for at in TARGETS {
                    let cell = ui::region(&t, Plane::Well, row([]).h(CONTROL));
                    let cell = target(ui, &t, cx, link, at, cell, out);
                    rows.push(row([cell.w(STEP * 2.0)]).align(Align::Start).h(STEP));
                }
                let page = col(rows).w(400.0).h(400.0).id("page");
                stack([page, cable(ui, &t, "page", link)])
            });
        }

        /// Pulls the handle to `to` and holds it there for a frame.
        fn pull(&mut self, to: Vec2) {
            let from = centre(self.bench.rect(LFO));
            self.step(|b, build| b.hover(from, build));
            self.step(|b, build| b.press(from, build));
            for _ in 0..3 {
                self.step(|b, build| b.move_held(to, false, build));
            }
        }

        fn drop_at(&mut self, to: Vec2) {
            self.pull(to);
            self.step(|b, build| b.release(to, build));
            // A frame later nothing may land again.
            self.step(|b, build| b.hover(to, build));
        }

        fn added(&self) -> Vec<(usize, String)> {
            let add = |a: &Action| match a {
                Action::Edit {
                    op:
                        EditOp::AddModRoute {
                            group,
                            target,
                            source,
                            ..
                        },
                    ..
                } => {
                    assert_eq!(source, "LFO 1");
                    Some((*group, target.clone()))
                }
                _ => None,
            };
            self.out.iter().filter_map(add).collect()
        }
    }

    fn beside(r: Rect, gap: f32) -> Vec2 {
        Vec2::new(r.x + r.w * 0.5, r.y + r.h + gap)
    }

    #[test]
    fn a_drop_on_or_near_a_destination_adds_one_route_to_it() {
        for gap in [-CONTROL * 0.5, SNAP_REACH * 0.5, SNAP_REACH - 1.0] {
            let mut rig = Rig::new(&[]);
            let at = beside(rig.bench.rect("a"), gap);
            rig.drop_at(at);
            assert_eq!(rig.added(), [(0, "Volume".to_owned())], "{gap} px away");
        }
        let mut rig = Rig::new(&[]);
        let at = beside(rig.bench.rect("a"), SNAP_REACH + 2.0);
        rig.drop_at(at);
        assert!(rig.added().is_empty(), "out of reach");
    }

    #[test]
    fn a_pull_snaps_only_to_what_can_take_it() {
        // Volume already has this route, and nothing can make one to the third filter.
        let mut rig = Rig::new(&[("LFO 1", "Volume", 0.3)]);
        assert!(rig.bench.ui.rect("c").is_none(), "no destination at all");
        let pan = centre(rig.bench.rect("b"));
        let below = Vec2::new(pan.x, pan.y + STEP);
        for at in [centre(rig.bench.rect("a")), below] {
            rig.pull(at);
            assert_eq!(rig.link.snapped, None, "{at:?}");
            rig.step(|b, build| b.release(at, build));
        }
        assert!(rig.added().is_empty());
        let at = beside(rig.bench.rect("b"), 4.0);
        rig.pull(at);
        assert_eq!(rig.link.snapped, Some(Id::from("b")));
    }

    #[test]
    fn a_click_arms_the_handle_and_the_next_connects() {
        let mut rig = Rig::new(&[]);
        let (handle, pan) = (centre(rig.bench.rect(LFO)), centre(rig.bench.rect("b")));
        rig.step(|b, build| b.click(handle, build));
        rig.step(|b, build| b.click(pan, build));
        assert_eq!(rig.added(), [(0, "Pan".to_owned())]);
    }

    #[test]
    fn escape_during_a_pull_adds_nothing() {
        let mut rig = Rig::new(&[]);
        let at = centre(rig.bench.rect("a"));
        rig.pull(at);
        rig.step(|b, build| b.key(Key::Escape, build));
        rig.step(|b, build| b.release(at, build));
        rig.step(|b, build| b.hover(at, build));
        assert!(rig.added().is_empty(), "{:?}", rig.added());
    }

    #[test]
    fn an_edit_of_all_groups_routes_each_that_has_no_such_route() {
        let mut rig = Rig::new(&[("LFO 1", "Volume", 0.3)]);
        rig.groups = vec![0, 1, 2];
        rig.step(|b, build| b.frame(Input::default(), build));
        let at = centre(rig.bench.rect("a"));
        rig.drop_at(at);
        let volume = |group| (group, "Volume".to_owned());
        assert_eq!(rig.added(), [volume(1), volume(2)]);
    }

    #[test]
    fn the_badge_stands_at_the_right_edge_and_drags_the_strongest_route() {
        let mut rig = Rig::new(&[("LFO 1", "Volume", 0.1), ("Velocity", "Volume", 0.5)]);
        let (cell, badge) = (rig.bench.rect("a"), rig.bench.rect("a-mod-1"));
        assert!((badge.x + badge.w - cell.x - cell.w).abs() < 0.01);
        assert!(rig.bench.ui.rect("a-mod-0").is_none(), "one badge");
        let from = centre(badge);
        rig.step(|b, build| b.hover(from, build));
        rig.step(|b, build| b.press(from, build));
        let mut depths = Vec::new();
        for down in [10.0, 30.0, 50.0] {
            let to = Vec2::new(from.x, from.y + down);
            rig.step(|b, build| b.move_held(to, false, build));
            for a in std::mem::take(&mut rig.out) {
                if let Action::Edit { op, .. } = a {
                    let EditOp::SetModRouteDepth { route, depth, .. } = op else {
                        panic!("{op:?}");
                    };
                    assert_eq!(route, 1, "the badge in the hand never changes");
                    depths.push(depth);
                    // The host answers with the new depth, here under the other route's.
                    rig.snap.mod_routes[1].depth = depth;
                }
            }
        }
        assert!(depths.len() >= 2, "{depths:?}");
        assert!(depths.windows(2).all(|d| d[1] < d[0]), "{depths:?}");
        assert!(depths.last().is_some_and(|d| *d < 0.1), "{depths:?}");
    }

    #[test]
    fn a_click_on_the_badge_inspects_its_route() {
        let mut rig = Rig::new(&[("LFO 1", "Pan", 0.4)]);
        let at = centre(rig.bench.rect("b-mod-0"));
        rig.step(|b, build| b.click(at, build));
        assert_eq!(rig.link.take_inspected(), Some((0, 0)));
        assert_eq!(rig.link.take_inspected(), None);
    }

    #[test]
    fn a_destination_scrolled_out_of_the_pane_has_no_place() {
        let pane = Rect {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 50.0,
        };
        let r = |y| Rect {
            x: 10.0,
            y,
            w: 20.0,
            h: 20.0,
        };
        assert_eq!(visible(r(60.0), Some(pane)), None);
        assert_eq!(visible(r(40.0), Some(pane)).map(|r| r.h), Some(10.0));
        assert_eq!(visible(r(60.0), None).map(|r| r.h), Some(20.0));
    }

    #[test]
    fn an_effect_names_the_target_of_its_own_slot() {
        assert_eq!(effect_target(0, "Cutoff").as_deref(), Some("Filter Cutoff"));
        assert_eq!(
            effect_target(2, "Cutoff").as_deref(),
            Some("Filter 3 Cutoff")
        );
        assert_eq!(effect_target(1, "Volume"), None, "not the group's volume");
        assert!(routable("Filter 3 Cutoff").is_none());
    }
}
