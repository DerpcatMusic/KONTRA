//! Shared `MockLooks` / `MockControl` test helper for `kontra-face` unit and integration tests.

use std::collections::HashMap;

use kontra_engine::{ControlLook, Key, Page, Text};

use crate::Looks;

/// Per-control state stored inside [`MockLooks`].
#[derive(Clone, Debug, Default)]
pub struct MockControl {
    pub value: Option<i64>,
    pub pars: Vec<(i32, i32)>,
    pub texts: Vec<(i32, Text)>,
    pub generation: u32,
}

/// Minimal in-memory [`Looks`] implementation shared by `kontra-face` tests.
pub struct MockLooks {
    pub page: Page,
    pub controls: HashMap<i32, MockControl>,
    pub cells: HashMap<usize, i64>,
    /// When `true`, [`Looks::control_look`] returns an empty [`ControlLook`] for
    /// unconfigured control IDs (matching unit tests that only set sparse pars).
    /// When `false`, unknown control IDs return `None`.
    pub default_control: bool,
}

impl Default for MockLooks {
    fn default() -> Self {
        Self {
            page: Page {
                skin_offset: 0,
                color: None,
                height_rows: None,
                height_px: None,
                width_px: None,
                performance: true,
                title: Text::EMPTY,
                wallpaper: Text::EMPTY,
                wallpaper_frame: 0,
                icon: Text::EMPTY,
                icon_hide: 0,
            },
            controls: HashMap::new(),
            cells: HashMap::new(),
            default_control: true,
        }
    }
}

impl MockLooks {
    /// Strict mock with explicit page pixel dimensions (`control_look` returns `None`
    /// for control IDs not inserted into [`Self::controls`]).
    #[must_use]
    pub fn new(width: i32, height: i32) -> Self {
        let mut this = Self {
            default_control: false,
            ..Self::default()
        };
        this.page.width_px = Some(width);
        this.page.height_px = Some(height);
        this
    }

    pub fn set(&mut self, id: i32, par: i32, value: i32) {
        let ctrl = self.controls.entry(id).or_default();
        if let Some((_, cur)) = ctrl.pars.iter_mut().find(|(p, _)| *p == par) {
            *cur = value;
        } else {
            ctrl.pars.push((par, value));
        }
        ctrl.generation += 1;
    }

    pub fn set_text(&mut self, id: i32, par: i32, text: &str) {
        let ctrl = self.controls.entry(id).or_default();
        let val = Text::from_str_cut(text).0;
        if let Some((_, cur)) = ctrl.texts.iter_mut().find(|(p, _)| *p == par) {
            *cur = val;
        } else {
            ctrl.texts.push((par, val));
        }
        ctrl.generation += 1;
    }

    pub fn set_value(&mut self, id: i32, value: i64) {
        self.controls.entry(id).or_default().value = Some(value);
    }
}

impl Looks for MockLooks {
    fn control_look(&self, _slot: u8, id: i32) -> Option<ControlLook<'_>> {
        if let Some(c) = self.controls.get(&id) {
            Some(ControlLook {
                value: c.value,
                pars: &c.pars,
                texts: &c.texts,
                menu: &[],
                generation: c.generation,
            })
        } else if self.default_control {
            Some(ControlLook {
                value: None,
                pars: &[],
                texts: &[],
                menu: &[],
                generation: 0,
            })
        } else {
            None
        }
    }

    fn script_cell_in(&self, _slot: u8, n: usize) -> Option<i64> {
        Some(self.cells.get(&n).copied().unwrap_or(0))
    }

    fn script_text_in(&self, _slot: u8, _n: usize) -> Option<&str> {
        None
    }

    fn page(&self, _slot: u8) -> Option<&Page> {
        Some(&self.page)
    }

    fn font(&self, _slot: u8, _id: i32) -> Option<&str> {
        None
    }

    fn keys(&self) -> &[Key] {
        &[]
    }

    fn pressed_support(&self) -> bool {
        false
    }

    fn message(&self) -> &str {
        ""
    }
}
