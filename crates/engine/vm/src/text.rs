//! Fixed-capacity text: script strings never allocate on the audio thread.

use std::fmt;

/// Bytes a text value holds; longer results are cut and counted.
pub const TEXT_CAPACITY: usize = 320;

#[derive(Clone, Copy)]
pub struct Text {
    len: u16,
    bytes: [u8; TEXT_CAPACITY],
}

impl Text {
    pub const EMPTY: Self = Self {
        len: 0,
        bytes: [0; TEXT_CAPACITY],
    };

    /// Text from `s`, cut at a character boundary if too long. Returns whether it was cut.
    pub fn from_str_cut(s: &str) -> (Self, bool) {
        let mut t = Self::EMPTY;
        let cut = !t.push(s);
        (t, cut)
    }

    /// Resets the text to empty in O(1) without zeroing unused buffer bytes.
    #[inline]
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Replaces the text with `s`, cut at a character boundary if too long.
    /// Returns whether it was cut.
    #[inline]
    pub fn set_str_cut(&mut self, s: &str) -> bool {
        self.len = 0;
        !self.push(s)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        let bytes = self.bytes.get(..usize::from(self.len)).unwrap_or_default();
        // Only whole characters are ever pushed, so this never fails.
        std::str::from_utf8(bytes).unwrap_or_default()
    }

    /// Appends as much of `s` as fits, at a character boundary. False if cut.
    pub fn push(&mut self, s: &str) -> bool {
        let room = TEXT_CAPACITY - usize::from(self.len);
        let mut take = s.len().min(room);
        while !s.is_char_boundary(take) {
            take -= 1;
        }
        let start = usize::from(self.len);
        if let (Some(dst), Some(src)) = (
            self.bytes.get_mut(start..start + take),
            s.as_bytes().get(..take),
        ) {
            dst.copy_from_slice(src);
        }
        self.len += take as u16;
        take == s.len()
    }

    /// Appends a formatted value without allocating. False if cut.
    pub fn push_fmt(&mut self, args: fmt::Arguments<'_>) -> bool {
        struct Sink<'a>(&'a mut Text, bool);
        impl fmt::Write for Sink<'_> {
            fn write_str(&mut self, s: &str) -> fmt::Result {
                self.1 &= self.0.push(s);
                Ok(())
            }
        }
        let mut sink = Sink(self, true);
        let _ = fmt::write(&mut sink, args);
        sink.1
    }

    /// Formats a KSP real (`f64`) identically to Kontakt 8.13's
    /// `snprintf(buf, cap, "%.*g", 15, v)` without heap allocation. False if cut.
    pub fn push_real(&mut self, v: f64) -> bool {
        if !v.is_finite() {
            return self.push(if v.is_nan() {
                "nan"
            } else if v.is_sign_negative() {
                "-inf"
            } else {
                "inf"
            });
        }
        struct Buf {
            data: [u8; 32],
            len: usize,
        }
        impl fmt::Write for Buf {
            fn write_str(&mut self, s: &str) -> fmt::Result {
                let bytes = s.as_bytes();
                let take = bytes.len().min(self.data.len().saturating_sub(self.len));
                if let (Some(dst), Some(src)) = (
                    self.data.get_mut(self.len..self.len + take),
                    bytes.get(..take),
                ) {
                    dst.copy_from_slice(src);
                    self.len += take;
                }
                Ok(())
            }
        }
        let mut buf = Buf {
            data: [0; 32],
            len: 0,
        };
        let _ = fmt::write(&mut buf, format_args!("{v:.14e}"));
        let raw = buf
            .data
            .get(..buf.len)
            .and_then(|b| std::str::from_utf8(b).ok())
            .unwrap_or("0");
        let (neg, rest) = match raw.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, raw),
        };
        let Some((mant, exp_str)) = rest.split_once('e') else {
            return self.push(raw);
        };
        let exp: i32 = exp_str.parse().unwrap_or(0);
        let mut digits = [0u8; 16];
        let mut dlen = 0usize;
        for b in mant.bytes() {
            if b != b'.'
                && let Some(slot) = digits.get_mut(dlen)
            {
                *slot = b;
                dlen += 1;
            }
        }
        while dlen > 1 && digits.get(dlen - 1) == Some(&b'0') {
            dlen -= 1;
        }
        let dstr = digits
            .get(..dlen)
            .and_then(|b| std::str::from_utf8(b).ok())
            .unwrap_or("0");
        let mut ok = true;
        if neg {
            ok &= self.push("-");
        }
        if (-4..15).contains(&exp) {
            if exp < 0 {
                ok &= self.push("0.");
                for _ in 0..(-exp - 1) {
                    ok &= self.push("0");
                }
                ok &= self.push(dstr);
            } else {
                let int_digits = (exp + 1) as usize;
                if int_digits >= dlen {
                    ok &= self.push(dstr);
                    for _ in 0..(int_digits - dlen) {
                        ok &= self.push("0");
                    }
                } else if let Some((head, tail)) = dstr.split_at_checked(int_digits) {
                    ok &= self.push(head);
                    ok &= self.push(".");
                    ok &= self.push(tail);
                }
            }
        } else if let Some((first, rest)) = dstr.split_at_checked(1) {
            ok &= self.push(first);
            if !rest.is_empty() {
                ok &= self.push(".");
                ok &= self.push(rest);
            }
            let sign = if exp < 0 { '-' } else { '+' };
            ok &= self.push_fmt(format_args!("e{sign}{:02}", exp.unsigned_abs()));
        }
        ok
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_cuts_at_a_character_boundary() {
        let long = "é".repeat(TEXT_CAPACITY);
        let (t, cut) = Text::from_str_cut(&long);
        assert!(cut);
        assert_eq!(t.as_str().len(), TEXT_CAPACITY);
        assert!(t.as_str().chars().all(|c| c == 'é'));
    }

    #[test]
    fn clear_and_set_str_cut_reuse_buffer_cleanly() {
        let mut t = Text::from_str_cut("hello world").0;
        t.clear();
        assert_eq!(t.as_str(), "");
        assert!(!t.set_str_cut("ok"));
        assert_eq!(t.as_str(), "ok");
        let long = "é".repeat(TEXT_CAPACITY);
        assert!(t.set_str_cut(&long));
        assert_eq!(t.as_str().len(), TEXT_CAPACITY);
        assert!(t.as_str().chars().all(|c| c == 'é'));
    }

    #[test]
    fn formatted_values_append_without_allocating() {
        let mut t = Text::from_str_cut("gain ").0;
        assert!(t.push_fmt(format_args!("{}", -12)));
        assert_eq!(t.as_str(), "gain -12");
    }

    #[test]
    fn push_real_matches_kontakt_printf_g15() {
        let cases = [
            (0.0, "0"),
            (-0.0, "-0"),
            (3.0, "3"),
            (-346.8, "-346.8"),
            (1.5, "1.5"),
            (0.123456789012345, "0.123456789012345"),
            (0.1234567890123456, "0.123456789012346"),
            (0.0001, "0.0001"),
            (9.99999999999999e-5, "9.99999999999999e-05"),
            (9.999999999999999e-5, "0.0001"),
            (1e-5, "1e-05"),
            (1.23e-5, "1.23e-05"),
            (1e14, "100000000000000"),
            (999_999_999_999_999.0, "999999999999999"),
            (1e15, "1e+15"),
            (1.23456789012345e15, "1.23456789012345e+15"),
            (-1e-6, "-1e-06"),
            (1e100, "1e+100"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
            (f64::NAN, "nan"),
        ];
        for (val, want) in cases {
            let mut t = Text::EMPTY;
            assert!(t.push_real(val));
            assert_eq!(t.as_str(), want, "push_real({val:?})");
        }
    }
}
