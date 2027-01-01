//! A script slot's immutable [`Executable`] and its bound runtime [`Vm`]:
//! either the bytecode interpreter bound to an [`Arc<Program>`] or a
//! foreign-language machine bound to an [`Arc<dyn Foreign>`].

use std::sync::Arc;

use crate::{
    CoId, ExternalSync, Faults, Foreign, HostApi, Instance, Machine, PageGeom, Program, Step,
    TASKS, Text, WidgetGeom, WidgetLook,
};

/// Compiled executable code for one script slot: either bytecode for the
/// built-in VM interpreter or a foreign-language compiled unit.
///
/// Both variants share immutable compiled state via [`Arc`], so initial load,
/// hot-swaps, undo snapshots, and bound [`Vm`] instances share the same
/// underlying executable without copying bytecode or recompiling.
#[derive(Clone, Debug)]
pub enum Executable {
    /// Compiled bytecode executed by [`Instance`].
    Bytecode(Arc<Program>),
    /// Compiled foreign-language code executed by its own [`Machine`].
    Foreign(Arc<dyn Foreign>),
}

impl Default for Executable {
    fn default() -> Self {
        Self::Bytecode(Arc::default())
    }
}

impl Executable {
    /// Wraps bytecode into a shared immutable [`Executable::Bytecode`].
    #[must_use]
    pub fn bytecode(program: impl Into<Arc<Program>>) -> Self {
        Self::Bytecode(program.into())
    }

    /// Whether this executable runs on a foreign-language [`Machine`].
    #[must_use]
    pub fn is_foreign(&self) -> bool {
        matches!(self, Self::Foreign(_))
    }

    /// Borrows the underlying bytecode [`Program`], if this is [`Self::Bytecode`].
    #[must_use]
    pub fn as_program(&self) -> Option<&Program> {
        match self {
            Self::Bytecode(program) => Some(program),
            Self::Foreign(_) => None,
        }
    }

    /// Borrows the underlying [`Foreign`] compiled unit, if this is [`Self::Foreign`].
    #[must_use]
    pub fn as_foreign(&self) -> Option<&dyn Foreign> {
        match self {
            Self::Bytecode(_) => None,
            Self::Foreign(code) => Some(code.as_ref()),
        }
    }

    /// Coroutine frame capacity required by a [`Vm`] executing this slot.
    #[must_use]
    pub fn coroutine_capacity(&self, coroutines: usize) -> usize {
        match self {
            Self::Bytecode(_) => coroutines.max(1),
            Self::Foreign(_) => TASKS,
        }
    }

    /// Whether `self` and `other` share the exact same underlying immutable executable.
    #[must_use]
    pub fn ptr_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Bytecode(a), Self::Bytecode(b)) => Arc::ptr_eq(a, b),
            (Self::Foreign(a), Self::Foreign(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// A bytecode interpreter [`Instance`] permanently bound to its immutable [`Program`].
pub struct CodeVm {
    program: Arc<Program>,
    instance: Instance,
}

/// A foreign-language [`Machine`] permanently bound to its immutable [`Foreign`] unit.
pub struct ForeignVm {
    executable: Arc<dyn Foreign>,
    machine: Box<dyn Machine>,
}

/// One script slot's runtime machine, permanently bound to its immutable [`Executable`].
pub enum Vm {
    Code(Box<CodeVm>),
    Foreign(ForeignVm),
}

/// Generates forwarding methods on [`Vm`] across `Code` and `Foreign` variants.
macro_rules! delegate_vm {
    (@body both $self:ident $name:ident ($($arg:ident),*)) => {
        match $self {
            Self::Code(vm) => vm.instance.$name($($arg),*),
            Self::Foreign(m) => m.machine.$name($($arg),*),
        }
    };
    (@body code $self:ident $name:ident ($($arg:ident),*) = $default:expr) => {
        match $self {
            Self::Code(vm) => vm.instance.$name($($arg),*),
            Self::Foreign(_) => $default,
        }
    };
    (@body code $self:ident $name:ident ($($arg:ident),*)) => {
        if let Self::Code(vm) = $self { vm.instance.$name($($arg),*); }
    };
    (@body foreign $self:ident $name:ident ($($arg:ident),*) = $default:expr) => {
        match $self {
            Self::Code(_) => $default,
            Self::Foreign(m) => m.machine.$name($($arg),*),
        }
    };
    (@body foreign $self:ident $name:ident ($($arg:ident),*)) => {
        if let Self::Foreign(m) = $self { m.machine.$name($($arg),*); }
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
    /// Builds a runtime machine permanently bound to `executable`. Not real-time.
    #[must_use]
    pub fn new(executable: &Executable, coroutines: usize) -> Self {
        match executable {
            Executable::Bytecode(program) => Self::Code(Box::new(CodeVm {
                instance: Instance::new(program, coroutines.max(1)),
                program: Arc::clone(program),
            })),
            Executable::Foreign(code) => Self::Foreign(ForeignVm {
                machine: code.machine(),
                executable: Arc::clone(code),
            }),
        }
    }

    /// Runs `co` against the immutable [`Executable`] bound at construction.
    #[inline]
    pub fn run(&mut self, co: CoId, host: &mut dyn HostApi) -> Step {
        match self {
            Self::Code(vm) => vm.instance.run(&vm.program, co, host),
            Self::Foreign(m) => m.machine.run(co, host),
        }
    }

    /// Number of concurrent callback slots allocated by this machine.
    #[must_use]
    pub fn coroutine_capacity(&self) -> usize {
        match self {
            Self::Code(vm) => vm.instance.coroutines.len(),
            Self::Foreign(_) => TASKS,
        }
    }

    /// Whether this VM is bound to the exact same immutable [`Executable`].
    #[must_use]
    pub fn is_bound_to(&self, executable: &Executable) -> bool {
        match (self, executable) {
            (Self::Code(vm), Executable::Bytecode(program)) => Arc::ptr_eq(&vm.program, program),
            (Self::Foreign(vm), Executable::Foreign(code)) => Arc::ptr_eq(&vm.executable, code),
            _ => false,
        }
    }

    /// Whether a running (waiting) callback has a context `matches` takes.
    #[must_use]
    pub fn is_running(&self, matches: impl Fn(u64) -> bool) -> bool {
        match self {
            Self::Code(vm) => vm.instance.find(matches).is_some(),
            Self::Foreign(m) => m.machine.is_running(&matches),
        }
    }

    /// `stop_wait` on the callback with this context; the epoch to resume it with.
    pub fn stop_wait(&mut self, matches: impl Fn(u64) -> bool, rest: bool) -> Option<(CoId, u32)> {
        match self {
            Self::Code(vm) => {
                let co = vm.instance.find(matches)?;
                Some((co, vm.instance.stop_wait(co, rest)?))
            }
            Self::Foreign(m) => m.machine.stop_wait(&matches, rest),
        }
    }

    /// [`Machine::runs`].
    #[must_use]
    pub fn runs(&self) -> u32 {
        match self {
            Self::Code(vm) => vm.instance.changes,
            Self::Foreign(m) => m.machine.runs(),
        }
    }

    /// The interpreter's cells in `range`; a foreign machine has none.
    #[must_use]
    pub fn cells(&self, range: std::ops::Range<usize>) -> Option<&[i64]> {
        match self {
            Self::Code(vm) => vm.instance.cells.get(range),
            Self::Foreign(_) => None,
        }
    }

    /// The interpreter's text cells in `range`; a foreign machine has none.
    #[must_use]
    pub fn texts(&self, range: std::ops::Range<usize>) -> Option<&[Text]> {
        match self {
            Self::Code(vm) => vm.instance.texts.get(range),
            Self::Foreign(_) => None,
        }
    }

    delegate_vm! {
        both fn start(&mut self, entry: u32, context: u64) -> Option<CoId>;
        both fn cancel(&mut self, co: CoId);
        #[must_use] both fn context(&self, co: CoId) -> Option<u64>;
        #[must_use] both fn faults(&self) -> Faults;

        /// Whether the interpreter has published its controls to sibling scripts.
        #[must_use] code fn exposed_controls(&self) -> bool = false;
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
        /// As [`Machine::widget_saved_value`].
        #[must_use] foreign fn widget_saved_value(&self, n: u32) -> Option<f64> = None;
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
