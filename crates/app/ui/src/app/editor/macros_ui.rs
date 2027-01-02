//! Macro binding inspector: maps a macro to instrument or active-group targets
//! via `EditOp::BindMacro`, mounted directly inside the unified `Mod` tool when
//! a macro is active.

use kontra_design::ui::{
    self, ParamKind, Plane, PressTone, TextSize, TextTone, across, down, param, pick, press,
    region, text,
};
use kontra_design::{CONTROL, SPACE};
use kontra_protocol::edit::{EditOp, EditorMacro};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{ScalarValue, Tokens};

use super::super::Action;
use super::widgets::{WorkbenchUiState, emit_edit};

fn macro_target_options(active_group: Option<usize>) -> Vec<(String, String)> {
    let mut opts = vec![
        (
            "Instrument Volume (dB)".to_owned(),
            "editor:instrument.volume_db".to_owned(),
        ),
        (
            "Instrument Pan".to_owned(),
            "editor:instrument.pan".to_owned(),
        ),
        (
            "Instrument Tune (st)".to_owned(),
            "editor:instrument.tune".to_owned(),
        ),
    ];
    if let Some(g) = active_group {
        let g_num = g + 1;
        opts.extend([
            (
                format!("Group {g_num} Volume (dB)"),
                format!("editor:group.{g}.volume_db"),
            ),
            (
                format!("Group {g_num} Tune (st)"),
                format!("editor:group.{g}.tune"),
            ),
            (
                format!("Group {g_num} Env Attack (ms)"),
                format!("editor:group.{g}.env.attack_ms"),
            ),
            (
                format!("Group {g_num} Env Release (ms)"),
                format!("editor:group.{g}.env.release_ms"),
            ),
            (
                format!("Group {g_num} FX 1 Cutoff / P1"),
                format!("editor:fx.group.{g}.0.param.0"),
            ),
            (
                format!("Group {g_num} FX 1 Reso / P2"),
                format!("editor:fx.group.{g}.0.param.1"),
            ),
        ]);
    }
    opts.push((
        "Insert FX 1 Mix / P1".to_owned(),
        "editor:fx.inserts.0.param.0".to_owned(),
    ));
    opts
}

fn title_words(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, word) in s
        .split(['.', '_', '-'])
        .filter(|w| !w.is_empty())
        .enumerate()
    {
        if i > 0 {
            out.push(' ');
        }
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

fn display_macro_target(target_id: &str) -> String {
    let clean = target_id.trim().trim_start_matches("editor:");
    match clean {
        "instrument.volume_db" => return "Instrument Volume (dB)".to_owned(),
        "instrument.pan" => return "Instrument Pan".to_owned(),
        "instrument.tune" => return "Instrument Tune (st)".to_owned(),
        "fx.inserts.0.param.0" => return "Insert FX 1 Mix / P1".to_owned(),
        _ => {}
    }
    if let Some(rest) = clean.strip_prefix("group.") {
        let mut parts = rest.splitn(2, '.');
        if let (Some(idx_s), Some(field)) = (parts.next(), parts.next())
            && let Ok(g) = idx_s.parse::<usize>()
        {
            let label = match field {
                "volume_db" => "Volume (dB)".to_owned(),
                "tune" => "Tune (st)".to_owned(),
                "pan" => "Pan".to_owned(),
                "env.attack_ms" => "Env Attack (ms)".to_owned(),
                "env.release_ms" => "Env Release (ms)".to_owned(),
                other => title_words(other),
            };
            return format!("Group {} · {label}", g + 1);
        }
    }
    if let Some(rest) = clean.strip_prefix("fx.group.") {
        let segs: Vec<&str> = rest.split('.').collect();
        if let [g_s, slot_s, _, p_s, ..] = segs.as_slice()
            && let (Ok(g), Ok(slot), Ok(param_i)) = (
                g_s.parse::<usize>(),
                slot_s.parse::<usize>(),
                p_s.parse::<usize>(),
            )
        {
            let p_lbl = match param_i {
                0 => "Cutoff / P1".to_owned(),
                1 => "Reso / P2".to_owned(),
                n => format!("P{}", n + 1),
            };
            return format!("Group {} · FX {} {p_lbl}", g + 1, slot + 1);
        }
    }
    let trimmed = clean.trim_start_matches("inst.");
    if trimmed.is_empty() {
        "Unmapped".to_owned()
    } else {
        title_words(trimmed)
    }
}

fn parse_percent(raw: &str) -> Option<f64> {
    let trimmed = raw.trim().trim_end_matches('%').trim();
    trimmed
        .parse::<f64>()
        .ok()
        .map(|v| (v / 100.0).clamp(0.0, 1.0))
}

fn format_percent(v: f64) -> String {
    format!("{:.0}%", v * 100.0)
}

fn format_binding_range(min: f32, max: f32) -> String {
    if (-0.001..=1.001).contains(&min) && (-0.001..=1.001).contains(&max) {
        format!(
            "{} – {}",
            format_percent(f64::from(min)),
            format_percent(f64::from(max))
        )
    } else {
        format!("{min:.2} – {max:.2}")
    }
}

pub(super) fn macro_binding_editor(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    active_group: Option<usize>,
    m: &EditorMacro,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let options = macro_target_options(active_group);
    let labels: Vec<&str> = options.iter().map(|(l, _)| l.as_str()).collect();
    if state.macro_bind_target_idx >= labels.len() {
        state.macro_bind_target_idx = 0;
    }
    let tgt_r = pick(
        ui,
        t,
        &format!("ed-{part}-macro-bind-tgt"),
        "Macro target",
        &mut state.macro_bind_target_idx,
        &labels,
    );

    let mut min_val = f64::from(state.macro_bind_min);
    let min_r = param(
        ui,
        t,
        ParamKind::Bar,
        &mut ScalarValue::new(format!("ed-{part}-macro-bind-min"), &mut min_val, 0.0..=1.0)
            .label("Min")
            .default(0.0)
            .widest_text("100%")
            .format(format_percent)
            .parse(parse_percent),
        None,
    );
    if min_r.changed {
        state.macro_bind_min = min_val as f32;
    }

    let mut max_val = f64::from(state.macro_bind_max);
    let max_r = param(
        ui,
        t,
        ParamKind::Bar,
        &mut ScalarValue::new(format!("ed-{part}-macro-bind-max"), &mut max_val, 0.0..=1.0)
            .label("Max")
            .default(1.0)
            .widest_text("100%")
            .format(format_percent)
            .parse(parse_percent),
        None,
    );
    if max_r.changed {
        state.macro_bind_max = max_val as f32;
    }

    let bind_r = press(
        ui,
        t,
        format!("ed-{part}-macro-bind-add"),
        None,
        "+ Bind",
        PressTone::Primary,
    );
    if bind_r.changed {
        let target_id = options.get(state.macro_bind_target_idx).map_or_else(
            || "editor:instrument.volume_db".to_owned(),
            |(_, id)| id.clone(),
        );
        emit_edit(
            out,
            part,
            0,
            EditOp::BindMacro {
                macro_index: m.index,
                target_id,
                min: state.macro_bind_min,
                max: state.macro_bind_max,
            },
        );
    }

    let bind_row = region(
        t,
        Plane::Panel,
        across(
            t,
            [
                strip_nowrap(t, [text(t, &m.name, TextSize::Caption, TextTone::Primary)])
                    .align(Align::Center)
                    .pad((SPACE, 0.0))
                    .h(CONTROL)
                    .flex(1.0)
                    .min_w(0),
                tgt_r.el.flex(1.5).min_w(0),
                min_r.el.flex(1.0),
                max_r.el.flex(1.0),
                bind_r.el,
            ],
        ),
    );
    if m.bindings.is_empty() {
        return bind_row;
    }
    let bound: Vec<El> = m
        .bindings
        .iter()
        .map(|b| {
            let target = text(
                t,
                display_macro_target(&b.target_id),
                TextSize::Caption,
                TextTone::Primary,
            )
            .flex(1.0)
            .min_w(0);
            let range = ui::num(t, format_binding_range(b.min, b.max), "100% – 100%");
            strip_nowrap(t, [target, range])
                .align(Align::Center)
                .pad((SPACE, 0.0))
                .h(CONTROL)
                .shrink(0)
        })
        .collect();
    down(t, [bind_row, region(t, Plane::Panel, down(t, bound))])
}

#[cfg(test)]
mod tests {
    use kontra_design::Look;
    use kontra_protocol::edit::EditorMacroBinding;
    use morf_kit::testing::{Bench, centre};

    use super::*;

    #[test]
    fn display_macro_target_formats_editor_and_raw_group_paths_cleanly() {
        assert_eq!(
            display_macro_target("editor:instrument.volume_db"),
            "Instrument Volume (dB)"
        );
        assert_eq!(
            display_macro_target("group.0.filter.cutoff"),
            "Group 1 · Filter Cutoff"
        );
        assert_eq!(
            display_macro_target("editor:group.2.env.attack_ms"),
            "Group 3 · Env Attack (ms)"
        );
        assert_eq!(
            display_macro_target("editor:fx.group.0.1.param.0"),
            "Group 1 · FX 2 Cutoff / P1"
        );
        assert_eq!(display_macro_target(""), "Unmapped");
        assert_eq!(format_binding_range(0.25, 0.95), "25% – 95%");
    }

    #[test]
    fn macro_binding_editor_emits_bind_macro_edit_on_click() {
        let t = Look::GRAPHITE.kit();
        let m = EditorMacro {
            index: 1,
            name: "Expression".into(),
            value: 0.65,
            default_value: 0.5,
            bindings: vec![EditorMacroBinding {
                target_id: "group.0.filter.cutoff".into(),
                min: 0.25,
                max: 0.95,
            }],
        };
        let mut state = WorkbenchUiState::default();
        let mut out = Vec::new();
        let mut bench = Bench::new((1000.0, 240.0));
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut build = |ui: &mut Ui| {
            macro_binding_editor(ui, &t, 0, Some(0), &m, &mut state, &mut out).w(1000.0)
        };
        bench.frame(Input::default(), &mut build);
        bench.frame(Input::default(), &mut build);
        let add = bench.rect("ed-0-macro-bind-add");
        bench.click(centre(add), &mut build);
        assert!(out.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::BindMacro { macro_index: 1, .. },
                ..
            }
        )));
    }
}
