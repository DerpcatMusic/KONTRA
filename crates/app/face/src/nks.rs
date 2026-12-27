//! Live Kontakt 8 NKS2 control parameter metadata (`$CONTROL_PAR_NKS_TYPE`,
//! `$CONTROL_PAR_NKS_STYLE`, `$CONTROL_PAR_NKS_NUM_VALUES`,
//! `$CONTROL_PAR_NKS_STR_VALUES`) and resolved NKS2 hardware navigation
//! snapshots joining [`kontra_engine::NksNavState`] with live UI controls.

use std::collections::HashMap;

use kontra_engine::NksNavState;
use kontra_ui_model as ui;

use crate::Props;

/// Kontakt 8 `$NI_NKS_TYPE_*` parameter behavior enumeration (`$CONTROL_PAR_NKS_TYPE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NksParamType {
    #[default]
    ContinuousUni = 0,
    ContinuousBi = 1,
    DiscreteUni = 2,
    DiscreteBi = 3,
    Toggle = 4,
}

impl NksParamType {
    #[must_use]
    pub const fn from_ksp(value: i32) -> Self {
        match value {
            1 => Self::ContinuousBi,
            2 => Self::DiscreteUni,
            3 => Self::DiscreteBi,
            4 => Self::Toggle,
            _ => Self::ContinuousUni,
        }
    }

    #[must_use]
    pub const fn is_discrete(self) -> bool {
        matches!(self, Self::DiscreteUni | Self::DiscreteBi | Self::Toggle)
    }

    #[must_use]
    pub const fn is_bipolar(self) -> bool {
        matches!(self, Self::ContinuousBi | Self::DiscreteBi)
    }
}

/// Kontakt 8 `$NI_NKS_STYLE_*` hardware OLED/browser presentation style (`$CONTROL_PAR_NKS_STYLE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NksParamStyle {
    #[default]
    Default = 0,
    Knob = 1,
    Value = 2,
    Menu = 3,
    Power = 4,
    TempoSync = 5,
    Waveform = 6,
    FilterType = 7,
}

impl NksParamStyle {
    #[must_use]
    pub const fn from_ksp(value: i32) -> Self {
        match value {
            1 => Self::Knob,
            2 => Self::Value,
            3 => Self::Menu,
            4 => Self::Power,
            5 => Self::TempoSync,
            6 => Self::Waveform,
            7 => Self::FilterType,
            _ => Self::Default,
        }
    }
}

/// Typed NKS2 parameter descriptor constructed live from `$CONTROL_PAR_NKS_*`
/// control parameters for hardware/DAW parameter mapping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NksControlMeta {
    pub widget: ui::WidgetRef,
    pub control_id: i32,
    pub name: String,
    pub nks_type: NksParamType,
    pub nks_style: NksParamStyle,
    /// Discrete step count declared via `$CONTROL_PAR_NKS_NUM_VALUES`.
    pub num_values: Option<i32>,
    /// Value display labels parsed from `$CONTROL_PAR_NKS_STR_VALUES`.
    pub str_values: Vec<String>,
    /// Preserved raw key/value pairs for diagnostics.
    pub raw_entries: Vec<(String, String)>,
}

impl NksControlMeta {
    /// Resolves the hardware display label for a discrete value index or
    /// normalized `0.0..=1.0` position.
    #[must_use]
    pub fn format_value_label(&self, index_or_unit: f64) -> Option<&str> {
        if self.str_values.is_empty() {
            return None;
        }
        let max_idx = self.str_values.len() - 1;
        let idx = if index_or_unit.is_finite() {
            if (0.0..=1.0).contains(&index_or_unit) && index_or_unit.fract() != 0.0 && max_idx > 0 {
                (index_or_unit * max_idx as f64).round() as usize
            } else {
                (index_or_unit.round().max(0.0) as usize).min(max_idx)
            }
        } else {
            0
        };
        self.str_values.get(idx).map(String::as_str)
    }

    /// Effective discrete value count (`num_values`, `str_values.len()`, or `2` for toggles).
    #[must_use]
    pub fn step_count(&self) -> Option<usize> {
        if let Some(n) = self.num_values.filter(|&n| n > 0) {
            return usize::try_from(n).ok();
        }
        if !self.str_values.is_empty() {
            return Some(self.str_values.len());
        }
        (self.nks_type == NksParamType::Toggle).then_some(2)
    }
}

/// Parses `$CONTROL_PAR_NKS_STR_VALUES` into individual discrete display labels.
///
/// Kontakt 8 scripts pass either pipe-separated (`"Off|Low|High"`), newline-separated,
/// comma-separated, or single display labels.
#[must_use]
pub fn parse_str_values(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let sep = if trimmed.contains('|') {
        '|'
    } else if trimmed.contains('\n') {
        '\n'
    } else if trimmed.contains(',') {
        ','
    } else {
        return vec![trimmed.to_owned()];
    };
    trimmed
        .split(sep)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Builds live [`NksControlMeta`] from a control's `$CONTROL_PAR_NKS_*` properties.
#[must_use]
pub(crate) fn extract_nks_control(
    widget: ui::WidgetRef,
    control_id: i32,
    display_name: &str,
    props: &Props<'_>,
) -> Option<NksControlMeta> {
    let raw_type = props.int("$CONTROL_PAR_NKS_TYPE");
    let raw_style = props.int("$CONTROL_PAR_NKS_STYLE");
    let num_values = props.int("$CONTROL_PAR_NKS_NUM_VALUES");
    let raw_str_values = props.text("$CONTROL_PAR_NKS_STR_VALUES");

    let mut raw_entries = Vec::new();
    for (&par, &val) in &props.ints {
        if is_nks_param(par) {
            raw_entries.push((par.to_owned(), val.to_string()));
        }
    }
    for (&par, &val) in &props.texts {
        if is_nks_param(par) {
            raw_entries.push((par.to_owned(), val.to_owned()));
        }
    }
    raw_entries.sort_by(|a, b| a.0.cmp(&b.0));

    if raw_type.is_none()
        && raw_style.is_none()
        && num_values.is_none()
        && raw_str_values.is_none()
        && raw_entries.is_empty()
    {
        return None;
    }

    let str_values = raw_str_values.map_or_else(Vec::new, parse_str_values);
    Some(NksControlMeta {
        widget,
        control_id,
        name: display_name.to_owned(),
        nks_type: raw_type.map_or(NksParamType::ContinuousUni, NksParamType::from_ksp),
        nks_style: raw_style.map_or(NksParamStyle::Default, NksParamStyle::from_ksp),
        num_values,
        str_values,
        raw_entries,
    })
}

pub(crate) fn is_nks_param(par: &str) -> bool {
    par.get(.."$CONTROL_PAR_NKS_".len())
        .is_some_and(|p| p.eq_ignore_ascii_case("$CONTROL_PAR_NKS_"))
}

/// Resolved hardware encoder slot combining [`kontra_engine::NksNavSlot`] with
/// live [`NksControlMeta`] from the instrument's UI controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NksNavSlotView {
    pub slot_index: usize,
    pub name: String,
    pub control_id: Option<i32>,
    pub par_value: i32,
    pub widget: Option<ui::WidgetRef>,
    pub nks_type: NksParamType,
    pub nks_style: NksParamStyle,
    pub num_values: Option<i32>,
    pub str_values: Vec<String>,
}

/// Resolved NKS2 navigation page snapshot for DAW/hardware controllers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NksNavPageView {
    pub page_index: usize,
    pub name: String,
    pub section: String,
    pub bank_id: i32,
    pub slots: Vec<NksNavSlotView>,
}

/// Complete NKS2 navigation & parameter-mapping snapshot across all active pages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NksNavSnapshot {
    pub active_page: usize,
    pub active_bank: i32,
    pub generation: u32,
    pub pages: Vec<NksNavPageView>,
}

impl NksNavSnapshot {
    /// Builds a resolved snapshot joining engine [`NksNavState`] with live
    /// [`NksControlMeta`] entries keyed by KSP control ID.
    #[must_use]
    pub fn build(nav: &NksNavState, controls_by_id: &HashMap<i32, &NksControlMeta>) -> Self {
        let mut pages = Vec::new();
        for (page_index, page) in nav.pages().iter().enumerate() {
            if !page.active {
                continue;
            }
            let mut slots = Vec::new();
            for (slot_index, slot) in page.slots.iter().enumerate() {
                if !slot.assigned {
                    continue;
                }
                let meta = slot
                    .control_id
                    .and_then(|cid| controls_by_id.get(&cid).copied());
                let name = if !slot.name_str().is_empty() {
                    slot.name_str().to_owned()
                } else if let Some(m) = meta {
                    m.name.clone()
                } else {
                    format!("Param {}", slot_index + 1)
                };
                slots.push(NksNavSlotView {
                    slot_index,
                    name,
                    control_id: slot.control_id,
                    par_value: slot.par_value,
                    widget: meta.map(|m| m.widget),
                    nks_type: meta.map_or(NksParamType::ContinuousUni, |m| m.nks_type),
                    nks_style: meta.map_or(NksParamStyle::Default, |m| m.nks_style),
                    num_values: meta.and_then(|m| m.num_values),
                    str_values: meta.map_or_else(Vec::new, |m| m.str_values.clone()),
                });
            }
            pages.push(NksNavPageView {
                page_index,
                name: page.name_str().to_owned(),
                section: page.section_str().to_owned(),
                bank_id: page.bank_id,
                slots,
            });
        }
        Self {
            active_page: nav.active_page_index(),
            active_bank: nav.active_bank(),
            generation: nav.generation(),
            pages,
        }
    }

    /// Returns the currently selected page view, if active.
    #[must_use]
    pub fn current_page(&self) -> Option<&NksNavPageView> {
        self.pages
            .iter()
            .find(|p| p.page_index == self.active_page)
            .or_else(|| self.pages.first())
    }
}
