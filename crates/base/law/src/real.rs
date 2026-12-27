//! The float types a law evaluates in: f32 for translators and the audio thread, f64 for the
//! engine's parameter round trips. One generic evaluator serves both.

use std::ops::{Add, Div, Mul, Neg, Sub};

/// A float a [`crate::Law`] can evaluate in.
pub(crate) trait Real:
    Copy
    + PartialOrd
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    fn of(v: f32) -> Self;
    fn of_count(n: usize) -> Self;
    fn of_f64(v: f64) -> Self;
    fn to_f64(self) -> f64;
    fn to_f32(self) -> f32;
    fn to_index(self) -> usize;
    fn powf(self, e: Self) -> Self;
    fn powi(self, n: i32) -> Self;
    fn exp(self) -> Self;
    fn exp2(self) -> Self;
    fn sin(self) -> Self;
    fn ln(self) -> Self;
    fn log10(self) -> Self;
    fn log2(self) -> Self;
    fn sqrt(self) -> Self;
    fn cbrt(self) -> Self;
    fn abs(self) -> Self;
    fn clamp(self, lo: Self, hi: Self) -> Self;
    const FRAC_PI_2: Self;
}

macro_rules! impl_real {
    ($($t:ident),+) => {
        $(impl Real for $t {
            fn of(v: f32) -> Self { Self::from(v) }
            fn of_count(n: usize) -> Self { n as Self }
            fn of_f64(v: f64) -> Self { v as Self }
            fn to_f64(self) -> f64 { f64::from(self) }
            fn to_f32(self) -> f32 { self as f32 }
            fn to_index(self) -> usize { self as usize }
            fn powf(self, e: Self) -> Self { $t::powf(self, e) }
            fn powi(self, n: i32) -> Self { $t::powi(self, n) }
            fn clamp(self, lo: Self, hi: Self) -> Self { $t::clamp(self, lo, hi) }
            const FRAC_PI_2: Self = std::$t::consts::FRAC_PI_2;
            impl_real!(@unary $t; exp, exp2, sin, ln, log10, log2, sqrt, cbrt, abs);
        })+
    };
    (@unary $t:ident; $($m:ident),+) => {
        $(fn $m(self) -> Self { $t::$m(self) })+
    };
}

impl_real!(f32, f64);
