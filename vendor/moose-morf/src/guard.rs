#![forbid(unsafe_code)]
//! Host-safe DAW callback panic containment (`catch_unwind`).

use std::{
    any::Any,
    fmt,
    panic::{UnwindSafe, catch_unwind},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanicReport {
    pub context: &'static str,
    pub message: String,
}

impl fmt::Display for PanicReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "DAW callback panic in '{}': {}",
            self.context, self.message
        )
    }
}

fn extract_panic_message(payload: Box<dyn Any + Send>) -> String {
    if let Some(msg) = payload.downcast_ref::<&'static str>() {
        (*msg).to_owned()
    } else if let Some(msg) = payload.downcast_ref::<String>() {
        msg.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CallbackGuard {
    pub panic_count: u64,
    pub last_panic: Option<PanicReport>,
}

impl CallbackGuard {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            panic_count: 0,
            last_panic: None,
        }
    }

    pub fn run_or<T>(
        &mut self,
        context: &'static str,
        fallback: T,
        f: impl FnOnce() -> T + UnwindSafe,
    ) -> T {
        match catch_unwind(f) {
            Ok(value) => value,
            Err(payload) => {
                self.panic_count = self.panic_count.saturating_add(1);
                self.last_panic = Some(PanicReport {
                    context,
                    message: extract_panic_message(payload),
                });
                fallback
            }
        }
    }
}
