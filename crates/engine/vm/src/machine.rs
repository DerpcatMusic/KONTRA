//! A script slot's machine: the bytecode interpreter, or a front end that
//! runs its own language against the same host calls.

use std::sync::Arc;

use crate::{
    CoId, ExternalSync, Faults, Foreign, HostApi, Instance, Machine, PageGeom, Program, Step, Text,
    WidgetGeom, WidgetLook,
};

/// One script slot's machine.
pub enum Vm {
    Code(Box<Instance>),
    Foreign(Box<dyn Machine>),
}

/// Generates forwarding methods on [`Vm`] across `Code` and `Foreign` variants.
macro_rules! delegate_vm {
    (@body both $self:ident $name:ident ($($arg:ident),*)) => {
        match $self {
            Self::Code(vm) => vm.$name($($arg),*),
            Self::Foreign(m) => m.$name($($arg),*),
        }
    };
    (@body code $self:ident $name:ident ($($arg:ident),*) = $default:expr) => {
        match $self {
            Self::Code(vm) => vm.$name($($arg),*),
            Self::Foreign(_) => $default,
        }
    };
    (@body code $self:ident $name:ident ($($arg:ident),*)) => {
        if let Self::Code(vm) = $self { vm.$name($($arg),*); }
    };
    (@body foreign $self:ident $name:ident ($($arg:ident),*) = $default:expr) => {
        match $self {
            Self::Code(_) => $default,
            Self::Foreign(m) => m.$name($($arg),*),
        }
    };
    (@body foreign $self:ident $name:ident ($($arg:ident),*)) => {
        if let Self::Foreign(m) = $self { m.$name($($arg),*); }
    };
    () => {};
    ($(#[$meta:meta])* $route:ident fn $name:ident(&mut self $(, $arg:ident: $ty:ty)*) $(-> $ret:ty)? $(= $default:expr)?; $($rest:tt)*) => {
        $(#[$meta])*
        #[inline]
        pub fn $name(&mut self $(, $arg: $ty)*) $(-> $ret)? {
            delegate_vm!(@body $route self $name ($($arg),*) $(= $default)?)
        }
        delegate_vm!($($rest)*);
    };
    ($(#[$meta:meta])* $route:ident fn $name:ident(&self $(, $arg:ident: $ty:ty)*) $(-> $ret:ty)? $(= $default:expr)?; $($rest:tt)*) => {
        $(#[$meta])*
        #[inline]
        pub fn $name(&self $(, $arg: $ty)*) $(-> $ret)? {
            delegate_vm!(@body $route self $name ($($arg),*) $(= $default)?)
        }
        delegate_vm!($($rest)*);
    };
}

impl Vm {
    /// `foreign`'s machine, else the interpreter with `coroutines` slots. Not real-time.
    #[must_use]
    pub fn new(program: &Program, coroutines: usize, foreign: Option<&Arc<dyn Foreign>>) -> Self {
        match foreign {
            Some(code) => Self::Foreign(code.machine()),
            None => Self::Code(Box::new(Instance::new(program, coroutines.max(1)))),
        }
    }

    #[inline]
    pub fn run(&mut self, program: &Program, co: CoId, host: &mut dyn HostApi) -> Step {
        match self {
            Self::Code(vm) => vm.run(program, co, host),
            Self::Foreign(m) => m.run(co, host),
        }
    }

    /// Whether a running (waiting) callback has a context `matches` takes.
    #[must_use]
    pub fn is_running(&self, matches: impl Fn(u64) -> bool) -> bool {
        match self {
            Self::Code(vm) => vm.find(matches).is_some(),
            Self::Foreign(m) => m.is_running(&matches),
        }
    }

    /// `stop_wait` on the callback with this context; the epoch to resume it with.
    pub fn stop_wait(&mut self, matches: impl Fn(u64) -> bool, rest: bool) -> Option<(CoId, u32)> {
        match self {
            Self::Code(vm) => {
                let co = vm.find(matches)?;
                Some((co, vm.stop_wait(co, rest)?))
            }
            Self::Foreign(m) => m.stop_wait(&matches, rest),
        }
    }

    /// [`Machine::runs`].
    #[must_use]
    pub fn runs(&self) -> u32 {
        match self {
            Self::Code(vm) => vm.changes,
            Self::Foreign(m) => m.runs(),
        }
    }

    /// The interpreter's cells in `range`; a foreign machine has none.
    #[must_use]
    pub fn cells(&self, range: std::ops::Range<usize>) -> Option<&[i64]> {
        match self {
            Self::Code(vm) => vm.cells.get(range),
            Self::Foreign(_) => None,
        }
    }

    /// The interpreter's text cells in `range`; a foreign machine has none.
    #[must_use]
    pub fn texts(&self, range: std::ops::Range<usize>) -> Option<&[Text]> {
        match self {
            Self::Code(vm) => vm.texts.get(range),
            Self::Foreign(_) => None,
        }
    }

    delegate_vm! {
        both fn start(&mut self, entry: u32, context: u64) -> Option<CoId>;
        both fn cancel(&mut self, co: CoId);
        #[must_use] both fn context(&self, co: CoId) -> Option<u64>;
        #[must_use] both fn faults(&self) -> Faults;

        /// The next run yields after `turns` loop turns (the interpreter only).
        code fn set_fuel(&mut self, turns: u32);
        /// Loop turns the last [`Vm::run`] made (the interpreter's; 0 for a foreign machine).
        #[must_use] code fn last_turns(&self) -> u32 = 0;
        /// Current wait epoch of coroutine `co`.
        #[must_use] both fn wait_epoch(&self, co: CoId) -> Option<u32>;
        /// Advances wait epoch of coroutine `co` to invalidate earlier queued resumes.
        both fn bump_wait_epoch(&mut self, co: CoId) -> Option<u32>;
        #[must_use] code fn cell(&self, n: usize) -> Option<i64> = None;
        code fn set_cell(&mut self, n: usize, value: i64);
        code fn set_text(&mut self, n: usize, value: Text);
        #[must_use] code fn text(&self, n: usize) -> Option<&Text> = None;

        /// A foreign machine's control `id` moves to `value` ([`Machine::control`]).
        foreign fn control(&mut self, id: i32, value: f64, context: u64) -> Option<CoId> = None;
        /// Whether the control's loaded value already includes its routes.
        #[must_use] foreign fn control_has_route_base(&self, id: i32) -> bool = true;
        /// A foreign machine's control `id` moves by a route ([`Machine::control_mod`]).
        foreign fn control_mod(&mut self, id: i32, scale: f64, m: f64, context: u64) -> Option<CoId> = None;
        foreign fn spawned(&mut self) -> Option<(CoId, Option<u64>)> = None;
        /// As [`Machine::stage_widget`]; the interpreter has no own widgets.
        foreign fn stage_widget(&mut self, n: u32, value: f64, cell: Option<u32>);
        /// As [`Machine::stage_widget_text`]; the interpreter has no own widgets.
        foreign fn stage_widget_text(&mut self, n: u32, text: &str);
        #[must_use] foreign fn widget(&self, n: u32) -> Option<WidgetLook> = None;
        /// Copy an own widget's array cells into preallocated storage.
        foreign fn widget_cells(&self, n: u32, out: &mut [f64]) -> bool = false;
        /// As [`Machine::begin_block`]; the interpreter has no slices.
        foreign fn begin_block(&mut self);
        /// As [`Machine::own_page`].
        #[must_use] foreign fn own_page(&self) -> Option<Box<dyn std::any::Any + Send>> = None;
        /// As [`Machine::save_state`].
        foreign fn save_state(&mut self, out: &mut [u8]) -> Option<usize> = None;
        /// As [`Machine::take_file`].
        foreign fn take_file(&mut self, out: &mut [u8]) -> Option<usize> = None;
        foreign fn widget_text(&self, n: u32, out: &mut Text) -> bool = false;
        /// As [`Machine::widget_image`].
        foreign fn widget_image(&self, n: u32, out: &mut Text) -> bool = false;
        /// As [`Machine::widget_item`].
        foreign fn widget_item(&self, n: u32, i: u32, out: &mut Text) -> bool = false;
        /// As [`Machine::sync_external`].
        foreign fn sync_external(&mut self, sync: ExternalSync);
        /// As [`Machine::reset_state`].
        foreign fn reset_state(&mut self);
        /// As [`Machine::ui_revisions`].
        #[must_use] foreign fn ui_revisions(&self) -> (u64, u64, u64) = (0, 0, 0);
        /// As [`Machine::widget_geom`].
        #[must_use] foreign fn widget_geom(&self, n: u32) -> Option<WidgetGeom> = None;
        /// As [`Machine::page_geom`].
        #[must_use] foreign fn page_geom(&self) -> Option<PageGeom> = None;
    }
}
