//! The selected rack as one stack of effects, for the `FX` and `Setup` pages (Wave 12 lane 12-2).
//!
//! It starts as the effects page, so a page that mounts it shows live effects at once. Build the stack
//! from `ui::section`, `ui::fields`, `ui::effect_picker` (`state.fx_picker`) and [`super::mod_link`];
//! the open effect is `state.selected_fx_slot`.

use kontra_protocol::edit::{EditorSelection, EditorSnapshot};
use morf::prelude::*;
use morf_kit::Tokens;

use super::super::Action;
use super::fx_chain;
use super::widgets::WorkbenchUiState;

pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    fx_chain::view(ui, t, snap, part, selection, state, out)
}
