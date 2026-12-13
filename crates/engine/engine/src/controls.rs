//! The control store, as the running script addresses it: what it reads
//! back with `get_control_par` and sets with `set_control_par`. The rules
//! live with the store ([`kontra_script_ui::Controls`]); the engine names
//! the script and lends its cells.

use kontra_script_ui::{Controls, Store};

use crate::Engine;

impl Engine {
    /// The running script's controls and the store, borrowed apart.
    fn controls(&mut self) -> Option<(&Controls, &mut Store, u8)> {
        let slot = self.running.slot;
        let script = self.plan.scripts.get(usize::from(slot))?;
        Some((&script.controls, &mut self.ui, slot))
    }

    /// What saved `value` restores in `cell` of script `slot`; `early` for
    /// `read_persistent_var` (see [`kontra_script_ui::Store::saved_value`]).
    pub(crate) fn saved_value(&mut self, slot: u8, cell: u32, value: i64, early: bool) -> i64 {
        match self.plan.scripts.get(usize::from(slot)) {
            Some(s) => self.ui.saved_value(&s.controls, slot, cell, value, early),
            None => value,
        }
    }

    /// `fs_navigate(id, direction)` in script `slot`: asks the control side to
    /// pick the file before (0) or after (1) the one selector `id` picked,
    /// which runs its callback (script manual: always, so also at either end
    /// of the list, where the pick stays; that end is not measured). A full
    /// queue drops it.
    pub(crate) fn navigate(&mut self, slot: u8, id: i32, direction: i32) {
        let Some(script) = self.plan.scripts.get(usize::from(slot)) else {
            return;
        };
        let Some(n) = script.controls.index(id) else {
            return;
        };
        let (path, files) = self.ui.selector(slot, n, &script.controls.look);
        if self.files.len() < crate::script_files::FILES {
            self.files.push(kontra_plan::files::FileRequest {
                slot,
                path,
                navigate: Some(kontra_plan::files::Navigate {
                    control: id,
                    next: direction == 1,
                    files,
                }),
                ..self.base_file_request()
            });
        }
    }

    /// Index of the control with UI id `id` in script `slot`.
    pub(crate) fn control_index_in(&self, slot: u8, id: i32) -> Option<usize> {
        self.plan.scripts.get(usize::from(slot))?.controls.index(id)
    }

    /// Answers the menu, control-text, look and keyboard actions; `None` for others.
    pub(crate) fn ui_call(
        &mut self,
        call: &mut kontra_vm::HostCall<'_>,
    ) -> Option<kontra_vm::HostValue> {
        use kontra_vm::{Action, HostValue, Text, control};
        let int = |i: usize| call.ints.get(i).map_or(0, |&v| v as i32);
        let slot = self.running.slot;
        match call.action {
            Action::ShowLibraryTab => {
                self.extras.library_tab_requested = true;
                return Some(HostValue::Nothing);
            }
            Action::SetControlPar if int(1) == control::KEY => {
                self.extras.set_control_key(slot, int(0), int(2));
                return Some(HostValue::Nothing);
            }
            Action::GetControlPar if int(1) == control::KEY => {
                return Some(HostValue::Int(
                    self.extras.control_key(slot, int(0)).unwrap_or(-1),
                ));
            }
            Action::SetControlPar if int(1) == control::WAVETABLE => {
                self.extras.set_control_wavetable(slot, int(0), int(2));
                return Some(HostValue::Nothing);
            }
            Action::GetControlPar if int(1) == control::WAVETABLE => {
                return Some(HostValue::Int(
                    self.extras
                        .control_wavetable_group(slot, int(0))
                        .unwrap_or(-1),
                ));
            }
            Action::SetControlPar | Action::GetControlPar => {
                let par = int(1);
                if self.plan.scripts.get(usize::from(slot)).is_some_and(|s| {
                    s.controls.laws.iter().any(|l| {
                        l.par == par
                            && l.kind == 0
                            && l.unset == 0
                            && l.read == kontra_script_ui::ParRead::Unset
                    })
                }) {
                    return Some(if call.action == Action::SetControlPar {
                        HostValue::Nothing
                    } else {
                        HostValue::Int(0)
                    });
                }
            }
            Action::SetControlParStr => {
                let (id, par) = (int(0), int(1));
                if self
                    .plan
                    .scripts
                    .get(usize::from(slot))
                    .is_some_and(|s| s.controls.named.iter().any(|&(p, k)| p == par && k == 0))
                {
                    let ident = call.texts.first().map_or("", Text::as_str);
                    self.extras.set_control_identifier(slot, id, ident);
                }
            }
            _ => {}
        }
        match self.controls() {
            Some((c, ui, slot)) => ui.ui_call(c, slot, call),
            None => self.ui.call(self.running.slot, None, None, call),
        }
    }
}
