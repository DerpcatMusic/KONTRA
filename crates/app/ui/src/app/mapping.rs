//! A part's mapping: filterable groups, key × velocity zone grid, stacked
//! zones under the clicked cell, and picked-zone detail with audition.

use kontra_design::{ZoneBox, mapping_grid_ranged};
use morf::prelude::*;

use super::rack::pan_text;
use super::{Action, Part, View, Zone};
use crate::keyboard::note_name;
use crate::kit::{self, button, field, list_row, section};
use crate::theme::{HAIR, SPACE, TEXT, TIGHT, part_color, secondary};

pub(super) fn view(ui: &mut Ui, p: &Part, n: usize, v: &mut View, out: &mut Vec<Action>) -> El {
    if p.zones.is_empty() {
        return col![
            section("Mapping"),
            body("This instrument maps no zones.").fill(secondary())
        ]
        .gap(SPACE)
        .align(Align::Start)
        .pad(SPACE);
    }
    let shown: Vec<usize> = (0..p.zones.len())
        .filter(|&z| {
            v.mapping_group
                .is_none_or(|g| p.zones.get(z).is_some_and(|z| z.group == g))
        })
        .collect();
    let groups = groups(ui, p, n, v);
    let grid = grid(ui, p, n, &shown, v, out);
    let under = under(ui, p, n, v);
    let detail = detail(ui, p, n, v, out);
    col![
        row![groups, col![grid, under].gap(SPACE).grow(1).min_w(0)]
            .gap(SPACE)
            .align(Align::Start),
        detail
    ]
    .gap(SPACE)
    .w(Len::Pct(100.))
}

fn groups(ui: &mut Ui, p: &Part, n: usize, v: &mut View) -> El {
    let search = field(
        ui,
        format!("part-{n}-group-search"),
        "Filter groups",
        &mut v.mapping_search,
    );
    let all = list_row(
        ui,
        format!("part-{n}-group-all"),
        ("All groups", ""),
        None,
        v.mapping_group.is_none(),
    );
    if all.changed {
        v.mapping_group = None;
    }
    let needle = v.mapping_search.to_lowercase();
    let mut rows = vec![search.el, all.el];
    for (g, name) in p.groups.iter().enumerate() {
        if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
            continue;
        }
        let count = p.zones.iter().filter(|z| z.group == g).count().to_string();
        let r = list_row(
            ui,
            format!("part-{n}-group-{g}"),
            (name, &count),
            Some(part_color(g)),
            v.mapping_group == Some(g),
        );
        if r.changed {
            v.mapping_group = Some(g);
        }
        rows.push(r.el);
    }
    col(rows)
        .gap(HAIR)
        .w(TEXT * 13.)
        .h(TEXT * 22.)
        .shrink(0)
        .scroll()
        .id(format!("part-{n}-groups"))
}

fn span(zones: &[&Zone]) -> (u8, u8) {
    let lo = zones.iter().map(|z| z.keys.0).min().unwrap_or(36);
    let hi = zones.iter().map(|z| z.keys.1).max().unwrap_or(96);
    (lo - lo % 12, (hi - hi % 12 + 11).min(127))
}

fn holding(p: &Part, zones: &[usize], (key, vel): (u8, u8)) -> Vec<usize> {
    zones
        .iter()
        .copied()
        .filter(|&z| {
            p.zones.get(z).is_some_and(|z| {
                (z.keys.0..=z.keys.1).contains(&key)
                    && (z.velocities.0..=z.velocities.1).contains(&vel)
            })
        })
        .collect()
}

#[derive(Default)]
struct GridInteractState {
    prev_buttons: bool,
    epoch: u64,
}

fn grid(
    ui: &mut Ui,
    p: &Part,
    n: usize,
    shown: &[usize],
    v: &mut View,
    out: &mut Vec<Action>,
) -> El {
    use std::hash::{Hash, Hasher};

    let id = format!("part-{n}-map");
    let height = TEXT * 16.0;
    let buttons_now = !ui.last_buttons().is_empty();
    let other_input = ui.clicked(id.as_str()) || ui.active(id.as_str()) || !ui.keys().is_empty();
    let interact_gen = {
        let st = ui.local::<GridInteractState>(format!("part-{n}-map-interact"));
        let active_input = buttons_now || st.prev_buttons || other_input;
        st.prev_buttons = buttons_now;
        if active_input {
            st.epoch = st.epoch.wrapping_add(1);
        }
        st.epoch
    };
    let memo_slot = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (0x4B4F_4E54_5241_AA01u64, "mapping-grid", n).hash(&mut h);
        h.finish()
    };
    let grid_key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let rect_bits = ui.rect(id.as_str()).map(|r| (r.w.to_bits(), r.h.to_bits()));
        (
            n,
            p.zones.len(),
            p.zones.as_ptr() as usize,
            p.groups.len(),
            shown.len(),
            shown.first().copied(),
            shown.last().copied(),
            v.mapping_zone,
            v.mapping_group,
            rect_bits,
            interact_gen,
        )
            .hash(&mut h);
        h.finish()
    };

    ui.memo(memo_slot, grid_key, |ui| {
        let visible: Vec<&Zone> = shown.iter().filter_map(|&z| p.zones.get(z)).collect();
        let (lo, hi) = span(&visible);
        let boxes: Vec<(ZoneBox, Color)> = shown
            .iter()
            .filter_map(|&z| {
                let zone = p.zones.get(z)?;
                Some((
                    ZoneBox {
                        index: z,
                        key_lo: zone.keys.0,
                        key_hi: zone.keys.1,
                        vel_lo: zone.velocities.0,
                        vel_hi: zone.velocities.1,
                    },
                    part_color(zone.group),
                ))
            })
            .collect();
        let (map, picked) = mapping_grid_ranged(ui, &id, &boxes, (lo, hi), v.mapping_zone, height);
        if let Some(zone) = picked {
            v.mapping_zone = Some(zone);
            if let Some(z) = p.zones.get(zone) {
                v.mapping_cell = Some((z.keys.0, z.velocities.1));
            }
            out.push(Action::Audition { part: n, zone });
        }
        col![
            row![
                caption(format!(
                    "{} zones · {} groups",
                    p.zones.len(),
                    p.groups.len()
                ))
                .fill(secondary()),
                spacer(),
                caption(format!("{}–{}", note_name(lo), note_name(hi))).fill(secondary()),
            ],
            row![
                col![
                    caption("127").fill(secondary()),
                    spacer(),
                    caption("1").fill(secondary())
                ]
                .h(height)
                .align(Align::End),
                map.tip("Click a zone to select and audition"),
            ]
            .gap(TIGHT),
        ]
        .gap(TIGHT)
        .w(Len::Pct(100.))
    })
}

fn under(ui: &mut Ui, p: &Part, n: usize, v: &mut View) -> El {
    let Some(cell) = v.mapping_cell else {
        return spacer().h(0);
    };
    let all: Vec<usize> = (0..p.zones.len()).collect();
    let mut rows = vec![section(format!(
        "Zones under {} · velocity {}",
        note_name(cell.0),
        cell.1
    ))];
    for z in holding(p, &all, cell) {
        let Some(zone) = p.zones.get(z) else { continue };
        let at = format!(
            "{}–{} / {}–{}",
            note_name(zone.keys.0),
            note_name(zone.keys.1),
            zone.velocities.0,
            zone.velocities.1
        );
        let r = list_row(
            ui,
            format!("part-{n}-zone-{z}"),
            (&zone.sample, &at),
            Some(part_color(zone.group)),
            v.mapping_zone == Some(z),
        );
        if r.changed {
            v.mapping_zone = Some(z);
        }
        rows.push(r.el);
    }
    col(rows).gap(HAIR).w(Len::Pct(100.))
}

fn detail(ui: &mut Ui, p: &Part, n: usize, v: &View, out: &mut Vec<Action>) -> El {
    let Some((z, zone)) = v.mapping_zone.and_then(|z| Some((z, p.zones.get(z)?))) else {
        return caption("Pick a zone on the grid to see it here.").fill(secondary());
    };
    let play = button(ui, format!("part-{n}-audition"), "Audition", false);
    if play.changed {
        out.push(Action::Audition { part: n, zone: z });
    }
    let line = format!(
        "Root {} · Tune {:+.0} ct · Volume {:+.1} dB · Pan {}",
        note_name(zone.root),
        zone.tune,
        zone.volume,
        pan_text(zone.pan)
    );
    kit::strip(vec![
        col![
            body(zone.sample.clone())
                .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
                .lines(1)
                .min_w(0)
                .tip(zone.sample.clone()),
            caption(line).fill(secondary()),
        ]
        .gap(HAIR)
        .align(Align::Start)
        .grow(1)
        .min_w(0),
        play.el,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_spans_whole_octaves_and_finds_the_zones_under_a_cell() {
        let zone = |group, keys, velocities| Zone {
            group,
            keys,
            velocities,
            ..Zone::default()
        };
        let p = Part {
            zones: vec![
                zone(0, (40, 50), (1, 64)),
                zone(1, (40, 50), (65, 127)),
                zone(1, (45, 70), (1, 127)),
            ],
            ..Part::default()
        };
        let all: Vec<&Zone> = p.zones.iter().collect();
        assert_eq!(span(&all), (36, 71));
        assert_eq!(holding(&p, &[0, 1, 2], (46, 30)), [0, 2]);
        assert_eq!(holding(&p, &[0, 1, 2], (46, 100)), [1, 2]);
        assert_eq!(holding(&p, &[1], (46, 30)), Vec::<usize>::new());
    }
}
