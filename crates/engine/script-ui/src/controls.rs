//! A script's controls as its calls address them: UI ids, value cells, and
//! control parameters (`get_control_par`, `set_control_par`, `_arr`, menus).

use kontra_vm::{Action, HostCall, HostValue, Text};

use crate::{LookPars, Store, cell, cell_mut, upsert_par};

/// The script's UI controls as the engine sees them: ids, and where values live.
#[derive(Clone, Debug, Default)]
pub struct Controls {
    pub first: i32,
    pub value_par: i32,
    pub num_items_par: i32,
    pub selected_item_par: i32,
    pub cells: Vec<Option<u32>>,
    pub steps: Vec<u32>,
    pub entries: Vec<u32>,
    pub by_cell: Vec<(u32, u32)>,
    pub menus: Vec<u32>,
    pub look: LookPars,
    pub key_pars: [i32; 3],
    pub kinds: Vec<u8>,
    pub declared_grid: Vec<[i32; 2]>,
    pub shape_pars: [i32; 3],
    pub laws: Vec<ParLaw>,
    pub names: Vec<Box<str>>,
    pub named: Vec<(i32, u8)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParLaw {
    pub par: i32,
    pub kind: u8,
    pub unset: i32,
    pub write: ParWrite,
    pub read: ParRead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParRead {
    Stored,
    Unset,
    Opaque,
    Cell,
    Inherit { from: i32, or: i32, opaque: bool },
}

const OPAQUE: i32 = 0xff00_0000_u32 as i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParWrite {
    Keep,
    Byte,
    Flag,
    Within(i32, i32),
    AtLeast(i32),
    Once,
}

const DEFAULT_SIZE: [i32; 2] = [87, 18];

impl Controls {
    #[must_use]
    pub fn of_cell(&self, cell: u32) -> Option<usize> {
        let at = self.by_cell.binary_search_by_key(&cell, |&(c, _)| c).ok()?;
        self.by_cell.get(at).map(|&(_, n)| n as usize)
    }

    fn unset(&self, n: usize, par: i32) -> i32 {
        let kind = self.kinds.get(n).copied().unwrap_or(0);
        let grid = self.declared_grid.get(n).copied().unwrap_or([0, 0]);
        if kind != 0 {
            if par == self.look.grid_width && grid[0] > 0 {
                return grid[0];
            }
            if par == self.look.grid_height && grid[1] > 0 {
                return grid[1];
            }
        }
        match self
            .shape_pars
            .iter()
            .position(|&p| p == par && p != i32::MIN)
        {
            Some(0) => i32::from(kind),
            Some(at) if kind != 0 => {
                let axis = at - 1;
                let cells = grid.get(axis).copied().unwrap_or(0);
                if cells > 1 {
                    cells.saturating_mul(if axis == 0 { 92 } else { 21 })
                } else {
                    DEFAULT_SIZE.get(axis).copied().unwrap_or(0)
                }
            }
            _ => self.law(n, par).map_or(0, |l| l.unset),
        }
    }

    fn law(&self, n: usize, par: i32) -> Option<&ParLaw> {
        let kind = self.kinds.get(n).copied().filter(|&k| k != 0)?;
        self.laws
            .iter()
            .find(|l| l.par == par && (l.kind == kind || l.kind == 0))
    }

    fn named(&self, n: usize, par: i32) -> Option<&str> {
        let kind = self.kinds.get(n).copied().filter(|&k| k != 0)?;
        self.named
            .iter()
            .any(|&(p, k)| p == par && (k == kind || k == 0))
            .then(|| self.names.get(n).map(|s| &**s))
            .flatten()
    }

    #[must_use]
    pub fn index(&self, id: i32) -> Option<usize> {
        let n = usize::try_from(id.checked_sub(self.first)?).ok()?;
        (n < self.cells.len()).then_some(n)
    }

    fn control(&self, id: i32, par: i32) -> Option<(usize, Option<usize>)> {
        let n = self.index(id)?;
        let cell = *self.cells.get(n)?;
        Some((
            n,
            (par == self.value_par)
                .then_some(cell)
                .flatten()
                .map(|c| c as usize),
        ))
    }

    fn table_step(&self, id: i32, par: i32, at: i32) -> Option<usize> {
        let (n, cell) = self.control(id, par)?;
        let len = *self.steps.get(n)?;
        let at = u32::try_from(at).ok().filter(|&at| at < len)?;
        Some(cell? + at as usize)
    }
}

impl Store {
    #[must_use]
    pub fn pars(&self, slot: u8, n: usize) -> &[(i32, i32)] {
        cell(&self.pars, slot, n).map_or(&[], Vec::as_slice)
    }

    fn stored_par(&self, slot: u8, n: usize, par: i32) -> Option<i32> {
        self.pars(slot, n)
            .iter()
            .find(|&&(p, _)| p == par)
            .map(|&(_, v)| v)
    }

    pub fn saved_value(
        &mut self,
        c: &Controls,
        slot: u8,
        cell: u32,
        value: i64,
        early: bool,
    ) -> i64 {
        let n = c.of_cell(cell);
        let index = usize::try_from(value).ok();
        let menu = n.filter(|&n| c.menus.binary_search(&(n as u32)).is_ok());
        if let (Some(n), Some(index)) = (menu, index)
            && self.menu(slot, Some(n)).is_empty()
        {
            self.wait_for(slot, n, index);
            return if early { 0 } else { value };
        }
        n.zip(index)
            .and_then(|(n, index)| self.pick(slot, n, index))
            .map_or(value, i64::from)
    }

    pub fn control_par(&mut self, c: &Controls, slot: u8, cells: &[i64], id: i32, par: i32) -> i32 {
        if let Some(key) = c.key_pars.iter().position(|&k| k == par && k != i32::MIN) {
            return self.click_key(slot, c.index(id), key);
        }
        let value = self.control_par_of(c, slot, cells, id, par);
        let menu_value = self.control_par_of(c, slot, cells, id, c.value_par);
        self.menu_par(c, slot, id, par, menu_value).unwrap_or(value)
    }

    fn control_par_of(&self, c: &Controls, slot: u8, cells: &[i64], id: i32, par: i32) -> i32 {
        let (n, cell) = match c.control(id, par) {
            Some((_, Some(cell))) => return cells.get(cell).map_or(0, |&v| v as i32),
            Some(found) => found,
            None => return 0,
        };
        debug_assert!(cell.is_none());
        match c.law(n, par).map_or(ParRead::Stored, |l| l.read) {
            ParRead::Unset => c.unset(n, par),
            ParRead::Inherit { from, or, opaque } => self
                .stored_par(slot, n, from)
                .map(|v| if opaque { v | OPAQUE } else { v })
                .unwrap_or_else(|| self.control_par_of(c, slot, cells, id, or)),
            read => self.stored_par(slot, n, par).map_or_else(
                || c.unset(n, par),
                |v| match read {
                    ParRead::Opaque => v | OPAQUE,
                    ParRead::Cell => v - 1,
                    _ => v,
                },
            ),
        }
    }

    pub fn set_control_par_at(
        &mut self,
        c: &Controls,
        slot: u8,
        cells: &mut [i64],
        (id, par, value, at): (i32, i32, i32, i32),
    ) {
        if let Some(cell) = c.table_step(id, par, at) {
            if let Some(v) = cells.get_mut(cell) {
                *v = i64::from(value);
            }
            return;
        }
        if at == 0 {
            self.set_control_par(c, slot, cells, id, par, value);
            return;
        }
        let key = crate::entry_par(par, at);
        if key >= 0
            && let Some(n) = c.index(id)
            && let Some(value) = apply_write_law(c.law(n, par), value)
        {
            self.keep(slot, n, key, value);
        }
    }

    pub fn control_par_at(
        &mut self,
        c: &Controls,
        slot: u8,
        cells: &[i64],
        (id, par, at): (i32, i32, i32),
    ) -> i32 {
        if let Some(cell) = c.table_step(id, par, at) {
            return cells.get(cell).map_or(0, |&v| v as i32);
        }
        if at <= 0 {
            return self.control_par(c, slot, cells, id, par);
        }
        let key = crate::entry_par(par, at);
        let Some(n) = (key >= 0).then(|| c.index(id)).flatten() else {
            return 0;
        };
        self.stored_par(slot, n, key)
            .unwrap_or_else(|| c.unset(n, par))
    }

    /// `set_control_par_real` (`at = None`) / `set_control_par_real_arr` (`at = Some(index)`).
    pub(crate) fn set_control_par_real_at(
        &mut self,
        slot: u8,
        n: Option<usize>,
        par: i32,
        value: f64,
        at: Option<i32>,
    ) {
        if !value.is_finite() {
            return;
        }
        if let Some(index) = at
            && index < 0
        {
            return;
        }
        let Some(n) = n else {
            return;
        };
        let Some(pars) = crate::cell_mut(&mut self.real_pars, slot, n) else {
            return;
        };
        let idx_key = at.unwrap_or(-1);
        let changed = match pars.iter_mut().find(|(p, i, _)| *p == par && *i == idx_key) {
            Some(entry) => {
                let diff = entry.2.to_bits() != value.to_bits();
                entry.2 = value;
                diff
            }
            None => {
                pars.push((par, idx_key, value));
                true
            }
        };
        if changed {
            self.touch(slot, n);
        }
    }

    /// `get_control_par_real` (`at = None`) / `get_control_par_real_arr` (`at = Some(index)`).
    #[must_use]
    pub(crate) fn control_par_real_at(
        &self,
        slot: u8,
        n: Option<usize>,
        par: i32,
        at: Option<i32>,
    ) -> f64 {
        if let Some(index) = at
            && index < 0
        {
            return 0.0;
        }
        let Some(n) = n else {
            return 0.0;
        };
        let idx_key = at.unwrap_or(-1);
        crate::cell(&self.real_pars, slot, n)
            .and_then(|pars| pars.iter().find(|(p, i, _)| *p == par && *i == idx_key))
            .map_or(0.0, |&(_, _, v)| v)
    }

    pub fn set_control_par(
        &mut self,
        c: &Controls,
        slot: u8,
        cells: &mut [i64],
        id: i32,
        par: i32,
        value: i32,
    ) {
        let items = self.menu(slot, c.index(id));
        let value = if par == c.value_par && !items.is_empty() {
            usize::try_from(value)
                .ok()
                .and_then(|n| items.get(n))
                .map_or(0, |i| i.value)
        } else {
            value
        };
        match c.control(id, par) {
            Some((n, Some(cell))) => {
                let flag = c.law(n, par).is_some_and(|l| l.write == ParWrite::Flag);
                if let Some(v) = cells.get_mut(cell) {
                    *v = i64::from(if flag { i32::from(value != 0) } else { value });
                }
            }
            Some((n, None)) => {
                let law = c.law(n, par);
                if matches!(law.map(|l| l.write), Some(ParWrite::Once))
                    && self.stored_par(slot, n, par).is_some()
                {
                    return;
                }
                let Some(value) = apply_write_law(law, value) else {
                    return;
                };
                let look = &c.look;
                if let Some(&(_, at, pitch)) = [(look.grid_width, 1, 92), (look.grid_height, 2, 21)]
                    .iter()
                    .find(|s| s.0 == par)
                {
                    let px = c.shape_pars.get(at).copied().unwrap_or(i32::MIN);
                    let value = value.max(1);
                    self.keep(slot, n, par, value);
                    if px != i32::MIN {
                        self.keep(slot, n, px, value.saturating_mul(pitch));
                    }
                } else if let Some(&(_, pos, px_flag, pitch)) = [
                    (look.grid_x, look.pos_x, look.pos_x_px, 92),
                    (look.grid_y, look.pos_y, look.pos_y_px, 21),
                ]
                .iter()
                .find(|g| g.0 == par)
                {
                    let cell = value.max(1);
                    self.keep(slot, n, par, cell);
                    self.keep(slot, n, pos, grid_pos(cell, pitch));
                    if px_flag != 0 {
                        self.keep(slot, n, px_flag, 0);
                    }
                    self.set_grid_hidden(slot, n, look.hide, false);
                } else if par == look.hide {
                    if let Some(explicit) = cell_mut(&mut self.explicit_hide, slot, n) {
                        *explicit = value;
                    }
                    self.sync_hide(slot, n, look.hide);
                } else {
                    self.keep(slot, n, par, value);
                    if par == look.pos_x {
                        if look.pos_x_px != 0 {
                            self.keep(slot, n, look.pos_x_px, 1);
                        }
                        self.set_grid_hidden(slot, n, look.hide, false);
                    } else if par == look.pos_y {
                        if look.pos_y_px != 0 {
                            self.keep(slot, n, look.pos_y_px, 1);
                        }
                        self.set_grid_hidden(slot, n, look.hide, false);
                    }
                }
            }
            None => {}
        }
    }

    fn sync_hide(&mut self, slot: u8, n: usize, hide_par: i32) {
        let explicit = cell(&self.explicit_hide, slot, n).copied().unwrap_or(0);
        let grid = cell(&self.grid_hidden, slot, n).copied().unwrap_or(false);
        let effective = if grid {
            explicit | HIDE_WHOLE_CONTROL
        } else {
            explicit
        };
        self.keep(slot, n, hide_par, effective);
    }

    fn set_grid_hidden(&mut self, slot: u8, n: usize, hide_par: i32, hidden: bool) {
        if let Some(flag) = cell_mut(&mut self.grid_hidden, slot, n)
            && *flag != hidden
        {
            *flag = hidden;
            self.sync_hide(slot, n, hide_par);
        }
    }

    fn keep(&mut self, slot: u8, n: usize, par: i32, value: i32) {
        if let Some(pars) = cell_mut(&mut self.pars, slot, n)
            && upsert_par(
                pars,
                par,
                |cur| std::mem::replace(cur, value) != value,
                || value,
            )
        {
            self.touch(slot, n);
        }
    }

    fn menu_par(&mut self, c: &Controls, slot: u8, id: i32, par: i32, value: i32) -> Option<i32> {
        let n = c.index(id);
        let count = self.menu(slot, n).len();
        if count == 0 {
            return None;
        }
        if par == c.num_items_par {
            return i32::try_from(count).ok();
        }
        if par != c.selected_item_par && par != c.value_par {
            return None;
        }
        i32::try_from(self.select(slot, n, value)?).ok()
    }

    pub fn ui_call(
        &mut self,
        c: &Controls,
        slot: u8,
        call: &mut HostCall<'_>,
    ) -> Option<HostValue> {
        let int = |i: usize| call.ints.get(i).map_or(0, |&v| v as i32);
        let (id, a, b) = (int(0), int(1), int(2));
        let (n, look) = (c.index(id), &c.look);
        let first = call.action == Action::AddMenuItem && self.menu(slot, n).is_empty();
        match call.action {
            Action::GetControlParStr => {
                let set = n.is_some_and(|n| self.texts(slot, n).iter().any(|t| t.0 == a));
                if let Some(name) = n.filter(|_| !set).and_then(|n| c.named(n, a)) {
                    *call.text_out = Text::from_str_cut(name).0;
                    return Some(HostValue::Text);
                }
            }
            Action::SetControlParStr
                if a == look.label && n.and_then(|n| c.kinds.get(n)) == Some(&XY) =>
            {
                return Some(HostValue::Nothing);
            }
            Action::SetControlParStr if a == look.filepath => {
                let path = call.texts.first().map_or("", Text::as_str);
                let base =
                    n.and_then(|n| self.texts(slot, n).iter().find(|t| t.0 == look.basepath));
                if !base.is_some_and(|b| !b.1.as_str().is_empty() && path.starts_with(b.1.as_str()))
                {
                    return Some(HostValue::Nothing);
                }
            }
            _ => {}
        }
        if let Some(value) = self.call(slot, n, Some(look), call) {
            if first && !self.menu(slot, n).is_empty() {
                self.set_control_par(c, slot, call.cells, id, c.value_par, 0);
            }
            if let Some(at) = n
                .filter(|_| call.action == Action::AddMenuItem)
                .and_then(|n| self.arrived(slot, n))
                .and_then(|at| i32::try_from(at).ok())
            {
                self.set_control_par(c, slot, call.cells, id, c.value_par, at);
            }
            return Some(value);
        }
        match call.action {
            Action::GetControlPar => {
                return Some(HostValue::Int(self.control_par(c, slot, call.cells, id, a)));
            }
            Action::GetControlParArr => {
                return Some(HostValue::Int(self.control_par_at(
                    c,
                    slot,
                    call.cells,
                    (id, a, b),
                )));
            }
            Action::SetControlPar => {
                self.set_control_par(c, slot, call.cells, id, a, b);
                return Some(HostValue::Nothing);
            }
            Action::SetControlParArr => {
                self.set_control_par_at(c, slot, call.cells, (id, a, b, int(3)));
                return Some(HostValue::Nothing);
            }
            _ => {}
        }
        let table = |index: i32| (index >= 0).then(|| WF_TABLE.wrapping_add(index));
        if call.action == Action::GetUiWfProperty {
            let held =
                |par: i32, or: i32| n.and_then(|n| self.stored_par(slot, n, par)).unwrap_or(or);
            let value = match a {
                _ if a == look.wf_prop_highlight => held(look.wf_highlight, -1),
                _ if a == look.wf_prop_drag_note => held(look.wf_drag_note, 60),
                _ if a == look.wf_prop_table => table(b).map_or(0, |k| held(k, 0)),
                _ if a == look.wf_prop_cursor => {
                    self.control_par(c, slot, call.cells, id, look.wf_cursor)
                }
                _ if a == look.wf_prop_flags => {
                    self.control_par(c, slot, call.cells, id, look.wf_flags)
                }
                _ => 0,
            };
            return Some(HostValue::Int(value));
        }
        if call.action == Action::MoveControl {
            if let Some(n) = n {
                if a < 1 || b < 1 {
                    self.set_grid_hidden(slot, n, look.hide, true);
                } else {
                    for (par, value) in [
                        (look.grid_x, a),
                        (look.grid_y, b),
                        (look.pos_x, grid_pos(a, 92)),
                        (look.pos_y, grid_pos(b, 21)),
                    ] {
                        self.keep(slot, n, par, value);
                    }
                    if look.pos_x_px != 0 {
                        self.keep(slot, n, look.pos_x_px, 0);
                    }
                    if look.pos_y_px != 0 {
                        self.keep(slot, n, look.pos_y_px, 0);
                    }
                    if let Some(explicit) = cell_mut(&mut self.explicit_hide, slot, n) {
                        *explicit &= !HIDE_WHOLE_CONTROL;
                    }
                    if let Some(flag) = cell_mut(&mut self.grid_hidden, slot, n) {
                        *flag = false;
                    }
                    self.sync_hide(slot, n, look.hide);
                }
            }
            return Some(HostValue::Nothing);
        }
        let cell;
        let pars: &[(i32, i32)] = match call.action {
            Action::SetKnobUnit => &[(look.unit, a)],
            Action::SetKnobDefval => &[(look.default, a)],
            Action::HidePart => &[(look.hide, a)],
            Action::SetTableStepsShown => &[(look.steps_shown, a)],
            Action::AttachLevelMeter => &[
                (look.meter, int(3)),
                (look.meter_group, int(1)),
                (METER_SLOT_PAR, b),
                (look.meter_generic, int(4)),
            ],
            Action::AttachZone => &[(look.wf_zone, a), (look.wf_flags, b)],
            Action::MoveControlPx => &[(look.pos_x, a), (look.pos_y, b)],
            Action::SetUiWfProperty if a == look.wf_prop_cursor => &[(look.wf_cursor, int(3))],
            Action::SetUiWfProperty if a == look.wf_prop_flags => &[(look.wf_flags, int(3))],
            Action::SetUiWfProperty if a == look.wf_prop_highlight => {
                &[(look.wf_highlight, int(3))]
            }
            Action::SetUiWfProperty if a == look.wf_prop_drag_note => {
                &[(look.wf_drag_note, int(3))]
            }
            Action::SetUiWfProperty if a == look.wf_prop_table => match table(b) {
                Some(k) => {
                    cell = [(k, int(3))];
                    &cell
                }
                None => &[],
            },
            _ => return None,
        };
        for &(par, value) in pars {
            self.set_control_par(c, slot, call.cells, id, par, value);
        }
        Some(HostValue::Nothing)
    }

    /// Returns `(group, fx_slot, meter_type, generic)` for an attached `ui_level_meter`.
    #[must_use]
    pub fn meter_binding(
        &self,
        slot: u8,
        n: usize,
        look: &LookPars,
    ) -> Option<(i32, i32, i32, i32)> {
        let kind = self.stored_par(slot, n, look.meter)?;
        let group = self.stored_par(slot, n, look.meter_group).unwrap_or(-1);
        let fx_slot = self.stored_par(slot, n, METER_SLOT_PAR).unwrap_or(0);
        let generic = self.stored_par(slot, n, look.meter_generic).unwrap_or(-1);
        Some((group, fx_slot, kind, generic))
    }

    /// Returns the attached `zone_id` for a `ui_waveform` / `ui_wavetable` control.
    #[must_use]
    pub fn zone_binding(&self, slot: u8, n: usize, look: &LookPars) -> Option<i32> {
        self.stored_par(slot, n, look.wf_zone)
    }
}

const XY: u8 = 13;
const HIDE_WHOLE_CONTROL: i32 = 16;
const WF_TABLE: i32 = -0x4000_0000;
const METER_SLOT_PAR: i32 = 0x4D45_5453;

fn apply_write_law(law: Option<&ParLaw>, value: i32) -> Option<i32> {
    Some(match law.map(|l| l.write) {
        Some(ParWrite::Byte) => value & 0xff,
        Some(ParWrite::Flag) => i32::from(value != 0),
        Some(ParWrite::Within(lo, hi)) if !(lo..=hi).contains(&value) => return None,
        Some(ParWrite::AtLeast(lo)) => value.max(lo),
        _ => value,
    })
}

fn grid_pos(cell: i32, pitch: i32) -> i32 {
    (cell - 1).saturating_mul(pitch)
}
