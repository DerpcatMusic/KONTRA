//! Interactive MORF signal-flow graph for KONTRA's Sound hybrid view.
//!
//! Renders truthful left-to-right routing (`Voice → Sum → Bus → Output`) from live
//! `EditorSnapshot` state (`voice_inserts`/`sum_inserts`, `effects`, `buses`, `mod_routes`),
//! wired with `morf_kit_mod::cable_overlay` and windowed for 500-group patches.

use super::*;

use kontra_design::{HAIR, TEXT};
use kontra_protocol::edit::{EditorBus, EditorModRoute};
use morf_kit::rim;
use morf_kit_mod::{CableVisual, ModRouteId, PortAnchor, cable_endpoints_anchored, cable_overlay};

use super::super::fx_chain::OUT_LABELS;
use super::super::widgets::{ModSelection, source_color, target_key};

const MAX_VISIBLE_GROUPS: usize = 12;
const MAX_BUS_FX: usize = 3;
const MAX_MAIN_FX: usize = 4;
const MAX_MOD_MARKS: usize = 4;

const ROW_H: f32 = CONTROL * 2.0;
const SOURCE_W: f32 = CONTROL * 5.75;
const FX_W: f32 = CONTROL * 4.75;
const BUS_W: f32 = CONTROL * 4.75;
const OUT_W: f32 = CONTROL * 4.5;
const MOD_MARK_H: f32 = TEXT * 0.75;
const BYP_W: f32 = CONTROL * 0.75;

const UNHEARD_OPACITY: f32 = 0.45;
const BYPASSED_OPACITY: f32 = 0.62;
const DIRECT_MAIN_OUTPUT: u8 = 0xFD;
const BYPASS_INSERTS_OUTPUT: u8 = 0xFE;
const SEND_ACTIVE_FLOOR_DB: f32 = -59.5;

#[derive(Default)]
struct GraphLocal {
    routes: bool,
    focus: bool,
    page: usize,
    last_group: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InsertSite {
    Voice,
    Sum,
    Unconfirmed,
}

struct GroupRow<'a> {
    group: &'a EditorGroup,
    voice_fx: Vec<(&'a EditorEffectSlot, InsertSite)>,
    sum_fx: Vec<(&'a EditorEffectSlot, InsertSite)>,
    source_mods: Vec<&'a EditorModRoute>,
    fx_mods: [Vec<&'a EditorModRoute>; 8],
    heard: bool,
}

struct Wire {
    from: String,
    from_anchor: PortAnchor,
    to: String,
    to_anchor: PortAnchor,
    selected: bool,
    auditioning: bool,
    audible: bool,
}

enum FxRowHit {
    None,
    Bypass {
        rack: EditorRack,
        slot: u8,
        bypassed: bool,
    },
    Select {
        rack: EditorRack,
        slot: u8,
    },
}

fn push_wire(
    wires: &mut Vec<Wire>,
    from: String,
    to: String,
    anchors: (PortAnchor, PortAnchor),
    state: (bool, bool, bool),
) {
    wires.push(Wire {
        from,
        from_anchor: anchors.0,
        to,
        to_anchor: anchors.1,
        selected: state.0,
        auditioning: state.1,
        audible: state.2,
    });
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
    part_output: u8,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let root_id = format!("ed-{part}-sf-graph-view");
    if snap.groups.is_empty() {
        let head = ui::head(
            t,
            Plane::Panel,
            ui::text(t, "Signal Graph", TextSize::Body, TextTone::Primary),
            row([]),
        );
        let msg = row![ui::text(
            t,
            "No groups in this instrument",
            TextSize::Caption,
            TextTone::Secondary
        )]
        .pad(SPACE);
        return ui::region(t, Plane::Stage, ui::down(t, [head, msg]))
            .w(Len::Fill)
            .id(root_id);
    }

    let local_id = format!("ed-{part}-sf-graph-local");
    let mut local = std::mem::take(ui.local::<GraphLocal>(local_id.as_str()));
    let active_group = resolve_group(snap, selection, state);
    let selected_bus = match selection.scope {
        EditScope::Bus { bus, .. }
        | EditScope::Rack {
            rack: EditorRack::Bus(bus),
            ..
        } => Some(bus),
        _ => None,
    };

    let candidates = candidate_groups(snap, local.focus, active_group, selected_bus);
    if active_group != local.last_group {
        local.last_group = active_group;
        if let Some(gid) = active_group
            && let Some(pos) = candidates
                .iter()
                .position(|&i| snap.groups.get(i).is_some_and(|g| g.index == gid))
        {
            local.page = pos / MAX_VISIBLE_GROUPS;
        }
    }
    let pages = candidates.len().div_ceil(MAX_VISIBLE_GROUPS).max(1);
    local.page = local.page.min(pages - 1);

    let routes = ui::switch(
        ui,
        t,
        format!("ed-{part}-sf-graph-routes"),
        SwitchKind::Plain,
        "Routes",
        &mut local.routes,
        true,
    );
    let mut header_end = vec![
        routes
            .el
            .tip("Trace sends, instrument effects and stem outputs"),
    ];
    if snap.groups.len() > 1 {
        let focus = ui::switch(
            ui,
            t,
            format!("ed-{part}-sf-graph-focus"),
            SwitchKind::Plain,
            "Focus",
            &mut local.focus,
            true,
        );
        if focus.changed {
            local.page = 0;
        }
        header_end.push(focus.el.tip("Show only the selected group or bus path"));
    }
    if pages > 1 {
        let prev = ui::press(
            ui,
            t,
            format!("ed-{part}-sf-graph-prev"),
            Some(Icon::Left),
            "Previous groups",
            PressTone::Quiet,
        );
        let next = ui::press(
            ui,
            t,
            format!("ed-{part}-sf-graph-next"),
            Some(Icon::Right),
            "Next groups",
            PressTone::Quiet,
        );
        if prev.changed && local.page > 0 {
            local.page -= 1;
        }
        if next.changed && local.page + 1 < pages {
            local.page += 1;
        }
        let (lo, hi) = visible_window(candidates.len(), local.page, MAX_VISIBLE_GROUPS);
        header_end.push(strip_nowrap(
            t,
            [
                prev.el
                    .when(local.page == 0, |e| e.opacity(DISABLED_OPACITY)),
                ui::text(
                    t,
                    format!("{}\u{2013}{} / {}", lo + 1, hi, candidates.len()),
                    TextSize::Caption,
                    TextTone::Secondary,
                ),
                next.el
                    .when(local.page + 1 >= pages, |e| e.opacity(DISABLED_OPACITY)),
            ],
        ));
    }

    let (win_lo, win_hi) = visible_window(candidates.len(), local.page, MAX_VISIBLE_GROUPS);
    let any_g_solo = snap.groups.iter().any(|g| g.solo);
    let any_b_solo = snap.buses.iter().any(|b| b.solo);
    let bus_ok = |idx: usize| {
        snap.buses
            .iter()
            .find(|b| b.index == idx)
            .is_none_or(|b| bus_audible(b, any_b_solo))
    };

    let mut rows: Vec<GroupRow<'_>> = candidates
        .get(win_lo..win_hi)
        .unwrap_or_default()
        .iter()
        .filter_map(|&i| snap.groups.get(i))
        .map(|g| GroupRow {
            group: g,
            voice_fx: Vec::new(),
            sum_fx: Vec::new(),
            source_mods: Vec::new(),
            fx_mods: Default::default(),
            heard: group_audible(g, any_g_solo, bus_ok(g.bus)),
        })
        .collect();

    let mut bus_ids: Vec<usize> = Vec::new();
    if local.routes {
        for r in &rows {
            if let Some(b) = resolve_bus(snap, r.group.bus)
                && !bus_ids.contains(&b.index)
            {
                bus_ids.push(b.index);
            }
        }
        if let Some(sb) = selected_bus
            && snap.buses.iter().any(|b| b.index == sb)
            && !bus_ids.contains(&sb)
        {
            bus_ids.push(sb);
        }
        // Sends run forward in bus order, so a single pass also includes
        // destinations that receive no groups of their own.
        for bus in &snap.buses {
            if bus_ids.contains(&bus.index) {
                for &(_, dst, _, db) in &bus.sends {
                    if dst > bus.index && db > SEND_ACTIVE_FLOOR_DB && !bus_ids.contains(&dst) {
                        bus_ids.push(dst);
                    }
                }
            }
        }
    }
    let mut buses: Vec<(&EditorBus, Vec<&EditorEffectSlot>, bool)> = snap
        .buses
        .iter()
        .filter(|b| bus_ids.contains(&b.index))
        .map(|b| (b, Vec::new(), bus_audible(b, any_b_solo)))
        .collect();

    // Single linear pass over effects and modulation routes for visible rows only.
    let mut inst_fx: Vec<&EditorEffectSlot> = Vec::new();
    let mut bypassed_count = 0usize;
    for fx in &snap.effects {
        if fx.empty || fx.kind.is_empty() {
            continue;
        }
        bypassed_count += usize::from(fx.bypassed);
        match fx.rack {
            EditorRack::Group(gid) => {
                if let Some(r) = rows.iter_mut().find(|r| r.group.index == gid) {
                    match classify_group_insert(r.group, fx.slot) {
                        InsertSite::Voice => r.voice_fx.push((fx, InsertSite::Voice)),
                        site => r.sum_fx.push((fx, site)),
                    }
                }
            }
            EditorRack::Bus(bid) => {
                if let Some((_, list, _)) = buses.iter_mut().find(|(b, _, _)| b.index == bid) {
                    list.push(fx);
                }
            }
            _ if local.routes => inst_fx.push(fx),
            _ => (),
        }
    }
    for r in &mut rows {
        r.voice_fx.sort_by_key(|(fx, _)| fx.slot);
        r.sum_fx.sort_by_key(|(fx, _)| fx.slot);
    }
    for (_, list, _) in &mut buses {
        list.sort_by_key(|fx| fx.slot);
    }
    inst_fx.sort_by_key(|fx| (inst_rack_meta(fx.rack).0, fx.slot));

    let mut active_mods = 0usize;
    for route in &snap.mod_routes {
        active_mods += usize::from(active_group == Some(route.group));
        if let Some(r) = rows.iter_mut().find(|r| r.group.index == route.group) {
            if let Some(slot) = route_target_slot(&route.target) {
                if let Some(bucket) = r.fx_mods.get_mut(usize::from(slot)) {
                    bucket.push(route);
                }
            } else {
                r.source_mods.push(route);
            }
        }
    }

    let longest = rows
        .iter()
        .map(|r| r.voice_fx.len() + if local.routes { 0 } else { r.sum_fx.len() })
        .max()
        .unwrap_or(0);
    let mod_hl = resolve_mod_highlight(snap, &state.selected_mod);
    let all_groups = selection
        .edit_all_groups
        .then(|| target_groups(snap, true, 0));
    let mut voice_rows = Vec::with_capacity(rows.len());
    let mut sum_rows = Vec::with_capacity(rows.len());
    let mut wires = Vec::new();
    let lr = (PortAnchor::Right, PortAnchor::Left);

    for r in &rows {
        let g = r.group;
        let sel_grp = active_group == Some(g.index) && selected_bus.is_none();
        let src_id = format!("ed-{part}-sf-graph-grp-{}", g.index);
        let targets = all_groups
            .as_deref()
            .unwrap_or(std::slice::from_ref(&g.index));
        let src_el = source_node(
            ui,
            t,
            part,
            part_u8,
            g,
            &src_id,
            targets,
            &r.source_mods,
            r.heard,
            sel_grp && state.selected_fx_slot.is_none(),
            mod_hit_color(t, &r.source_mods, mod_hl.as_ref()),
            selection,
            state,
            out,
        );

        let mut prev = (src_id, false);
        let mut voice_els = vec![src_el];
        append_fx_chain(
            ui,
            t,
            part,
            part_u8,
            r,
            &r.voice_fx,
            sel_grp,
            mod_hl.as_ref(),
            selection,
            state,
            out,
            &mut prev,
            &mut voice_els,
            &mut wires,
        );

        let mut sum_els = Vec::new();
        append_fx_chain(
            ui,
            t,
            part,
            part_u8,
            r,
            &r.sum_fx,
            sel_grp,
            mod_hl.as_ref(),
            selection,
            state,
            out,
            &mut prev,
            &mut sum_els,
            &mut wires,
        );
        if !local.routes {
            let bus = resolve_bus(snap, g.bus);
            let name = bus.map_or("Main", |b| b.name.as_str());
            let id = format!("ed-{part}-sf-graph-dest-{}", g.index);
            if activated(ui, &id) {
                mixer_rail::focus(ui, part, bus.map(|b| b.index));
            }
            let dest = strip_nowrap(
                t,
                [
                    ui::color_mark(bus_color(g.bus)),
                    ui::text(t, name, TextSize::Caption, TextTone::Primary)
                        .lines(1)
                        .min_w(0)
                        .flex(1.),
                ],
            )
            .w(FX_W)
            .h(CONTROL)
            .shrink(0)
            .cursor(Cursor::Pointer)
            .control(A11y::new(format!("Inspect {name}"), "button"))
            .tip(format!("Show {name} in the mixer"))
            .id(&id);
            if !sum_els.is_empty() {
                voice_els.push(row([]).w(SPACE).shrink(0));
            }
            voice_els.extend(sum_els);
            let gap = longest.saturating_sub(r.voice_fx.len() + r.sum_fx.len());
            voice_els.push(
                row([])
                    .w(2. * SPACE + gap as f32 * (FX_W + SPACE))
                    .shrink(0),
            );
            voice_els.push(ui::region(t, Plane::Panel, dest).shrink(0));
            let cx = LinkCx {
                part,
                group: g.index,
                groups: targets,
                snap,
            };
            let [gain, pan, tune] = group_mix(ui, t, cx, g, state, out);
            let controls = ui::down(
                t,
                [
                    gain,
                    ui::across(t, [pan.flex(1.).min_w(0), tune.flex(1.).min_w(0)]),
                ],
            );
            voice_els.push(row([]).w(SPACE).shrink(0));
            voice_els.push(controls.flex(1.).min_w(CONTROL * 9.));
            voice_rows.push(
                row(voice_els)
                    .align(Align::Center)
                    .h(ROW_H)
                    .w(Len::Fill)
                    .shrink(0),
            );
            push_wire(
                &mut wires,
                prev.0.clone(),
                id,
                lr,
                (sel_grp, g.active_voices > 0 && r.heard, r.heard && !prev.1),
            );
            continue;
        }
        voice_rows.push(row(voice_els).align(Align::Center).h(ROW_H).shrink(0));
        sum_rows.push(row(sum_els).align(Align::Center).h(ROW_H).shrink(0));
        let bus_idx = resolve_bus(snap, g.bus).map_or(0, |b| b.index);
        push_wire(
            &mut wires,
            prev.0,
            format!("ed-{part}-sf-graph-bus-{bus_idx}"),
            lr,
            (
                sel_grp || selected_bus == Some(bus_idx),
                g.active_voices > 0 && r.heard,
                r.heard && !prev.1,
            ),
        );
    }

    let mut bus_cards = Vec::with_capacity(buses.len().max(1));
    let mut out_cards = Vec::new();
    if local.routes {
        let main_id = format!("ed-{part}-sf-graph-out-main");
        let mut stems = Vec::new();

        if buses.is_empty() {
            let fallback_id = format!("ed-{part}-sf-graph-bus-0");
            if activated(ui, &fallback_id) {
                selection.scope = EditScope::Part(part_u8);
                state.setup_master_open = true;
                state.setup_graph_open = false;
            }
            let body = row([
                ui::color_mark(bus_color(0)),
                ui::down(
                    t,
                    [
                        pad_row(ui::text(
                            t,
                            "Main Bus",
                            TextSize::Caption,
                            TextTone::Primary,
                        )),
                        pad_row(mono(t, "\u{2192} Main")),
                    ],
                )
                .flex(1.0)
                .min_w(0),
            ])
            .align(Align::Stretch);
            bus_cards.push(
                ui::region(t, Plane::Panel, body)
                    .w(BUS_W)
                    .shrink(0)
                    .cursor(Cursor::Pointer)
                    .control(A11y::new("Main Bus", "button"))
                    .id(&fallback_id),
            );
            push_wire(
                &mut wires,
                fallback_id,
                main_id.clone(),
                lr,
                (active_group.is_some(), snap.active_voices > 0, true),
            );
        } else {
            for &(b, ref fxs, heard) in &buses {
                let bus_id = format!("ed-{part}-sf-graph-bus-{}", b.index);
                let sel = selected_bus == Some(b.index);
                let path_sel = sel
                    || (selected_bus.is_none()
                        && active_group
                            .and_then(|gid| snap.groups.iter().find(|g| g.index == gid))
                            .is_some_and(|g| g.bus == b.index));
                bus_cards.push(bus_card(
                    ui,
                    t,
                    part,
                    part_u8,
                    b,
                    fxs,
                    &bus_id,
                    heard,
                    sel,
                    selection,
                    state,
                    out,
                    part_output,
                ));

                let to = if is_stem_output(b.output) {
                    if !stems.contains(&b.output) {
                        stems.push(b.output);
                    }
                    format!("ed-{part}-sf-graph-out-stem-{}", b.output)
                } else {
                    main_id.clone()
                };
                push_wire(
                    &mut wires,
                    bus_id.clone(),
                    to,
                    lr,
                    (path_sel, snap.active_voices > 0 && heard, heard),
                );

                for &(_, dst, _, db) in &b.sends {
                    if dst > b.index
                        && db > SEND_ACTIVE_FLOOR_DB
                        && let Some(&(_, _, dst_heard)) =
                            buses.iter().find(|(x, _, _)| x.index == dst)
                    {
                        push_wire(
                            &mut wires,
                            bus_id.clone(),
                            format!("ed-{part}-sf-graph-bus-{dst}"),
                            (PortAnchor::Bottom, PortAnchor::Top),
                            (path_sel, false, heard && dst_heard),
                        );
                    }
                }
            }
        }

        out_cards = vec![main_card(
            ui,
            t,
            snap,
            part,
            part_u8,
            &main_id,
            &inst_fx,
            selection,
            state,
            out,
            part_output,
        )];
        for code in stems {
            let lbl = format!("\u{2192} {}", format_bus_output(code, part_output));
            let inner = strip_nowrap(
                t,
                [
                    row([mono(t, &lbl)]).flex(1.0).min_w(0),
                    ui::text(t, "stem", TextSize::Caption, TextTone::Secondary),
                ],
            )
            .align(Align::Center)
            .pad((TIGHT, 0.0))
            .h(CONTROL);
            out_cards.push(
                ui::region(t, Plane::Panel, inner)
                    .w(OUT_W)
                    .shrink(0)
                    .tip("Direct stem output \u{2014} bypasses instrument effects")
                    .id(format!("ed-{part}-sf-graph-out-stem-{code}")),
            );
        }
    }
    let board_id = format!("ed-{part}-sf-graph-board");
    let cables: Vec<CableVisual> = wires
        .iter()
        .enumerate()
        .filter_map(|(i, w)| {
            let (from, to) = cable_endpoints_anchored(
                ui,
                board_id.as_str(),
                w.from.as_str(),
                w.from_anchor,
                w.to.as_str(),
                w.to_anchor,
            )?;
            Some(CableVisual {
                id: ModRouteId((i + 1) as u64),
                from,
                to,
                accent_slot: None,
                selected: w.selected,
                auditioning: w.auditioning,
                audible: w.audible,
            })
        })
        .collect();

    // A scroll viewport has no intrinsic horizontal constraint. Size columns
    // from the longest visible row before anchoring the wires to the nodes.
    let scroll_id = format!("ed-{part}-sf-graph-scroll");
    let space = ui.rect(&scroll_id).map_or(0., |r| r.w);
    let voice = SOURCE_W
        + longest as f32 * (FX_W + SPACE)
        + if local.routes {
            0.
        } else {
            FX_W + 3. * SPACE + CONTROL * 9.
        };
    let sum_count = if local.routes {
        rows.iter().map(|r| r.sum_fx.len()).max().unwrap_or(0)
    } else {
        0
    };
    let sum = sum_count as f32 * (FX_W + SPACE);
    let margin = SPACE * 2.;
    let paths = group(t, voice_rows).pad(SPACE);
    let first = if local.routes {
        stage_col(t, "Voice", "per note", paths, false)
    } else {
        paths
    };
    let mut columns = vec![first.min_w(voice + margin).flex(1.)];
    let mut width = voice + margin;
    if sum > 0. {
        width += sum + margin + HAIR;
        columns.push(
            stage_col(t, "Sum", "group", group(t, sum_rows).pad(SPACE), false)
                .w(sum + margin)
                .shrink(0),
        );
    }
    if local.routes {
        width += BUS_W + OUT_W + 2. * (margin + HAIR);
        columns.extend([
            stage_col(t, "Bus", "", group(t, bus_cards).pad(SPACE), true)
                .w(BUS_W + margin)
                .shrink(0),
            stage_col(t, "Output", "", group(t, out_cards).pad(SPACE), true)
                .w(OUT_W + margin)
                .shrink(0),
        ]);
    }
    let width = width.max(space);
    if ui.rect(&board_id).is_none_or(|r| (r.w - width).abs() > 0.5) {
        ui.request_frame();
    }
    let stages = ui::across(t, columns).w(width);
    let board = stack![
        cable_overlay(t, &cables, None).full().pass_through(),
        stages
    ]
    .w(width)
    .shrink(0)
    .id(board_id.as_str());
    let scroll = row([board])
        .align(Align::Stretch)
        .w(Len::Fill)
        .scroll_x()
        .id(scroll_id);
    let mut summary = vec![
        plural(snap.groups.len(), "group", "groups"),
        plural(snap.buses.len().max(1), "bus", "buses"),
    ];
    if active_mods > 0 {
        summary.push(plural(active_mods, "mod", "mods"));
    }
    if snap.active_voices > 0 {
        summary.push(plural(snap.active_voices as usize, "voice", "voices"));
    }
    if bypassed_count > 0 {
        summary.push(format!("{bypassed_count} bypassed"));
    }
    let head = ui::head(
        t,
        Plane::Panel,
        strip_nowrap(
            t,
            [
                ui::text(t, "Signal Graph", TextSize::Body, TextTone::Primary),
                ui::text(
                    t,
                    summary.join(" \u{b7} "),
                    TextSize::Caption,
                    TextTone::Secondary,
                ),
            ],
        ),
        if header_end.is_empty() {
            row([])
        } else {
            ui::across(t, header_end)
        },
    );

    *ui.local::<GraphLocal>(local_id.as_str()) = local;
    ui::region(t, Plane::Stage, ui::down(t, [head, scroll]))
        .w(Len::Fill)
        .id(root_id)
}

fn stage_col(t: &Tokens, title: &str, sub: &str, body: El, center_y: bool) -> El {
    let head = ui::head(
        t,
        Plane::Sidebar,
        ui::text(t, title, TextSize::Caption, TextTone::Primary),
        ui::text(t, sub, TextSize::Caption, TextTone::Secondary),
    );
    let body = if center_y {
        col([body]).justify(Justify::Center).grow(1.0)
    } else {
        col([body]).grow(1.0)
    };
    ui::down(t, [head, body]).min_w(0)
}

fn pad_row(child: El) -> El {
    row([child])
        .align(Align::Center)
        .pad((TIGHT, 0.0))
        .h(CONTROL)
}

#[allow(clippy::too_many_arguments)]
fn source_node(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    part_u8: u8,
    g: &EditorGroup,
    id: &str,
    targets: &[usize],
    mods: &[&EditorModRoute],
    heard: bool,
    selected: bool,
    mod_rim: Option<Color>,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let (solo_tip, mute_tip) = (format!("Solo {}", g.name), format!("Mute {}", g.name));
    let (mut solo, mut muted) = (g.solo, g.muted);
    let solo_r = ui::switch(
        ui,
        t,
        format!("{id}-s"),
        SwitchKind::Solo,
        &solo_tip,
        &mut solo,
        true,
    );
    let mute_r = ui::switch(
        ui,
        t,
        format!("{id}-m"),
        SwitchKind::Mute,
        &mute_tip,
        &mut muted,
        true,
    );
    if solo_r.changed || mute_r.changed {
        for &group in targets {
            if solo_r.changed {
                emit_edit(out, part, 0, EditOp::SetGroupSolo { group, solo });
            }
            if mute_r.changed {
                emit_edit(out, part, 0, EditOp::SetGroupMute { group, muted });
            }
        }
    }
    if activated(ui, id) && !solo_r.changed && !mute_r.changed {
        selection.scope = EditScope::Group {
            part: part_u8,
            group: g.index,
        };
        selection.active_rack = EditorRack::Group(g.index);
        state.last_valid_group = Some(g.index);
        state.selected_fx_slot = None;
        state.explicit_root = false;
        state.setup_graph_open = false;
    }

    let stripe = ui::color_mark(if heard {
        bus_color(g.bus)
    } else {
        t.tone(Tone::Dim)
    });
    let top = strip_nowrap(
        t,
        [
            row([ui::text(
                t,
                &g.name,
                TextSize::Caption,
                if heard {
                    TextTone::Primary
                } else {
                    TextTone::Secondary
                },
            )])
            .flex(1.0)
            .min_w(0),
            strip_nowrap(
                t,
                [
                    mod_marks(t, mods),
                    if g.active_voices > 0 && heard {
                        dot(t, Tone::Success)
                    } else {
                        row([])
                    },
                ],
            )
            .shrink(0),
        ],
    )
    .align(Align::Center)
    .pad((TIGHT, 0.0))
    .h(CONTROL);

    let meta = if g.purged {
        "purged".to_owned()
    } else if g.active_voices > 0 {
        format!("{}v", g.active_voices)
    } else if !g.source_mode.is_empty() {
        format!("{}z \u{b7} {}", g.zone_count, g.source_mode)
    } else {
        format!("{}z", g.zone_count)
    };
    let bot = strip_nowrap(
        t,
        [
            row([ui::text(t, meta, TextSize::Caption, TextTone::Secondary)])
                .flex(1.0)
                .min_w(0)
                .pad((TIGHT, 0.0)),
            ui::tight([solo_r.el, mute_r.el]),
        ],
    )
    .align(Align::Center)
    .h(CONTROL);

    let body = row([stripe, col([top, bot]).flex(1.0).min_w(0)])
        .align(Align::Stretch)
        .h(ROW_H);
    let card = ui::region(
        t,
        if selected {
            Plane::Control
        } else {
            Plane::Panel
        },
        body,
    )
    .w(SOURCE_W)
    .h(ROW_H)
    .shrink(0)
    .cursor(Cursor::Pointer)
    .tip(mod_tip(
        format!("{} ({} zones)", g.name, g.zone_count),
        mods,
    ))
    .control(A11y::new(format!("Group {}", g.name), "button"))
    .id(id)
    .when(!heard, |e| e.opacity(UNHEARD_OPACITY));
    frame_node(ui, t, id, card, selected, mod_rim)
}

#[allow(clippy::too_many_arguments)]
fn append_fx_chain(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    part_u8: u8,
    r: &GroupRow<'_>,
    slots: &[(&EditorEffectSlot, InsertSite)],
    sel_grp: bool,
    mod_hl: Option<&(String, Option<(usize, usize)>)>,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
    prev: &mut (String, bool),
    els: &mut Vec<El>,
    wires: &mut Vec<Wire>,
) {
    let g = r.group;
    let rack = EditorRack::Group(g.index);
    let scope = EditScope::Rack {
        part: part_u8,
        rack,
    };

    for &(fx, site) in slots {
        let fx_id = format!("ed-{part}-sf-graph-gfx-{}-{}", g.index, fx.slot);
        let byp_id = format!("{fx_id}-byp");
        let byp_hit = activated(ui, &byp_id);
        if byp_hit {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetEffectBypass {
                    scope,
                    slot: fx.slot,
                    bypassed: !fx.bypassed,
                },
            );
        }
        if activated(ui, &fx_id) && !byp_hit {
            selection.scope = EditScope::Group {
                part: part_u8,
                group: g.index,
            };
            selection.active_rack = rack;
            selection.group_fx_slot = fx.slot;
            state.selected_fx_slot = Some(usize::from(fx.slot));
            state.last_valid_group = Some(g.index);
            state.explicit_root = false;
            state.setup_graph_open = false;
        }

        let mods: &[&EditorModRoute] = r
            .fx_mods
            .get(usize::from(fx.slot))
            .map_or(&[], Vec::as_slice);
        let selected = sel_grp
            && selection.group_fx_slot == fx.slot
            && state.selected_fx_slot == Some(usize::from(fx.slot));
        let level = fx.params.first().map_or(0.6, |p| p.norm.clamp(0.15, 0.95));
        let top = strip_nowrap(
            t,
            [
                bypass_dot(ui, t, &byp_id, &fx.kind, fx.bypassed),
                signal_glyph(t, fx_signal_glyph(&fx.kind), level, !fx.bypassed)
                    .size(t.size.icon, t.size.icon)
                    .shrink(0),
                row([ui::text(
                    t,
                    &fx.kind,
                    TextSize::Caption,
                    if fx.bypassed || !r.heard {
                        TextTone::Secondary
                    } else {
                        TextTone::Primary
                    },
                )])
                .flex(1.0)
                .min_w(0),
                mod_marks(t, mods),
            ],
        )
        .align(Align::Center)
        .pad((0.0, TIGHT, 0.0, 0.0))
        .h(CONTROL);

        let readout = param_readout(fx);
        let bot = strip_nowrap(
            t,
            [
                row([mono(t, &readout)]).flex(1.0).min_w(0),
                mod_badge(t, mods).shrink(0),
            ],
        )
        .align(Align::Center)
        .pad((TIGHT, 0.0))
        .h(CONTROL);

        let site_lbl = match site {
            InsertSite::Voice => "per voice",
            InsertSite::Sum => "group sum",
            InsertSite::Unconfirmed => "group insert",
        };
        let card = ui::region(
            t,
            if selected {
                Plane::Control
            } else {
                Plane::Panel
            },
            col([top, bot]),
        )
        .w(FX_W)
        .h(ROW_H)
        .shrink(0)
        .cursor(Cursor::Pointer)
        .tip(mod_tip(
            format!(
                "{} (slot {} \u{b7} {site_lbl}){}",
                fx.kind,
                usize::from(fx.slot) + 1,
                if fx.bypassed { " [Bypassed]" } else { "" }
            ),
            mods,
        ))
        .control(A11y::new(format!("Effect {}", fx.kind), "button"))
        .id(&fx_id)
        .when(!r.heard, |e| e.opacity(UNHEARD_OPACITY))
        .when(r.heard && fx.bypassed, |e| e.opacity(BYPASSED_OPACITY));

        if !els.is_empty() {
            els.push(row([]).w(SPACE).shrink(0));
        }
        els.push(frame_node(
            ui,
            t,
            &fx_id,
            card,
            selected,
            mod_hit_color(t, mods, mod_hl),
        ));

        let from = std::mem::replace(&mut prev.0, fx_id.clone());
        push_wire(
            wires,
            from,
            fx_id,
            (PortAnchor::Right, PortAnchor::Left),
            (
                sel_grp,
                g.active_voices > 0 && r.heard,
                r.heard && !prev.1 && !fx.bypassed,
            ),
        );
        prev.1 = fx.bypassed;
    }
}

#[allow(clippy::too_many_arguments)]
fn bus_card(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    part_u8: u8,
    b: &EditorBus,
    effects: &[&EditorEffectSlot],
    id: &str,
    heard: bool,
    selected: bool,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
    part_output: u8,
) -> El {
    let (solo_tip, mute_tip) = (format!("Solo {}", b.name), format!("Mute {}", b.name));
    let (mut solo, mut muted) = (b.solo, b.muted);
    let solo_r = ui::switch(
        ui,
        t,
        format!("{id}-s"),
        SwitchKind::Solo,
        &solo_tip,
        &mut solo,
        true,
    );
    let mute_r = ui::switch(
        ui,
        t,
        format!("{id}-m"),
        SwitchKind::Mute,
        &mute_tip,
        &mut muted,
        true,
    );
    if solo_r.changed {
        emit_edit(out, part, 0, EditOp::SetBusSolo { bus: b.index, solo });
    }
    if mute_r.changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetBusMute {
                bus: b.index,
                muted,
            },
        );
    }

    let rack = EditorRack::Bus(b.index);
    let sel_slot = selected
        .then_some(selection.rack_fx_slot)
        .filter(|&s| state.selected_fx_slot == Some(usize::from(s)));
    let (fx_rows, hit) = compact_fx_list(
        ui,
        t,
        effects,
        MAX_BUS_FX,
        "No bus effects",
        heard,
        |fx| format!("ed-{part}-sf-graph-bfx-{}-{}", b.index, fx.slot),
        |_| None,
        |fx| sel_slot == Some(fx.slot),
    );
    let mut child_hit = solo_r.changed || mute_r.changed;
    match hit {
        FxRowHit::None => {}
        FxRowHit::Bypass {
            rack,
            slot,
            bypassed,
        } => {
            child_hit = true;
            emit_edit(
                out,
                part,
                0,
                EditOp::SetEffectBypass {
                    scope: EditScope::Rack {
                        part: part_u8,
                        rack,
                    },
                    slot,
                    bypassed,
                },
            );
        }
        FxRowHit::Select { rack, slot } => {
            child_hit = true;
            selection.scope = EditScope::Rack {
                part: part_u8,
                rack,
            };
            selection.pillar = EditorPillar::Processing;
            state.sub_tab = WorkbenchTab::MixInspector;
            state.last_pillar = selection.pillar;
            selection.active_rack = rack;
            selection.rack_fx_slot = slot;
            state.selected_fx_slot = Some(usize::from(slot));
            state.setup_graph_open = false;
        }
    }
    if activated(ui, id) && !child_hit {
        selection.scope = EditScope::Bus {
            part: part_u8,
            bus: b.index,
        };
        selection.active_rack = rack;
        state.selected_fx_slot = None;
        state.setup_graph_open = false;
    }

    let head = strip_nowrap(
        t,
        [
            row([ui::text(
                t,
                &b.name,
                TextSize::Caption,
                if heard {
                    TextTone::Primary
                } else {
                    TextTone::Secondary
                },
            )])
            .flex(1.0)
            .min_w(0)
            .pad((TIGHT, 0.0)),
            ui::tight([solo_r.el, mute_r.el]),
        ],
    )
    .align(Align::Center)
    .h(CONTROL);
    let out_txt = format!("\u{2192} {}", format_bus_output(b.output, part_output));
    let foot = strip_nowrap(
        t,
        [
            row([mono(t, &out_txt)]).flex(1.0).min_w(0),
            mono(t, &format!("{:+.1} dB", b.volume_db)),
        ],
    )
    .align(Align::Center)
    .pad((TIGHT, 0.0))
    .h(CONTROL);

    let stripe = ui::color_mark(if heard {
        bus_color(b.index)
    } else {
        t.tone(Tone::Dim)
    });
    channel_card(
        ui,
        t,
        id,
        BUS_W,
        selected,
        heard,
        Some(stripe),
        head,
        fx_rows,
        foot,
        format!(
            "{} \u{b7} {} \u{b7} {:+.1} dB",
            b.name,
            format_bus_output(b.output, part_output),
            b.volume_db
        ),
        format!("Bus {}", b.name),
    )
}

#[allow(clippy::too_many_arguments)]
fn main_card(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    part_u8: u8,
    id: &str,
    inst_fx: &[&EditorEffectSlot],
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
    part_output: u8,
) -> El {
    let (active_rack, active_slot, explicit_slot) = (
        selection.active_rack,
        selection.rack_fx_slot,
        state.selected_fx_slot,
    );
    let (fx_rows, hit) = compact_fx_list(
        ui,
        t,
        inst_fx,
        MAX_MAIN_FX,
        "No main effects",
        true,
        |fx| {
            format!(
                "ed-{part}-sf-graph-ifx-{}-{}",
                inst_rack_meta(fx.rack).1,
                fx.slot
            )
        },
        |fx| Some(inst_rack_meta(fx.rack).2),
        |fx| {
            active_rack == fx.rack
                && active_slot == fx.slot
                && explicit_slot == Some(usize::from(fx.slot))
        },
    );
    let mut child_hit = false;
    match hit {
        FxRowHit::None => {}
        FxRowHit::Bypass {
            rack,
            slot,
            bypassed,
        } => {
            child_hit = true;
            emit_edit(
                out,
                part,
                0,
                EditOp::SetEffectBypass {
                    scope: EditScope::Rack {
                        part: part_u8,
                        rack,
                    },
                    slot,
                    bypassed,
                },
            );
        }
        FxRowHit::Select { rack, slot } => {
            child_hit = true;
            selection.scope = EditScope::Rack {
                part: part_u8,
                rack,
            };
            selection.active_rack = rack;
            selection.rack_fx_slot = slot;
            state.selected_fx_slot = Some(usize::from(slot));
            selection.pillar = EditorPillar::Processing;
            state.sub_tab = WorkbenchTab::MixInspector;
            state.last_pillar = EditorPillar::Processing;
            state.setup_graph_open = false;
        }
    }
    if activated(ui, id) && !child_hit {
        state.setup_master_open = true;
        state.setup_graph_open = false;
    }

    let head = strip_nowrap(
        t,
        [
            row([ui::text(t, "Main", TextSize::Caption, TextTone::Primary)])
                .flex(1.0)
                .min_w(0),
            mono(t, &format!("{:+.1} dB", snap.instrument_volume_db)),
        ],
    )
    .align(Align::Center)
    .pad((TIGHT, 0.0))
    .h(CONTROL);
    let foot = strip_nowrap(
        t,
        [
            row([mono(
                t,
                OUT_LABELS
                    .get(usize::from(part_output.saturating_sub(1)))
                    .copied()
                    .unwrap_or("Main"),
            )])
            .flex(1.0)
            .min_w(0),
            if snap.active_voices > 0 {
                dot(t, Tone::Success)
            } else {
                row([])
            },
        ],
    )
    .align(Align::Center)
    .pad((TIGHT, 0.0))
    .h(CONTROL);

    channel_card(
        ui,
        t,
        id,
        OUT_W,
        state.setup_master_open,
        true,
        None,
        head,
        fx_rows,
        foot,
        format!("Main Output ({:+.1} dB)", snap.instrument_volume_db),
        "Main Output".to_owned(),
    )
}

#[allow(clippy::too_many_arguments)]
fn channel_card(
    ui: &Ui,
    t: &Tokens,
    id: &str,
    width: f32,
    selected: bool,
    heard: bool,
    stripe: Option<El>,
    head: El,
    fx_rows: Vec<El>,
    foot: El,
    tip: String,
    a11y_name: String,
) -> El {
    let mut rows = Vec::with_capacity(2 + fx_rows.len());
    rows.push(head);
    rows.extend(fx_rows);
    rows.push(foot);
    let stacked = ui::down(t, rows).min_w(0);
    let body = match stripe {
        Some(s) => row([s, stacked.flex(1.0)]).align(Align::Stretch),
        None => stacked,
    };
    let card = ui::region(
        t,
        if selected {
            Plane::Control
        } else {
            Plane::Panel
        },
        body,
    )
    .w(width)
    .shrink(0)
    .cursor(Cursor::Pointer)
    .tip(tip)
    .control(A11y::new(a11y_name, "button"))
    .id(id)
    .when(!heard, |e| e.opacity(UNHEARD_OPACITY));
    frame_node(ui, t, id, card, selected, None)
}

#[allow(clippy::too_many_arguments)]
fn compact_fx_list(
    ui: &mut Ui,
    t: &Tokens,
    effects: &[&EditorEffectSlot],
    limit: usize,
    empty_msg: &str,
    heard: bool,
    id_of: impl Fn(&EditorEffectSlot) -> String,
    tag_of: impl Fn(&EditorEffectSlot) -> Option<&'static str>,
    is_sel: impl Fn(&EditorEffectSlot) -> bool,
) -> (Vec<El>, FxRowHit) {
    if effects.is_empty() {
        return (
            vec![pad_row(ui::text(
                t,
                empty_msg,
                TextSize::Caption,
                TextTone::Secondary,
            ))],
            FxRowHit::None,
        );
    }
    let mut rows = Vec::with_capacity(effects.len().min(limit) + 1);
    let mut hit = FxRowHit::None;
    for &fx in effects.iter().take(limit) {
        let fx_id = id_of(fx);
        let byp_id = format!("{fx_id}-byp");
        if activated(ui, &byp_id) {
            hit = FxRowHit::Bypass {
                rack: fx.rack,
                slot: fx.slot,
                bypassed: !fx.bypassed,
            };
        } else if activated(ui, &fx_id) {
            hit = FxRowHit::Select {
                rack: fx.rack,
                slot: fx.slot,
            };
        }
        let mut parts = vec![
            bypass_dot(ui, t, &byp_id, &fx.kind, fx.bypassed),
            row([ui::text(
                t,
                &fx.kind,
                TextSize::Caption,
                if fx.bypassed || !heard {
                    TextTone::Secondary
                } else {
                    TextTone::Primary
                },
            )])
            .flex(1.0)
            .min_w(0),
        ];
        if let Some(tag) = tag_of(fx) {
            parts.push(ui::text(t, tag, TextSize::Caption, TextTone::Secondary).shrink(0));
        }
        let line = strip_nowrap(t, parts)
            .align(Align::Center)
            .pad((0.0, TIGHT, 0.0, 0.0))
            .h(CONTROL);
        let el = if is_sel(fx) {
            ui::region(t, Plane::Control, line)
        } else {
            line
        };
        rows.push(
            el.cursor(Cursor::Pointer)
                .tip(format!(
                    "{} (slot {}){}",
                    fx.kind,
                    usize::from(fx.slot) + 1,
                    if fx.bypassed { " [Bypassed]" } else { "" }
                ))
                .control(A11y::new(format!("Effect {}", fx.kind), "button"))
                .id(&fx_id)
                .when(fx.bypassed && heard, |e| e.opacity(BYPASSED_OPACITY)),
        );
    }
    if effects.len() > limit {
        rows.push(pad_row(ui::text(
            t,
            format!("+{} more", effects.len() - limit),
            TextSize::Caption,
            TextTone::Secondary,
        )));
    }
    (rows, hit)
}

fn bypass_dot(ui: &Ui, t: &Tokens, id: &str, kind: &str, bypassed: bool) -> El {
    let el = row![dot(
        t,
        if bypassed {
            Tone::Hairline
        } else {
            Tone::Success
        }
    )]
    .center()
    .size(BYP_W, CONTROL)
    .shrink(0)
    .cursor(Cursor::Pointer)
    .tip(if bypassed {
        format!("Enable {kind}")
    } else {
        format!("Bypass {kind}")
    })
    .control(
        A11y::new(format!("Bypass {kind}"), "switch").value(if bypassed {
            "bypassed"
        } else {
            "active"
        }),
    )
    .id(id);
    if ui.focus_visible(id) {
        ui::framed(t, el)
    } else {
        el
    }
}

fn mod_marks(t: &Tokens, routes: &[&EditorModRoute]) -> El {
    if routes.is_empty() {
        return row([]);
    }
    let mut marks: Vec<El> = routes
        .iter()
        .take(MAX_MOD_MARKS)
        .map(|r| {
            ui::color_mark(source_color(t, &r.source))
                .h(MOD_MARK_H)
                .when(r.bypassed, |e| e.opacity(DISABLED_OPACITY))
        })
        .collect();
    if routes.len() > MAX_MOD_MARKS {
        marks.push(ui::text(
            t,
            format!("+{}", routes.len() - MAX_MOD_MARKS),
            TextSize::Caption,
            TextTone::Secondary,
        ));
    }
    strip_nowrap(t, marks).align(Align::Center).shrink(0)
}

fn mod_badge(t: &Tokens, routes: &[&EditorModRoute]) -> El {
    let Some(r) = routes
        .iter()
        .copied()
        .filter(|r| !r.bypassed)
        .max_by(|a, b| a.depth.abs().total_cmp(&b.depth.abs()))
        .or_else(|| routes.first().copied())
    else {
        return row([]);
    };
    let text = if routes.len() == 1 {
        format!("{:+}%", (r.depth * 100.0).round() as i32)
    } else {
        format!("{}m", routes.len())
    };
    morf_kit::ink_text(
        t,
        text,
        Type::Caption,
        Face::Mono,
        source_color(t, &r.source),
    )
    .lines(1)
    .shrink(0)
    .when(r.bypassed, |e| e.opacity(DISABLED_OPACITY))
}

fn frame_node(ui: &Ui, t: &Tokens, id: &str, el: El, selected: bool, mod_rim: Option<Color>) -> El {
    if let Some(color) = mod_rim {
        rim(el, HAIR, color)
    } else if selected || ui.focus_visible(id) {
        ui::framed(t, el)
    } else {
        el
    }
}

fn candidate_groups(
    snap: &EditorSnapshot,
    focus: bool,
    active_group: Option<usize>,
    selected_bus: Option<usize>,
) -> Vec<usize> {
    if !focus {
        return (0..snap.groups.len()).collect();
    }
    if let Some(bus_idx) = selected_bus {
        let matched: Vec<usize> = snap
            .groups
            .iter()
            .enumerate()
            .filter(|(_, g)| g.bus == bus_idx)
            .map(|(i, _)| i)
            .collect();
        if !matched.is_empty() {
            return matched;
        }
    }
    if let Some(gid) = active_group
        && let Some(pos) = snap.groups.iter().position(|g| g.index == gid)
    {
        return vec![pos];
    }
    vec![0]
}

fn resolve_mod_highlight(
    snap: &EditorSnapshot,
    sel: &ModSelection,
) -> Option<(String, Option<(usize, usize)>)> {
    match sel {
        ModSelection::Source(name) if !name.is_empty() => Some((name.clone(), None)),
        ModSelection::Route { group, route } => snap
            .mod_routes
            .iter()
            .find(|r| r.group == *group && r.index == *route)
            .map(|r| (r.source.clone(), Some((*group, *route)))),
        _ => None,
    }
}

fn mod_hit_color(
    t: &Tokens,
    routes: &[&EditorModRoute],
    hl: Option<&(String, Option<(usize, usize)>)>,
) -> Option<Color> {
    let (src, specific) = hl?;
    routes
        .iter()
        .any(|r| match specific {
            Some((g, i)) => r.group == *g && r.index == *i,
            None => r.source.eq_ignore_ascii_case(src),
        })
        .then(|| source_color(t, src))
}

fn param_readout(fx: &EditorEffectSlot) -> String {
    match fx.params.first() {
        Some(p) if !p.display.is_empty() => p.display.clone(),
        Some(p) => format!("{:.0}%", p.norm * 100.0),
        None => format!("slot {}", usize::from(fx.slot) + 1),
    }
}

fn mod_tip(head: String, mods: &[&EditorModRoute]) -> String {
    if mods.is_empty() {
        return head;
    }
    let mut lines = vec![head];
    for r in mods.iter().take(6) {
        let pct = (r.depth * 100.0).round() as i32;
        lines.push(format!(
            "\u{b7} {} -> {} ({pct:+}%){}",
            r.source,
            mod_link::format_target_label(&r.target),
            if r.bypassed { " [off]" } else { "" }
        ));
    }
    if mods.len() > 6 {
        lines.push(format!("+{} more routes", mods.len() - 6));
    }
    lines.join("\n")
}

fn resolve_bus(snap: &EditorSnapshot, idx: usize) -> Option<&EditorBus> {
    snap.buses
        .iter()
        .find(|b| b.index == idx)
        .or_else(|| snap.buses.first())
}

const fn bus_audible(b: &EditorBus, any_solo: bool) -> bool {
    if any_solo { b.solo } else { !b.muted }
}

const fn group_audible(g: &EditorGroup, any_solo: bool, bus_ok: bool) -> bool {
    !g.purged && bus_ok && if any_solo { g.solo } else { !g.muted }
}

fn classify_group_insert(g: &EditorGroup, slot: u8) -> InsertSite {
    if let Some(bit) = 1u8.checked_shl(u32::from(slot)) {
        if g.voice_inserts & bit != 0 {
            return InsertSite::Voice;
        }
        if g.sum_inserts & bit != 0 {
            return InsertSite::Sum;
        }
    }
    InsertSite::Unconfirmed
}

const fn inst_rack_meta(rack: EditorRack) -> (u8, &'static str, &'static str) {
    match rack {
        EditorRack::Inserts => (0, "ins", "Ins"),
        EditorRack::Sends => (1, "snd", "Send"),
        EditorRack::Main => (2, "mst", "Main"),
        EditorRack::Group(_) | EditorRack::Bus(_) => (3, "fx", ""),
    }
}

const fn is_stem_output(output: u8) -> bool {
    output != 0 && output != BYPASS_INSERTS_OUTPUT
}

pub(super) fn format_bus_output(output: u8, part_output: u8) -> &'static str {
    match output {
        0 => "Main",
        BYPASS_INSERTS_OUTPUT => "Main (no ins)",
        DIRECT_MAIN_OUTPUT => "Direct",
        n => OUT_LABELS
            .get(usize::from(n) + usize::from(part_output.saturating_sub(1)))
            .copied()
            .unwrap_or("Stem"),
    }
}

fn route_target_slot(target: &str) -> Option<u8> {
    let key = target_key(target);
    if let Some(rest) = key.strip_prefix("fx:")
        && let Some((slot_str, _)) = rest.split_once(':')
        && let Ok(slot) = slot_str.trim().parse::<u8>()
        && slot < 8
    {
        return Some(slot);
    }
    if matches!(key.as_str(), "filter cutoff" | "filter resonance") {
        return Some(0);
    }
    if let Some(rest) = key.strip_prefix("filter ")
        && let Ok(n) = rest.split_whitespace().next()?.parse::<u8>()
        && (1..=8).contains(&n)
    {
        return Some(n - 1);
    }
    None
}

fn visible_window(total: usize, page: usize, size: usize) -> (usize, usize) {
    let size = size.max(1);
    let start = page.saturating_mul(size).min(total);
    (start, start.saturating_add(size).min(total))
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_target_slot_maps_effect_and_source_targets() {
        assert_eq!(route_target_slot("Filter Cutoff"), Some(0));
        assert_eq!(route_target_slot("Filter 3 Reso"), Some(2));
        assert_eq!(route_target_slot("fx:4:mix"), Some(4));
        assert_eq!(route_target_slot("fx:8:drive"), None);
        assert_eq!(route_target_slot("Volume"), None);
        assert_eq!(route_target_slot("LFO 2 Rate"), None);
    }

    #[test]
    fn classify_group_insert_uses_engine_bitmasks() {
        let g = EditorGroup {
            voice_inserts: 0b0011,
            sum_inserts: 0b1100,
            ..EditorGroup::default()
        };
        assert_eq!(classify_group_insert(&g, 0), InsertSite::Voice);
        assert_eq!(classify_group_insert(&g, 2), InsertSite::Sum);
        assert_eq!(classify_group_insert(&g, 4), InsertSite::Unconfirmed);
    }

    #[test]
    fn visible_window_and_audibility_invariants() {
        assert_eq!(visible_window(500, 0, MAX_VISIBLE_GROUPS), (0, 12));
        assert_eq!(visible_window(500, 41, MAX_VISIBLE_GROUPS), (492, 500));
        let b = EditorBus {
            muted: true,
            solo: true,
            ..EditorBus::default()
        };
        assert!(bus_audible(&b, true));
        assert!(!bus_audible(&b, false));
        let g = EditorGroup {
            purged: true,
            solo: true,
            ..EditorGroup::default()
        };
        assert!(!group_audible(&g, true, true));
        assert_eq!(format_bus_output(0, 1), "Main");
        assert_eq!(format_bus_output(1, 1), "st.2");
        assert_eq!(format_bus_output(1, 2), "st.3");
        assert_eq!(format_bus_output(DIRECT_MAIN_OUTPUT, 1), "Direct");
        assert_eq!(format_bus_output(BYPASS_INSERTS_OUTPUT, 1), "Main (no ins)");
    }
}
