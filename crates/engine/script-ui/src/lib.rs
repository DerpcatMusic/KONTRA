//! What scripts write to their controls' look and read back: menu entries,
//! control texts, the page and the keyboard's keys. The engine answers a
//! script's UI calls from here and the host's UI reads it back; nothing
//! here touches audio.

mod controls;
pub mod readout;

pub use controls::{Controls, ParLaw, ParRead, ParWrite};

use kontra_vm::{Action, HostCall, HostValue, Text};

type Pars = Vec<(i32, i32)>;
type RealPars = Vec<(i32, i32, f64)>;
type Texts = Vec<(i32, Text)>;

const PARS: usize = 128;
const TEXTS: usize = 4;
const ENTRIES: usize = 31;
const KEYS: usize = 128;
const FONTS: usize = 512;

/// Most files one drop hands a script; more are left out.
pub const DROPPED: usize = 32;
/// The first font id a picture gets: Kontakt numbers dynamic picture fonts
/// from 6789 (`tools/ksp-ui` oracle: `get_font_id(25)` answers 6789), which
/// libraries also persist in bundled NKA data (`UI___init_font.nka`) and hand
/// back to `$CONTROL_PAR_FONT_TYPE`. Ids below are built-in stock fonts.
pub const FIRST_FONT: i32 = 6789;
/// The stride of [`entry_par`]: above every parameter id (symbols start at `1 << 24`).
pub const ENTRY: i32 = 1 << 26;

/// One `ui_menu` entry.
#[derive(Clone, Copy, Debug)]
pub struct MenuItem {
    pub text: Text,
    pub value: i32,
    pub visible: bool,
}

/// How the keyboard shows a key, in the script's own numbers.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub color: i32,
    pub kind: i32,
    pub name: Text,
    pub pressed: bool,
}

impl Key {
    const UNTOUCHED: Self = Self {
        color: 0,
        kind: 0,
        name: Text::EMPTY,
        pressed: false,
    };
}

/// A named key range (`set_keyrange`).
#[derive(Clone, Copy, Debug)]
pub struct KeyRange {
    pub low: u8,
    pub high: u8,
    pub name: Text,
}

/// The script's page as it set it: size, wallpaper, colour, title.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Page {
    pub skin_offset: i32,
    pub color: Option<i32>,
    pub height_rows: Option<i32>,
    pub height_px: Option<i32>,
    pub width_px: Option<i32>,
    pub performance: bool,
    pub title: Text,
    pub wallpaper: Text,
    pub wallpaper_frame: i32,
    pub icon: Text,
    pub icon_hide: i32,
}

impl Page {
    const UNSET: Self = Self {
        skin_offset: 0,
        color: None,
        height_rows: None,
        height_px: None,
        width_px: None,
        performance: false,
        title: Text::EMPTY,
        wallpaper: Text::EMPTY,
        wallpaper_frame: 0,
        icon: Text::EMPTY,
        icon_hide: 0,
    };
}

/// The parameter ids `set_text`, `move_control_px`, `hide_part` and the like
/// store under, so the host can read a control's look back.
#[derive(Clone, Copy, Debug, Default)]
pub struct LookPars {
    pub text: i32,
    pub label: i32,
    pub help: i32,
    pub unit: i32,
    pub default: i32,
    pub pos_x: i32,
    pub pos_y: i32,
    pub pos_x_px: i32,
    pub pos_y_px: i32,
    pub hide: i32,
    pub grid_x: i32,
    pub grid_y: i32,
    pub grid_width: i32,
    pub grid_height: i32,
    pub steps_shown: i32,
    pub meter: i32,
    pub meter_group: i32,
    pub meter_generic: i32,
    pub picture: i32,
    pub picture_state: i32,
    pub textline: i32,
    pub wf_zone: i32,
    pub wf_flags: i32,
    pub wf_cursor: i32,
    pub wf_prop_cursor: i32,
    pub wf_prop_flags: i32,
    pub wf_highlight: i32,
    pub wf_drag_note: i32,
    pub wf_prop_table: i32,
    pub wf_prop_highlight: i32,
    pub wf_prop_drag_note: i32,
    pub filepath: i32,
    pub basepath: i32,
    pub file_type: i32,
    pub wallpaper: i32,
    pub icon: i32,
}

/// Every script slot's look state. Controls are addressed by their index in their script.
#[derive(Debug)]
pub struct Store {
    pars: Box<[Box<[Pars]>]>,
    real_pars: Box<[Box<[RealPars]>]>,
    menus: Box<[Box<[Vec<MenuItem>]>]>,
    selected: Box<[Box<[u16]>]>,
    waiting: Box<[Box<[u16]>]>,
    texts: Box<[Box<[Texts]>]>,
    keys: Box<[Key]>,
    pressed_support: bool,
    ranges: Vec<KeyRange>,
    pages: Box<[Page]>,
    generations: Box<[Box<[u32]>]>,
    explicit_hide: Box<[Box<[i32]>]>,
    grid_hidden: Box<[Box<[bool]>]>,
    fonts: Vec<(u8, Text)>,
    click: Option<(u8, usize, [bool; 3], u32)>,
    pending: Option<(u8, usize, u32)>,
    dropped: Vec<(u8, Text)>,
    dragged: Option<(u8, bool, bool)>,
}

/// One control as the script left it: what the host builds its widget from.
#[derive(Clone, Copy, Debug)]
pub struct ControlLook<'a> {
    pub value: Option<i64>,
    pub pars: &'a [(i32, i32)],
    pub texts: &'a [(i32, Text)],
    pub menu: &'a [MenuItem],
    pub generation: u32,
}

pub(crate) fn cell<T>(grid: &[Box<[T]>], slot: u8, n: usize) -> Option<&T> {
    grid.get(usize::from(slot))?.get(n)
}

pub(crate) fn cell_mut<T>(grid: &mut [Box<[T]>], slot: u8, n: usize) -> Option<&mut T> {
    grid.get_mut(usize::from(slot))?.get_mut(n)
}

pub(crate) fn upsert_par<T>(
    list: &mut Vec<(i32, T)>,
    par: i32,
    update: impl FnOnce(&mut T) -> bool,
    make: impl FnOnce() -> T,
) -> bool {
    match list.iter_mut().find(|(p, _)| *p == par) {
        Some((_, v)) => update(v),
        None => {
            list.push((par, make()));
            true
        }
    }
}

fn grid_of<T>(counts: impl Iterator<Item = usize>, mut make: impl FnMut() -> T) -> Box<[Box<[T]>]> {
    counts.map(|n| (0..n).map(|_| make()).collect()).collect()
}

impl Store {
    /// Empty stores for scripts with these control counts and per-control string-array capacities.
    pub fn new<'a>(scripts: impl Iterator<Item = (usize, &'a [u32])> + Clone) -> Self {
        let counts = scripts.clone().map(|(n, _)| n);
        Self {
            pars: grid_of(counts.clone(), || Vec::with_capacity(PARS)),
            real_pars: grid_of(counts.clone(), || Vec::with_capacity(PARS)),
            menus: grid_of(counts.clone(), Vec::new),
            selected: grid_of(counts.clone(), || 0),
            waiting: grid_of(counts.clone(), || u16::MAX),
            texts: scripts
                .map(|(n, entries)| {
                    (0..n)
                        .map(|c| {
                            let extra = entries.get(c).map_or(0, |&e| e as usize);
                            Vec::with_capacity(TEXTS + extra.min(ENTRIES))
                        })
                        .collect()
                })
                .collect(),
            keys: vec![Key::UNTOUCHED; KEYS].into(),
            pressed_support: false,
            ranges: Vec::new(),
            pages: counts.clone().map(|_| Page::UNSET).collect(),
            generations: grid_of(counts.clone(), || 0),
            explicit_hide: grid_of(counts.clone(), || 0),
            grid_hidden: grid_of(counts, || false),
            fonts: Vec::with_capacity(FONTS),
            click: None,
            pending: None,
            dropped: Vec::with_capacity(DROPPED),
            dragged: None,
        }
    }

    #[must_use]
    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    #[must_use]
    pub fn pressed_support(&self) -> bool {
        self.pressed_support
    }

    #[must_use]
    pub fn key_ranges(&self) -> &[KeyRange] {
        &self.ranges
    }

    #[must_use]
    pub fn menu(&self, slot: u8, n: Option<usize>) -> &[MenuItem] {
        n.and_then(|n| cell(&self.menus, slot, n))
            .map_or(&[], Vec::as_slice)
    }

    /// Selects the first menu entry matching `value`, or retains the previous selection.
    pub fn select(&mut self, slot: u8, n: Option<usize>, value: i32) -> Option<usize> {
        let n = n?;
        let found = cell(&self.menus, slot, n)?
            .iter()
            .position(|i| i.value == value);
        let last = cell_mut(&mut self.selected, slot, n)?;
        if let Some(at) = found.and_then(|at| u16::try_from(at).ok()) {
            *last = at;
        }
        Some(usize::from(*last))
    }

    /// Selects entry `index` of menu control `n` of script `slot`; returns its value.
    pub fn pick(&mut self, slot: u8, n: usize, index: usize) -> Option<i32> {
        let value = cell(&self.menus, slot, n)?.get(index)?.value;
        *cell_mut(&mut self.selected, slot, n)? = u16::try_from(index).ok()?;
        Some(value)
    }

    /// The entry a save keeps for menu control `n` of script `slot` holding `value`.
    #[must_use]
    pub fn saved_index(&self, slot: u8, n: usize, value: i64) -> Option<usize> {
        let entries = cell(&self.menus, slot, n)?;
        let found = entries.iter().position(|e| i64::from(e.value) == value);
        (!entries.is_empty()).then(|| found.unwrap_or_else(|| self.selected(slot, n)))
    }

    /// Menu control `n` of script `slot` selects entry `index` once it has it.
    pub fn wait_for(&mut self, slot: u8, n: usize, index: usize) {
        if let Some(w) = cell_mut(&mut self.waiting, slot, n) {
            *w = u16::try_from(index).unwrap_or(u16::MAX);
        }
    }

    /// The index of the entry menu control `n` just got, when it is the one waited for.
    pub fn arrived(&mut self, slot: u8, n: usize) -> Option<usize> {
        let at = self.menu(slot, Some(n)).len().checked_sub(1)?;
        let w = cell_mut(&mut self.waiting, slot, n)?;
        (usize::from(*w) == at).then(|| {
            *w = u16::MAX;
            at
        })
    }

    #[must_use]
    pub fn selected(&self, slot: u8, n: usize) -> usize {
        cell(&self.selected, slot, n).map_or(0, |&at| usize::from(at))
    }

    #[must_use]
    pub fn texts(&self, slot: u8, n: usize) -> &[(i32, Text)] {
        cell(&self.texts, slot, n).map_or(&[], Vec::as_slice)
    }

    pub fn click(&mut self, slot: u8, n: Option<usize>, keys: [bool; 3], cell: u32) {
        self.dragged = None;
        self.click = n.map(|n| (slot, n, keys, cell));
        self.pending = n.map(|n| (slot, n, cell));
    }

    pub fn drop_item(&mut self, first: bool, kind: u8, path: Text) {
        if first {
            self.dropped.clear();
        }
        if self.dropped.len() < DROPPED {
            self.dropped.push((kind, path));
        }
    }

    pub fn drop_event(&mut self, slot: u8, drop: bool, over: bool) {
        self.dragged = Some((slot, drop, over));
    }

    #[must_use]
    pub fn dragged(&self, slot: u8) -> Option<(bool, bool)> {
        self.dragged
            .filter(|d| d.0 == slot)
            .map(|(_, drop, over)| (drop, over))
    }

    pub fn dropped(&self, kind: u8) -> impl Iterator<Item = &Text> {
        self.dropped
            .iter()
            .filter(move |d| d.0 == kind)
            .map(|d| &d.1)
    }

    #[must_use]
    pub fn last_cell(&self, slot: u8) -> u32 {
        self.click
            .filter(|c| c.0 == slot)
            .map_or(0, |(.., cell)| cell)
    }

    pub fn take_cell(&mut self, slot: u8, n: Option<usize>, len: u32) -> Option<u32> {
        let clicked = self
            .pending
            .take()
            .filter(|&(s, c, _)| s == slot && Some(c) == n);
        Some(clicked.map_or(0, |(.., cell)| cell)).filter(|&cell| cell < len.max(1))
    }

    #[must_use]
    pub fn click_key(&self, slot: u8, n: Option<usize>, key: usize) -> i32 {
        let held = self.click.filter(|&(s, c, ..)| s == slot && Some(c) == n);
        i32::from(held.and_then(|(_, _, k, _)| k.get(key).copied()) == Some(true))
    }

    #[must_use]
    pub fn generation(&self, slot: u8, n: usize) -> u32 {
        cell(&self.generations, slot, n).copied().unwrap_or(0)
    }

    #[must_use]
    pub fn page(&self, slot: u8) -> Option<&Page> {
        self.pages.get(usize::from(slot))
    }

    pub fn touch(&mut self, slot: u8, n: usize) {
        if let Some(g) = cell_mut(&mut self.generations, slot, n) {
            *g = g.wrapping_add(1);
        }
    }

    pub fn pick_file(&mut self, slot: u8, n: Option<usize>, par: i32, path: Text) {
        self.set_text_par(slot, n, par, path, false);
    }

    #[must_use]
    pub fn selector(&self, slot: u8, n: usize, look: &LookPars) -> (Text, i32) {
        let path = self.texts(slot, n).iter().find(|t| t.0 == look.filepath);
        let kind = self.pars(slot, n).iter().find(|p| p.0 == look.file_type);
        (path.map_or(Text::EMPTY, |t| t.1), kind.map_or(0, |p| p.1))
    }

    fn set_text_par(&mut self, slot: u8, n: Option<usize>, par: i32, text: Text, line: bool) {
        let Some(n) = n else {
            return;
        };
        let Some(texts) = cell_mut(&mut self.texts, slot, n) else {
            return;
        };
        if upsert_par(
            texts,
            par,
            |cur| {
                if line && !cur.as_str().is_empty() {
                    cur.push("\n") && cur.push(text.as_str())
                } else {
                    std::mem::replace(cur, text).as_str() != text.as_str()
                }
            },
            || text,
        ) {
            self.touch(slot, n);
        }
    }

    fn menu_mut(&mut self, slot: u8, n: Option<usize>) -> Option<&mut Vec<MenuItem>> {
        cell_mut(&mut self.menus, slot, n?)
    }

    fn page_par(
        &mut self,
        slot: u8,
        look: &LookPars,
        call: &mut HostCall<'_>,
    ) -> Option<HostValue> {
        if !matches!(
            call.action,
            Action::SetControlPar
                | Action::GetControlPar
                | Action::SetControlParStr
                | Action::GetControlParStr
        ) {
            return None;
        }
        let int = |i: usize| call.ints.get(i).map_or(0, |&v| v as i32);
        let (id, par, value) = (int(0), int(1), int(2));
        if look.wallpaper == look.icon || (id != look.wallpaper && id != look.icon) {
            return None;
        }
        let text = call.texts.first().copied().unwrap_or(Text::EMPTY);
        let page = self.pages.get_mut(usize::from(slot))?;
        let (pic, num_par, num) = if id == look.wallpaper {
            (
                &mut page.wallpaper,
                look.picture_state,
                &mut page.wallpaper_frame,
            )
        } else {
            (&mut page.icon, look.hide, &mut page.icon_hide)
        };
        Some(match call.action {
            Action::SetControlParStr => {
                if par == look.picture {
                    *pic = text;
                }
                HostValue::Nothing
            }
            Action::GetControlParStr => {
                *call.text_out = if par == look.picture {
                    *pic
                } else {
                    Text::EMPTY
                };
                HostValue::Text
            }
            Action::SetControlPar => {
                if par == num_par {
                    *num = value;
                }
                HostValue::Nothing
            }
            Action::GetControlPar => HostValue::Int(if par == num_par { *num } else { 0 }),
            _ => HostValue::Nothing,
        })
    }

    #[must_use]
    pub fn font(&self, slot: u8, id: i32) -> Option<&str> {
        let n = usize::try_from(id.checked_sub(FIRST_FONT)?).ok()?;
        self.fonts
            .iter()
            .filter(|(s, _)| *s == slot)
            .nth(n)
            .map(|(_, name)| name.as_str())
    }

    fn font_id(&mut self, slot: u8, name: Text) -> i32 {
        let text = name.as_str();
        if let Ok(id) = text.parse::<i32>() {
            return id;
        }
        let normalized = normalize_font_path(name);
        let norm = normalized.as_str();
        if !is_safe_relative_font_path(norm) {
            return 0;
        }
        let mine = self.fonts.iter().filter(|(s, _)| *s == slot);
        let at = mine.clone().position(|(_, n)| n.as_str() == norm);
        let n = at.unwrap_or_else(|| mine.count());
        if at.is_none() && self.fonts.len() < self.fonts.capacity() {
            self.fonts.push((slot, normalized));
        }
        FIRST_FONT.saturating_add(i32::try_from(n).unwrap_or(i32::MAX))
    }

    pub fn call(
        &mut self,
        slot: u8,
        n: Option<usize>,
        look: Option<&LookPars>,
        call: &mut HostCall<'_>,
    ) -> Option<HostValue> {
        if let Some(value) = look.and_then(|look| self.page_par(slot, look, call)) {
            return Some(value);
        }
        let int = |i: usize| call.ints.get(i).map_or(0, |&v| v as i32);
        let text = call.texts.first().copied().unwrap_or(Text::EMPTY);
        let at = usize::try_from(int(1)).ok();
        let key = usize::try_from(int(0)).ok().filter(|&k| k < KEYS);
        let mut out = |t: Text| {
            *call.text_out = t;
            HostValue::Text
        };
        let item = |s: &Self| at.and_then(|i| s.menu(slot, n).get(i).copied());
        Some(match call.action {
            Action::GetFontId => HostValue::Int(self.font_id(slot, text)),
            Action::FsGetFilename if look.is_some() => {
                let par = look.map_or(0, |l| l.filepath);
                let path = n
                    .and_then(|n| self.texts(slot, n).iter().find(|(p, _)| *p == par))
                    .map_or("", |(_, t)| t.as_str());
                let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
                let shown = match int(1) {
                    2 => path,
                    1 => file,
                    _ => file.rsplit_once('.').map_or(file, |(name, _)| name),
                };
                out(Text::from_str_cut(shown).0)
            }
            Action::OutputChannelName => {
                let mut name = Text::EMPTY;
                // KONTRA's host has 16 stereo output stems (Main + 15 aux).
                if (0..16).contains(&int(0)) {
                    name.push_fmt(format_args!("Out {}", int(0) + 1));
                }
                out(name)
            }
            Action::AddMenuItem => {
                let value = int(1);
                if let Some(m) = self.menu_mut(slot, n) {
                    m.push(MenuItem {
                        text,
                        value,
                        visible: true,
                    });
                    if let Some(n) = n {
                        self.touch(slot, n);
                    }
                }
                HostValue::Nothing
            }
            Action::SetMenuItemStr | Action::SetMenuItemValue | Action::SetMenuItemVisibility => {
                let (action, value) = (call.action, int(2));
                if let Some(i) = at.and_then(|i| self.menu_mut(slot, n)?.get_mut(i)) {
                    let changed = match action {
                        Action::SetMenuItemStr => {
                            std::mem::replace(&mut i.text, text).as_str() != text.as_str()
                        }
                        Action::SetMenuItemValue => std::mem::replace(&mut i.value, value) != value,
                        _ => std::mem::replace(&mut i.visible, value != 0) != (value != 0),
                    };
                    if let Some(n) = n.filter(|_| changed) {
                        self.touch(slot, n);
                    }
                }
                HostValue::Nothing
            }
            Action::GetMenuItemStr => out(item(self).map_or(Text::EMPTY, |i| i.text)),
            Action::GetMenuItemValue => HostValue::Int(item(self).map_or(0, |i| i.value)),
            Action::GetMenuItemVisibility => {
                HostValue::Int(item(self).map_or(0, |i| i32::from(i.visible)))
            }
            Action::SetControlParStr => {
                match look.filter(|l| l.textline != l.text && int(1) == l.textline) {
                    Some(l) => self.set_text_par(slot, n, l.text, text, true),
                    None => self.set_text_par(slot, n, int(1), text, false),
                }
                HostValue::Nothing
            }
            Action::SetControlParStrArr => {
                let par = entry_par(int(1), int(2));
                if par >= 0 {
                    self.set_text_par(slot, n, par, text, false);
                }
                HostValue::Nothing
            }
            Action::SetControlParReal | Action::SetControlParRealArr => {
                let val = call.ints.get(2).map_or(0.0, |&v| f64::from_bits(v as u64));
                let at = (call.action == Action::SetControlParRealArr).then(|| int(3));
                self.set_control_par_real_at(slot, n, int(1), val, at);
                HostValue::Nothing
            }
            Action::GetControlParReal | Action::GetControlParRealArr => {
                let at = (call.action == Action::GetControlParRealArr).then(|| int(2));
                HostValue::Real(self.control_par_real_at(slot, n, int(1), at))
            }
            Action::GetControlPar | Action::GetControlParArr if look.is_none() => HostValue::Int(0),
            Action::SetControlPar | Action::SetControlParArr if look.is_none() => {
                HostValue::Nothing
            }
            Action::GetControlParStrArr | Action::GetControlParStr => {
                let par = if call.action == Action::GetControlParStrArr {
                    entry_par(int(1), int(2))
                } else {
                    int(1)
                };
                let found = n
                    .and_then(|n| self.texts(slot, n).iter().find(|(p, _)| *p == par))
                    .map_or(Text::EMPTY, |&(_, t)| t);
                match found.as_str().rsplit_once('\n') {
                    Some((_, last)) if look.is_some_and(|l| l.text == par) => {
                        out(Text::from_str_cut(last).0)
                    }
                    _ => out(found),
                }
            }
            Action::SetKeyColor
            | Action::SetKeyType
            | Action::SetKeyName
            | Action::SetKeyPressed => {
                let (action, value, support) = (call.action, int(1), self.pressed_support);
                if let Some(k) = key.and_then(|k| self.keys.get_mut(k)) {
                    match action {
                        Action::SetKeyColor => k.color = value,
                        Action::SetKeyType => k.kind = value,
                        Action::SetKeyName => k.name = text,
                        _ if support => k.pressed = value != 0,
                        _ => {}
                    }
                }
                HostValue::Nothing
            }
            Action::SetKeyPressedSupport => {
                self.pressed_support = int(0) != 0;
                HostValue::Nothing
            }
            Action::GetKeyColor | Action::GetKeyType | Action::GetKeyTriggerstate => {
                let k = key
                    .and_then(|k| self.keys.get(k))
                    .copied()
                    .unwrap_or(Key::UNTOUCHED);
                HostValue::Int(match call.action {
                    Action::GetKeyColor => k.color,
                    Action::GetKeyType => k.kind,
                    _ => i32::from(k.pressed && self.pressed_support),
                })
            }
            Action::GetKeyName => out(key
                .and_then(|k| self.keys.get(k))
                .map_or(Text::EMPTY, |k| k.name)),
            Action::SetKeyrange => {
                let note = |i: usize| u8::try_from(int(i).clamp(0, 127)).unwrap_or(0);
                let (low, high) = (note(0).min(note(1)), note(0).max(note(1)));
                self.ranges.retain(|r| r.high < low || r.low > high);
                self.ranges.push(KeyRange {
                    low,
                    high,
                    name: text,
                });
                HostValue::Nothing
            }
            Action::RemoveKeyrange => {
                let k = int(0);
                self.ranges
                    .retain(|r| !(i32::from(r.low)..=i32::from(r.high)).contains(&k));
                HostValue::Nothing
            }
            Action::GetKeyrangeMinNote | Action::GetKeyrangeMaxNote | Action::GetKeyrangeName => {
                let k = int(0);
                let range = self
                    .ranges
                    .iter()
                    .find(|r| (i32::from(r.low)..=i32::from(r.high)).contains(&k));
                match call.action {
                    Action::GetKeyrangeMinNote => {
                        HostValue::Int(range.map_or(-1, |r| i32::from(r.low)))
                    }
                    Action::GetKeyrangeMaxNote => {
                        HostValue::Int(range.map_or(-1, |r| i32::from(r.high)))
                    }
                    _ => out(range.map_or(Text::EMPTY, |r| r.name)),
                }
            }
            Action::SetText
            | Action::AddTextLine
            | Action::SetKnobLabel
            | Action::SetControlHelp => {
                let look = look?;
                let par = match call.action {
                    Action::SetKnobLabel => look.label,
                    Action::SetControlHelp => look.help,
                    _ => look.text,
                };
                self.set_text_par(slot, n, par, text, call.action == Action::AddTextLine);
                HostValue::Nothing
            }
            Action::SetSkinOffset
            | Action::SetUiColor
            | Action::SetUiHeight
            | Action::SetUiHeightPx
            | Action::SetUiWidthPx
            | Action::SetScriptTitle
            | Action::MakePerfview => {
                let (action, id) = (call.action, int(0));
                let page = self.pages.get_mut(usize::from(slot))?;
                match action {
                    Action::SetSkinOffset => page.skin_offset = id,
                    Action::SetUiColor => page.color = Some(id),
                    Action::SetUiHeight => (page.height_rows, page.height_px) = (Some(id), None),
                    Action::SetUiHeightPx => (page.height_px, page.height_rows) = (Some(id), None),
                    Action::SetUiWidthPx => page.width_px = Some(id),
                    Action::SetScriptTitle => page.title = text,
                    _ => page.performance = true,
                }
                HostValue::Nothing
            }
            _ => return None,
        })
    }
}

/// Where entry `index` of string array parameter `par` is kept among a control's texts.
#[must_use]
pub const fn entry_par(par: i32, index: i32) -> i32 {
    if index < 0 || index > 30 {
        return -1;
    }
    par + (index + 1) * ENTRY
}

fn normalize_font_path(name: Text) -> Text {
    let text = name.as_str();
    if !text.contains('\\') {
        return name;
    }
    let mut buf = [0u8; 256];
    let bytes = text.as_bytes();
    let Some(dst_slice) = buf.get_mut(..bytes.len()) else {
        return Text::EMPTY;
    };
    for (dst, &src) in dst_slice.iter_mut().zip(bytes) {
        *dst = if src == b'\\' { b'/' } else { src };
    }
    buf.get(..bytes.len())
        .and_then(|s| std::str::from_utf8(s).ok())
        .map_or(Text::EMPTY, |s| Text::from_str_cut(s).0)
}

fn is_safe_relative_font_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.contains(':') {
        return false;
    }
    path.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kontakt 8's answers to `get_key_triggerstate(60), (61), (62)` after
    /// each sequence (oracle probe, 2026-10-29).
    #[test]
    fn key_presses_count_only_with_support_on() {
        let call = |s: &mut Store, action: Action, ints: &[i64]| {
            let (mut cells, mut out) = ([0; 0], Text::EMPTY);
            let mut c = HostCall {
                action,
                context: 0,
                ints,
                texts: &[],
                cells: &mut cells,
                text_cells: &mut [],
                text_out: &mut out,
            };
            s.call(0, None, None, &mut c)
        };
        type Steps<'a> = &'a [(Action, &'a [i64])];
        let cases: &[(Steps<'_>, [i32; 3])] = &[
            (&[(Action::SetKeyPressed, &[60, 1])], [0, 0, 0]),
            (
                &[
                    (Action::SetKeyPressedSupport, &[1]),
                    (Action::SetKeyPressed, &[61, 1]),
                ],
                [0, 1, 0],
            ),
            (
                &[
                    (Action::SetKeyPressedSupport, &[1]),
                    (Action::SetKeyPressed, &[62, 1]),
                    (Action::SetKeyPressedSupport, &[0]),
                ],
                [0, 0, 0],
            ),
            (
                &[
                    (Action::SetKeyPressed, &[60, 1]),
                    (Action::SetKeyPressedSupport, &[1]),
                ],
                [0, 0, 0],
            ),
            (
                &[
                    (Action::SetKeyPressedSupport, &[2]),
                    (Action::SetKeyPressed, &[61, 1]),
                ],
                [0, 1, 0],
            ),
        ];
        for (steps, want) in cases {
            let mut s = Store::new([(1, &[][..])].into_iter());
            for &(action, ints) in *steps {
                assert_eq!(call(&mut s, action, ints), Some(HostValue::Nothing));
            }
            let got = [60, 61, 62].map(|k| match call(&mut s, Action::GetKeyTriggerstate, &[k]) {
                Some(HostValue::Int(v)) => v,
                _ => -1,
            });
            assert_eq!(&got, want, "{steps:?}");
        }
    }

    /// A range answers its edges and name for any note in it; a note in none
    /// reads -1 and "".
    #[test]
    fn key_range_getters_read_back_what_set_keyrange_made() {
        let name = Text::from_str_cut("Mid").0;
        let call = |s: &mut Store, action: Action, ints: &[i64]| {
            let (mut cells, mut out) = ([0; 0], Text::EMPTY);
            let mut c = HostCall {
                action,
                context: 0,
                ints,
                texts: &[name],
                cells: &mut cells,
                text_cells: &mut [],
                text_out: &mut out,
            };
            let got = s.call(0, None, None, &mut c);
            (got, out)
        };
        let mut s = Store::new([(1, &[][..])].into_iter());
        call(&mut s, Action::SetKeyrange, &[36, 72]);
        let edge = |s: &mut Store, action, note| match call(s, action, &[note]).0 {
            Some(HostValue::Int(v)) => v,
            _ => -2,
        };
        assert_eq!(edge(&mut s, Action::GetKeyrangeMinNote, 50), 36);
        assert_eq!(edge(&mut s, Action::GetKeyrangeMaxNote, 50), 72);
        assert_eq!(edge(&mut s, Action::GetKeyrangeMinNote, 20), -1);
        assert_eq!(
            call(&mut s, Action::GetKeyrangeName, &[50]).1.as_str(),
            "Mid"
        );
        call(&mut s, Action::RemoveKeyrange, &[60]);
        assert_eq!(edge(&mut s, Action::GetKeyrangeMaxNote, 50), -1);
        assert_eq!(call(&mut s, Action::GetKeyrangeName, &[50]).1.as_str(), "");
    }

    #[test]
    fn move_control_px_zero_tracks_pixel_flags_distinct_from_move_control() {
        let look = LookPars {
            pos_x: 10,
            pos_y: 11,
            pos_x_px: 12,
            pos_y_px: 13,
            grid_x: 14,
            grid_y: 15,
            grid_width: 16,
            grid_height: 17,
            hide: 18,
            ..LookPars::default()
        };
        let c = Controls {
            first: 100,
            cells: vec![Some(0)],
            kinds: vec![4],
            declared_grid: vec![[6, 2]],
            shape_pars: [19, 20, 21],
            look,
            ..Controls::default()
        };
        let mut store = Store::new([(1, &[][..])].into_iter());
        let mut cells = [0i64; 1];
        // Declared grid dimensions read back when unset.
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.grid_width), 6);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.grid_height), 2);
        assert_eq!(store.control_par(&c, 0, &cells, 100, c.shape_pars[1]), 552);
        assert_eq!(store.control_par(&c, 0, &cells, 100, c.shape_pars[2]), 42);
        let run = |store: &mut Store, cells: &mut [i64], action: Action, ints: &[i64]| {
            let mut out = Text::EMPTY;
            let mut call = HostCall {
                action,
                context: 0,
                ints,
                texts: &[],
                cells,
                text_cells: &mut [],
                text_out: &mut out,
            };
            store.ui_call(&c, 0, &mut call)
        };
        // move_control(1, 1) sets grid flags (pos_x_px = 0, pos_y_px = 0).
        run(&mut store, &mut cells, Action::MoveControl, &[100, 1, 1]);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.pos_x_px), 0);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.pos_y_px), 0);
        // move_control_px(0, 0) marks both axes as explicit pixels.
        run(&mut store, &mut cells, Action::MoveControlPx, &[100, 0, 0]);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.pos_x), 0);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.pos_y), 0);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.pos_x_px), 1);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.pos_y_px), 1);
        // Changing GRID_Y back to cell 2 resets only pos_y_px.
        store.set_control_par(&c, 0, &mut cells, 100, look.grid_y, 2);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.pos_x_px), 1);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.pos_y_px), 0);
    }

    #[test]
    fn move_control_zero_then_move_control_px_restores_visibility_without_clobbering_explicit_hide()
    {
        const HIDE_WHOLE: i32 = 16;
        const HIDE_BG: i32 = 1;
        let look = LookPars {
            pos_x: 10,
            pos_y: 11,
            pos_x_px: 12,
            pos_y_px: 13,
            grid_x: 14,
            grid_y: 15,
            hide: 18,
            ..LookPars::default()
        };
        let c = Controls {
            first: 100,
            cells: vec![Some(0)],
            kinds: vec![4],
            look,
            ..Controls::default()
        };
        let mut store = Store::new([(1, &[][..])].into_iter());
        let mut cells = [0i64; 1];
        let run = |store: &mut Store, cells: &mut [i64], action: Action, ints: &[i64]| {
            let mut out = Text::EMPTY;
            let mut call = HostCall {
                action,
                context: 0,
                ints,
                texts: &[],
                cells,
                text_cells: &mut [],
                text_out: &mut out,
            };
            store.ui_call(&c, 0, &mut call)
        };

        // Explicit HIDE_PART_BG stays preserved across grid hide -> pixel move.
        store.set_control_par(&c, 0, &mut cells, 100, look.hide, HIDE_BG);
        run(&mut store, &mut cells, Action::MoveControl, &[100, 0, 0]);
        assert_eq!(
            store.control_par(&c, 0, &cells, 100, look.hide),
            HIDE_BG | HIDE_WHOLE,
            "move_control(0, 0) must set grid-hidden bit while keeping explicit hide flags"
        );
        run(
            &mut store,
            &mut cells,
            Action::MoveControlPx,
            &[100, 10, 20],
        );
        assert_eq!(
            store.control_par(&c, 0, &cells, 100, look.hide),
            HIDE_BG,
            "move_control_px(10, 20) must clear grid-hidden bit so control becomes visible"
        );
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.pos_x), 10);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.pos_y), 20);

        // Explicit HIDE_WHOLE_CONTROL must stay hidden after move_control_px.
        store.set_control_par(&c, 0, &mut cells, 100, look.hide, HIDE_WHOLE);
        run(
            &mut store,
            &mut cells,
            Action::MoveControlPx,
            &[100, 30, 40],
        );
        assert_eq!(
            store.control_par(&c, 0, &cells, 100, look.hide),
            HIDE_WHOLE,
            "explicit HIDE_WHOLE_CONTROL must not be cleared by move_control_px"
        );
    }

    #[test]
    fn grid_x_zero_hides_and_grid_x_positive_restores_visibility() {
        const HIDE_WHOLE: i32 = 16;
        let look = LookPars {
            pos_x: 10,
            pos_y: 11,
            pos_x_px: 12,
            pos_y_px: 13,
            grid_x: 14,
            grid_y: 15,
            hide: 18,
            ..LookPars::default()
        };
        let c = Controls {
            first: 100,
            cells: vec![Some(0)],
            kinds: vec![4],
            look,
            ..Controls::default()
        };
        let mut store = Store::new([(1, &[][..])].into_iter());
        let mut cells = [0i64; 1];

        // Kontakt 8.13 oracle (`control_pars_2`, `control_pars_6`): `set_control_par`
        // for `GRID_X <= 0` clamps to cell 1 (pos 0) without setting `HIDE_WHOLE_CONTROL`.
        store.set_control_par(&c, 0, &mut cells, 100, look.grid_x, 0);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.grid_x), 1);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.pos_x), 0);
        assert_eq!(
            store.control_par(&c, 0, &cells, 100, look.hide) & HIDE_WHOLE,
            0,
            "GRID_X = 0 must clamp to cell 1 without hiding (matches Kontakt 8.13 oracle)"
        );

        store.set_control_par(&c, 0, &mut cells, 100, look.grid_x, 2);
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.grid_x), 2);
        assert_eq!(
            store.control_par(&c, 0, &cells, 100, look.hide) & HIDE_WHOLE,
            0,
            "GRID_X = 2 must remain visible"
        );
        assert_eq!(store.control_par(&c, 0, &cells, 100, look.pos_x), 92);
    }

    #[test]
    fn font_id_supports_safe_subfolders_and_512_capacity() {
        let mut store = Store::new([(1, &[][..])].into_iter());
        let sub = store.font_id(0, Text::from_str_cut("fonts/ui/main_12").0);
        assert_eq!(sub, FIRST_FONT);
        assert_eq!(store.font(0, sub), Some("fonts/ui/main_12"));

        // Backslash separator normalizes to `/` and deduplicates.
        assert_eq!(
            store.font_id(0, Text::from_str_cut(r"fonts\ui\main_12").0),
            sub
        );

        // Unsafe / traversal / absolute paths are rejected.
        for bad in [
            "",
            "/abs/font",
            "../escape",
            "a/../b",
            "a//b",
            "C:/win/font",
        ] {
            assert_eq!(
                store.font_id(0, Text::from_str_cut(bad).0),
                0,
                "unsafe font path {bad:?} must be rejected"
            );
        }

        // Capacity supports 512 distinct fonts (well past the previous 64 cap).
        for i in 1..200 {
            let name = format!("sub/font_{i}");
            let id = store.font_id(0, Text::from_str_cut(name.as_str()).0);
            assert_eq!(id, FIRST_FONT + i);
            assert_eq!(store.font(0, id), Some(name.as_str()));
        }
    }
}
