//! The modulators and the editor of the picked one, for the `Mod` and `Setup` pages (Wave 12 lane 12-3).
//!
//! It starts as the modulation page, so a page that mounts it shows live modulators at once. Build the
//! dock from [`super::mod_link::source`]; the open modulator or route is `state.selected_mod`.

use kontra_protocol::edit::{EditorSelection, EditorSnapshot};
use morf::prelude::*;
use morf_kit::Tokens;

use super::super::Action;
use super::modulation;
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
    modulation::view(ui, t, snap, part, selection, state, out)
}
