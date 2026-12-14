//! The effect racks voices, groups and buses run: a bus or instrument rack
//! on summed audio, each voice's own inserts, and the split of a group's
//! slots between its voices and its sum.

pub mod bus;
pub mod chain;
pub mod graph;
pub mod group_racks;
pub mod rack;
pub mod voice_rack;

/// Maximum inner span processed by [`rack::Rack`] per chunk.
pub const MAX_SPAN: usize = kontra_effects::MAX_SPAN as usize;
