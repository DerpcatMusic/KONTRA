//! What the host reads of the scripts' UI: keys, menus, pages and each
//! control's look, from [`kontra_script_ui::Store`] and the script cells.

use kontra_script_ui::{ControlLook, Key, KeyRange, MenuItem, Page};
use kontra_vm::Text;

use crate::Engine;

impl Engine {
    /// The keyboard's keys as the scripts left them, by note number.
    #[must_use]
    pub fn keys(&self) -> &[Key] {
        self.ui.keys()
    }

    /// Whether the keyboard shows only the keys scripts press
    /// (`set_key_pressed_support`), not the keys played.
    #[must_use]
    pub fn key_pressed_support(&self) -> bool {
        self.ui.pressed_support()
    }

    /// The named key ranges, in the order they were set.
    #[must_use]
    pub fn key_ranges(&self) -> &[KeyRange] {
        self.ui.key_ranges()
    }

    /// The entries of script `slot`'s menu with UI id `id`.
    #[must_use]
    pub fn menu(&self, slot: u8, id: i32) -> &[MenuItem] {
        self.ui.menu(slot, self.control_index_in(slot, id))
    }

    /// Script `slot`'s page.
    #[must_use]
    pub fn page(&self, slot: u8) -> Option<&Page> {
        self.ui.page(slot)
    }

    /// The user clicked cell `cell` (0 but in a table) of control `id` of script `slot`
    /// holding `keys` (`[shift, alt, control]`); then [`Engine::set_control`] sets it.
    pub fn set_click(&mut self, slot: u8, id: i32, keys: [bool; 3], cell: u32) {
        self.ui
            .click(slot, self.control_index_in(slot, id), keys, cell);
    }

    /// The user picked `path` in file selector `id` of script `slot`; then
    /// [`Engine::set_control`] runs its callback.
    pub fn set_picked(&mut self, slot: u8, id: i32, path: Text) {
        let n = self.control_index_in(slot, id);
        let scripts = &self.plan.scripts;
        let par = scripts
            .get(usize::from(slot))
            .map(|s| s.controls.look.filepath);
        if let Some(par) = par {
            self.ui.pick_file(slot, n, par, path);
        }
    }

    /// A file of kind `kind` (0 audio, 1 MIDI, 2 array) dragged onto a
    /// mouse area; `first` starts the drag's list.
    pub fn drop_item(&mut self, first: bool, kind: u8, path: Text) {
        self.ui.drop_item(first, kind, path);
    }

    /// Those files let go on (`drop`), or dragged over (`over`) or out of,
    /// a mouse area of script `slot`; then [`Engine::set_control`] runs
    /// its callback.
    pub fn drop_event(&mut self, slot: u8, drop: bool, over: bool) {
        self.ui.drop_event(slot, drop, over);
    }

    /// Script `slot`'s control with UI id `id`, as the script left it.
    #[must_use]
    pub fn control_look(&self, slot: u8, id: i32) -> Option<ControlLook<'_>> {
        let n = self.control_index_in(slot, id)?;
        let s = usize::from(slot);
        let cell = self.plan.scripts.get(s)?.controls.cells.get(n).copied()?;
        let menu = self.ui.menu(slot, Some(n));
        let mut value = cell.and_then(|c| self.script_cell_in(slot, c as usize));
        // A menu shows the entry it last selected through a value no entry holds.
        if let Some(v) = value
            && !menu.is_empty()
            && !menu.iter().any(|i| i64::from(i.value) == v)
        {
            value = menu
                .get(self.ui.selected(slot, n))
                .map(|i| i64::from(i.value));
        }
        Some(ControlLook {
            value,
            pars: self.ui.pars(slot, n),
            texts: self.ui.texts(slot, n),
            menu,
            generation: self.ui.generation(slot, n),
        })
    }

    /// Cell `n` of script `slot` (a table's values, say).
    #[must_use]
    pub fn script_cell_in(&self, slot: u8, n: usize) -> Option<i64> {
        self.vms.get(usize::from(slot))?.as_ref()?.cell(n)
    }

    /// Cell `n` of script `slot` as a save keeps it: a menu's value as the
    /// index of its entry, which a restore turns back into the value (see
    /// `saved_value`); any other cell as it is.
    #[must_use]
    pub fn script_saved_in(&self, slot: u8, n: usize) -> Option<i64> {
        let value = self.script_cell_in(slot, n)?;
        let controls = &self.plan.scripts.get(usize::from(slot))?.controls;
        let control = u32::try_from(n).ok().and_then(|c| controls.of_cell(c));
        let index = control.and_then(|c| self.ui.saved_index(slot, c, value));
        Some(index.map_or(value, |i| i as i64))
    }

    /// Script `slot`'s machine: a Lua page's widgets, the state it saves.
    pub fn vm(&self, slot: u8) -> Option<&kontra_vm::Vm> {
        self.vms.get(usize::from(slot))?.as_ref()
    }
    pub fn vm_mut(&mut self, slot: u8) -> Option<&mut kontra_vm::Vm> {
        self.vms.get_mut(usize::from(slot))?.as_mut()
    }

    /// Every group's amplitude envelope and inserts as they play now (after
    /// init, as its scripts left them). Not real-time.
    #[must_use]
    pub fn group_sounds(&self) -> Vec<(kontra_voice::Ahdsr, Vec<Option<kontra_ir::Effect>>)> {
        (self.groups.iter())
            .map(|g| (g.envelope, g.inserts.clone()))
            .collect()
    }

    /// The editor set group `group`'s amplitude envelope and, when given,
    /// one of its inserts: notes from the next one on take them, and
    /// sounding notes re-read what they can (as a script's write).
    pub fn set_group_sound(
        &mut self,
        group: usize,
        envelope: kontra_voice::Ahdsr,
        insert: Option<(usize, kontra_ir::Effect)>,
    ) {
        let Some(g) = self.groups.get_mut(group) else {
            return;
        };
        g.envelope = envelope;
        if let Some((slot, effect)) = insert
            && let Some(at) = g.inserts.get_mut(slot)
        {
            *at = Some(effect);
            self.group_written(group);
        }
        self.refresh_all(None);
    }

    /// Text cell `n` of script `slot` (a persistent `@` variable, say).
    #[must_use]
    pub fn script_text_in(&self, slot: u8, n: usize) -> Option<Text> {
        self.vms.get(usize::from(slot))?.as_ref()?.text(n).copied()
    }

    /// The picture behind the font id `id` script `slot` got from
    /// `get_font_id`: a bitmap font the host draws from `pictures/<name>`.
    #[must_use]
    pub fn font(&self, slot: u8, id: i32) -> Option<&str> {
        self.ui.font(slot, id)
    }

    /// Live wavetable read position (`0.0..=1.0`) for `group`, reading the
    /// newest active wavetable voice (including live modulation) or the group's
    /// base table position when idle.
    #[must_use]
    pub fn wavetable_play_position(&self, group: usize) -> Option<f32> {
        let zones = &self.plan.zones;
        let live = self
            .voices
            .iter()
            .take(self.live_end)
            .filter(|s| {
                s.voice.is_active() && zones.get(s.zone).is_some_and(|z| z.group as usize == group)
            })
            .max_by_key(|s| s.started)
            .and_then(|s| s.voice.wavetable_position());
        live.or_else(|| {
            self.groups
                .get(group)?
                .wavetable
                .as_ref()
                .map(|t| t.position)
        })
    }

    /// Live wavetable play position for an attached `ui_wavetable` control.
    #[must_use]
    pub fn ui_wavetable_position(&self, slot: u8, id: i32) -> Option<f32> {
        let script = self.plan.scripts.get(usize::from(slot))?;
        let n = script.controls.index(id)?;
        let zone_id = self.ui.zone_binding(slot, n, &script.controls.look)?;
        let z_idx = u32::try_from(zone_id).ok()?;
        let group = self.plan.zones.iter().find(|z| z.id == z_idx)?.group as usize;
        self.wavetable_play_position(group)
    }

    /// Live FX gain reduction in dB (`<= 0.0`) for the addressed effect slot.
    #[must_use]
    pub fn fx_gain_reduction_db(&self, group: i32, slot: i32, generic: i32) -> f32 {
        self.behaviour
            .meters
            .gain_reduction_db(group, slot, generic)
    }

    /// Live meter reading (`0..=1_000_000`) for an attached `ui_level_meter`.
    #[must_use]
    pub fn level_meter_value(&self, slot: u8, id: i32) -> i32 {
        let Some(script) = self.plan.scripts.get(usize::from(slot)) else {
            return 0;
        };
        let Some(n) = script.controls.index(id) else {
            return 0;
        };
        let Some((group, fx_slot, kind, generic)) =
            self.ui.meter_binding(slot, n, &script.controls.look)
        else {
            return 0;
        };
        self.behaviour
            .meters
            .meter_value(group, fx_slot, kind, generic)
    }
}
