//! Declarative, vendor-neutral Performance UI and Macro Page schema for
//! `.kontra` v2 instruments.
//!
//! Widgets bind to parameters and macros by stable semantic string IDs (never
//! vendor control numbers or pixel-baked skins), allowing clean rendering in
//! any host theme and non-destructive delta presets.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Current schema version for [`NativeUiSpec`].
pub const UI_SCHEMA_VERSION: u16 = 2;

const fn default_ui_version() -> u16 {
    UI_SCHEMA_VERSION
}

const fn default_true() -> bool {
    true
}

const fn default_one_f32() -> f32 {
    1.0
}

const fn default_canvas_w() -> f32 {
    960.0
}

const fn default_canvas_h() -> f32 {
    540.0
}

const fn default_min_db() -> f32 {
    -60.0
}

const fn default_max_db() -> f32 {
    6.0
}

const fn default_font_size() -> f32 {
    13.0
}

const fn default_unit_range() -> [f32; 2] {
    [0.0, 1.0]
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_true(v: &bool) -> bool {
    *v
}

/// Top-level declarative Performance UI specification (stored as `ui.toml` in
/// unpacked `.kontra.d/` folders or in the UI slot of `.kontra` v2 bundles).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NativeUiSpec {
    #[serde(default = "default_ui_version")]
    pub version: u16,
    #[serde(default)]
    pub canvas: UiSizeSpec,
    #[serde(default)]
    pub theme: UiThemeSpec,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub macros: Vec<MacroControlSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<MacroPageSpec>,
}

impl Default for NativeUiSpec {
    fn default() -> Self {
        Self {
            version: UI_SCHEMA_VERSION,
            canvas: UiSizeSpec::default(),
            theme: UiThemeSpec::default(),
            macros: Vec::new(),
            pages: Vec::new(),
        }
    }
}

/// Logical canvas dimensions in device-independent points.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiSizeSpec {
    #[serde(default = "default_canvas_w")]
    pub width: f32,
    #[serde(default = "default_canvas_h")]
    pub height: f32,
}

impl Default for UiSizeSpec {
    fn default() -> Self {
        Self {
            width: default_canvas_w(),
            height: default_canvas_h(),
        }
    }
}

/// Layout rectangle in logical page coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UiRectSpec {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Declarative styling tokens decoupled from any host UI toolkit.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UiThemeSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_radius_px: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing_px: Option<f32>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tokens: BTreeMap<String, String>,
}

/// Response curve mapping a normalized `0..=1` macro position to a target range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "curve", rename_all = "snake_case")]
pub enum MacroCurveSpec {
    #[default]
    Linear,
    Exponential,
    Logarithmic,
    Power {
        #[serde(default = "default_one_f32")]
        exponent: f32,
    },
    SCurve {
        #[serde(default = "default_one_f32")]
        tension: f32,
    },
    Stepped {
        steps: u16,
    },
}

/// Single target binding inside a 1-to-N [`MacroControlSpec`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MacroBindingSpec {
    /// Semantic target parameter ID (e.g. `"group.0.filter.0.cutoff"`).
    pub target_id: String,
    #[serde(default)]
    pub min: f32,
    #[serde(default = "default_one_f32")]
    pub max: f32,
    #[serde(default)]
    pub curve: MacroCurveSpec,
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert: bool,
}

impl MacroBindingSpec {
    /// Evaluates the mapped target value for a normalized macro position in `0..=1`.
    #[must_use]
    pub fn eval(&self, macro_norm: f32) -> f32 {
        let mut t = macro_norm.clamp(0.0, 1.0);
        if self.invert {
            t = 1.0 - t;
        }
        let shaped = match self.curve {
            MacroCurveSpec::Linear => t,
            MacroCurveSpec::Exponential => {
                if self.min > 0.0 && self.max > 0.0 {
                    return self.min * (self.max / self.min).powf(t);
                }
                t * t
            }
            MacroCurveSpec::Logarithmic => 1.0 - (1.0 - t) * (1.0 - t),
            MacroCurveSpec::Power { exponent } => {
                let p = if exponent.is_finite() && exponent > 0.0 {
                    exponent
                } else {
                    1.0
                };
                t.powf(p)
            }
            MacroCurveSpec::SCurve { tension } => {
                let k = if tension.is_finite() && tension > 0.0 {
                    tension
                } else {
                    1.0
                };
                let smooth = t * t * (3.0 - 2.0 * t);
                t + (smooth - t) * k.min(1.0)
            }
            MacroCurveSpec::Stepped { steps } => {
                if steps <= 1 {
                    0.0
                } else {
                    let max_step = f32::from(steps - 1);
                    (t * max_step).round() / max_step
                }
            }
        };
        self.min + (self.max - self.min) * shaped
    }
}

/// A 1-to-N macro control driving zero or more semantic parameter bindings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MacroControlSpec {
    /// Stable semantic ID referenced by widgets and delta presets (e.g. `"macro.brightness"`).
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub default: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub bipolar: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<MacroBindingSpec>,
}

/// One performance or macro page inside [`NativeUiSpec`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MacroPageSpec {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_token: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widgets: Vec<UiWidgetSpec>,
}

/// Orientation for sliders and level meters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiOrientationSpec {
    #[default]
    Vertical,
    Horizontal,
}

/// Horizontal text alignment for labels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiAlignSpec {
    #[default]
    Left,
    Center,
    Right,
}

/// Widget variant definitions for declarative Performance UI pages.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiWidgetKindSpec {
    Knob {
        #[serde(default)]
        min: f32,
        #[serde(default = "default_one_f32")]
        max: f32,
        #[serde(default)]
        default: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f32>,
        #[serde(default, skip_serializing_if = "is_false")]
        bipolar: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    Slider {
        #[serde(default)]
        orientation: UiOrientationSpec,
        #[serde(default)]
        min: f32,
        #[serde(default = "default_one_f32")]
        max: f32,
        #[serde(default)]
        default: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    Toggle {
        #[serde(default, skip_serializing_if = "is_false")]
        default: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        momentary: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on_label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        off_label: Option<String>,
    },
    Menu {
        #[serde(default)]
        options: Vec<String>,
        #[serde(default)]
        default_index: usize,
    },
    Xy {
        x_binding_id: String,
        y_binding_id: String,
        #[serde(default = "default_unit_range")]
        x_range: [f32; 2],
        #[serde(default = "default_unit_range")]
        y_range: [f32; 2],
        #[serde(default)]
        default_x: f32,
        #[serde(default)]
        default_y: f32,
    },
    Label {
        #[serde(default)]
        text: String,
        #[serde(default)]
        align: UiAlignSpec,
        #[serde(default = "default_font_size")]
        font_size: f32,
    },
    Meter {
        tap_id: String,
        #[serde(default)]
        orientation: UiOrientationSpec,
        #[serde(default = "default_min_db")]
        min_db: f32,
        #[serde(default = "default_max_db")]
        max_db: f32,
        #[serde(default = "default_true", skip_serializing_if = "is_true")]
        peak_hold: bool,
    },
    PageSwitch {
        target_page_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_style_token: Option<String>,
    },
}

/// One positioned, semantic-ID-bound widget on a [`MacroPageSpec`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiWidgetSpec {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_id: Option<String>,
    pub rect: UiRectSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_token: Option<String>,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub visible: bool,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(flatten)]
    pub kind: UiWidgetKindSpec,
}

/// Structural issue discovered by [`NativeUiSpec::validate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiValidationIssue {
    pub location: String,
    pub detail: String,
}

impl NativeUiSpec {
    /// Serializes this UI specification to pretty TOML.
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    /// Parses a UI specification from TOML.
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Serializes this UI specification to pretty JSON.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Parses a UI specification from JSON.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// Checks structural invariants: unique page/widget/macro IDs, valid numeric
    /// ranges and defaults, non-empty menus, and valid [`UiWidgetKindSpec::PageSwitch`] targets.
    #[must_use]
    pub fn validate(&self) -> Vec<UiValidationIssue> {
        let mut issues = Vec::new();
        let mut macro_ids = BTreeSet::new();
        for (mi, m) in self.macros.iter().enumerate() {
            if m.id.trim().is_empty() {
                issues.push(UiValidationIssue {
                    location: format!("macros[{mi}]"),
                    detail: "macro id must not be empty".into(),
                });
            } else if !macro_ids.insert(m.id.clone()) {
                issues.push(UiValidationIssue {
                    location: format!("macros[{mi}]"),
                    detail: format!("duplicate macro id `{}`", m.id),
                });
            }
            if !m.default.is_finite() || !(0.0..=1.0).contains(&m.default) {
                issues.push(UiValidationIssue {
                    location: format!("macros[{}]", m.id),
                    detail: format!("macro default {} outside 0.0..=1.0", m.default),
                });
            }
            for (bi, b) in m.bindings.iter().enumerate() {
                if b.target_id.trim().is_empty() {
                    issues.push(UiValidationIssue {
                        location: format!("macros[{}].bindings[{bi}]", m.id),
                        detail: "macro binding target_id must not be empty".into(),
                    });
                }
                if !b.min.is_finite() || !b.max.is_finite() {
                    issues.push(UiValidationIssue {
                        location: format!("macros[{}].bindings[{bi}]", m.id),
                        detail: "macro binding min/max must be finite".into(),
                    });
                }
            }
        }

        let mut page_ids = BTreeSet::new();
        for (pi, page) in self.pages.iter().enumerate() {
            if page.id.trim().is_empty() {
                issues.push(UiValidationIssue {
                    location: format!("pages[{pi}]"),
                    detail: "page id must not be empty".into(),
                });
            } else if !page_ids.insert(page.id.clone()) {
                issues.push(UiValidationIssue {
                    location: format!("pages[{pi}]"),
                    detail: format!("duplicate page id `{}`", page.id),
                });
            }
        }

        let mut widget_ids = BTreeSet::new();
        for page in &self.pages {
            for (wi, w) in page.widgets.iter().enumerate() {
                let loc = format!("pages[{}].widgets[{}]", page.id, w.id);
                if w.id.trim().is_empty() {
                    issues.push(UiValidationIssue {
                        location: format!("pages[{}].widgets[{wi}]", page.id),
                        detail: "widget id must not be empty".into(),
                    });
                } else if !widget_ids.insert(w.id.clone()) {
                    issues.push(UiValidationIssue {
                        location: loc.clone(),
                        detail: format!("duplicate widget id `{}`", w.id),
                    });
                }
                if w.rect.w <= 0.0 || w.rect.h <= 0.0 {
                    issues.push(UiValidationIssue {
                        location: loc.clone(),
                        detail: format!("widget has non-positive size ({}x{})", w.rect.w, w.rect.h),
                    });
                }
                match &w.kind {
                    UiWidgetKindSpec::Knob {
                        min, max, default, ..
                    }
                    | UiWidgetKindSpec::Slider {
                        min, max, default, ..
                    } => {
                        if !min.is_finite() || !max.is_finite() || min >= max {
                            issues.push(UiValidationIssue {
                                location: loc.clone(),
                                detail: format!("invalid control range [{min}, {max}]"),
                            });
                        } else if !default.is_finite() || *default < *min || *default > *max {
                            issues.push(UiValidationIssue {
                                location: loc,
                                detail: format!("default {default} outside [{min}, {max}]"),
                            });
                        }
                    }
                    UiWidgetKindSpec::Menu {
                        options,
                        default_index,
                    } => {
                        if options.is_empty() {
                            issues.push(UiValidationIssue {
                                location: loc,
                                detail: "menu has no options".into(),
                            });
                        } else if *default_index >= options.len() {
                            issues.push(UiValidationIssue {
                                location: loc,
                                detail: format!(
                                    "menu default_index {default_index} out of bounds (len {})",
                                    options.len()
                                ),
                            });
                        }
                    }
                    UiWidgetKindSpec::Xy {
                        x_binding_id,
                        y_binding_id,
                        x_range,
                        y_range,
                        ..
                    } => {
                        if x_binding_id.trim().is_empty() || y_binding_id.trim().is_empty() {
                            issues.push(UiValidationIssue {
                                location: loc.clone(),
                                detail: "XY pad requires non-empty x_binding_id and y_binding_id"
                                    .into(),
                            });
                        }
                        if x_range[0] >= x_range[1] || y_range[0] >= y_range[1] {
                            issues.push(UiValidationIssue {
                                location: loc,
                                detail: "XY pad ranges must have min < max".into(),
                            });
                        }
                    }
                    UiWidgetKindSpec::Meter {
                        tap_id,
                        min_db,
                        max_db,
                        ..
                    } => {
                        if tap_id.trim().is_empty() {
                            issues.push(UiValidationIssue {
                                location: loc.clone(),
                                detail: "meter requires non-empty tap_id".into(),
                            });
                        }
                        if min_db >= max_db {
                            issues.push(UiValidationIssue {
                                location: loc,
                                detail: format!("meter range [{min_db}, {max_db}] invalid"),
                            });
                        }
                    }
                    UiWidgetKindSpec::PageSwitch { target_page_id, .. } => {
                        if !page_ids.contains(target_page_id) {
                            issues.push(UiValidationIssue {
                                location: loc,
                                detail: format!(
                                    "page switch targets unknown page `{target_page_id}`"
                                ),
                            });
                        }
                    }
                    UiWidgetKindSpec::Toggle { .. } | UiWidgetKindSpec::Label { .. } => {}
                }
            }
        }
        issues
    }
}
