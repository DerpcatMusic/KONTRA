//! The engine's bookkeeping of notes and scheduled work: every live note
//! and what it carries ([`ledger`]), the time-ordered queue of input,
//! script resumes and releases ([`queue`]), the group masks scripts set per
//! note ([`group_masks`]), and the controllers their controls set ([`sent`]).

pub mod group_masks;
pub mod ledger;
pub mod queue;
pub mod running;
pub mod sent;

pub use ledger::NoteRef;
