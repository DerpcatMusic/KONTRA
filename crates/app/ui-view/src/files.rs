//! A file selector (`ui_file_selector`) as Kontakt 8 draws and plays one
//! (oracle probes, 2026-11-14, scratch/lanes/ui/probe/fs2.ksp to fs4.ksp at
//! 100 %).
//!
//! A column view: the base folder's folders, then its files, each in its
//! own column, and the folder a row picks opening in the next column to the
//! right. A column is `COLUMN_WIDTH` + 2 points wide (150 when unset); its
//! rows are 16 points and a 1 point #A6A69E line, from the control's top,
//! over the page (no field). A row is a 12 point icon 4 in, the name at 20
//! in #FEFEFE, and, on a folder, a ▸ at the right. The selected row of
//! each column fills #F6F6F0. A column with more rows than fit has a 12
//! point scrollbar at its right; columns wider together than the control
//! scroll sideways to the deepest one, over a 15 point bar at the bottom.
//!
//! A click selects (a folder opens its column); a double-click or Return
//! on a file picks it, which runs the callback; Up and Down move the
//! selection. The wheel does not scroll the list in Kontakt; here it does.

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use kontra_library::selector::Entry;
use kontra_library::selector::list;

use kontra_design::place_at;
use kontra_ui_model as model;
use morf::prelude::*;

/// A row's pitch, in points: 16 and its line.
pub const ROW: f64 = 17.;
/// The vertical scrollbar's width.
pub const BAR: f64 = 12.;
/// The sideways bar's height.
pub const HBAR: f64 = 15.;
/// A column's width when the script sets none.
const COLUMN: f64 = 150.;

/// One open column: its folder, what it lists, and the row it selects.
#[derive(Clone, Debug)]
pub struct Column {
    pub dir: PathBuf,
    pub entries: Arc<[Entry]>,
    pub picked: Option<usize>,
}

fn lexical_clean(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    let absolute = path.has_root();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() && !absolute {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Normalizes a path for lexical prefix comparison, following symlinks where
/// the path exists or its parent exists.
fn comparable(path: &Path) -> PathBuf {
    if let Ok(canon) = path.canonicalize() {
        return canon;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Ok(canon) = parent.canonicalize()
    {
        return canon.join(name);
    }
    lexical_clean(path)
}

/// Resolves a script's base path. Some patches build their MIDI file selector
/// from the patch folder (`.../Instruments/MIDIFiles/`) while the library keeps
/// `MIDIFiles/` at its root. When that base does not exist, look for the same
/// folder name inside the owning library root only, matching case-insensitively.
fn resolve_base(base: &str) -> PathBuf {
    let dir = PathBuf::from(base);
    if dir.is_dir() {
        return dir;
    }
    let clean = lexical_clean(&dir);
    if !clean
        .file_name()
        .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("MIDIFiles"))
    {
        return dir;
    }
    let Some(parent) = clean.parent() else {
        return dir;
    };
    // A missing `Instruments/MIDIFiles` belongs to the library root above
    // `Instruments`; a parent-relative `Instruments/../MIDIFiles` already has
    // the library root as its parent. Never climb above that root.
    let library_root = if parent
        .file_name()
        .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("Instruments"))
    {
        parent.parent().unwrap_or(parent)
    } else {
        parent
    };
    if let Ok(entries) = std::fs::read_dir(library_root) {
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case("MIDIFiles")
                && entry.path().is_dir()
            {
                return entry.path();
            }
        }
    }
    dir
}

/// The columns a selector at `base` shows with `path` selected: the base
/// folder, then each folder on the way to `path`.
#[must_use]
pub fn columns(base: &str, path: &str, files: model::Files) -> Vec<Column> {
    let mut dir = resolve_base(base);
    let relative_base = comparable(&dir);
    let relative_path = comparable(Path::new(path));
    let rest = relative_path
        .strip_prefix(&relative_base)
        .ok()
        .map(Path::to_path_buf)
        .or_else(|| {
            Path::new(path)
                .strip_prefix(&dir)
                .ok()
                .map(Path::to_path_buf)
        });
    let mut parts = rest.iter().flat_map(|r| r.components()).peekable();
    let mut out = Vec::new();
    loop {
        let entries = list(&dir, files.extensions());
        let next = parts
            .next()
            .map(|c| c.as_os_str().to_string_lossy().into_owned());
        let picked = next.and_then(|n| entries.iter().position(|e| e.name == n));
        let folder = picked.and_then(|i| entries.get(i)).filter(|e| e.folder);
        let open = folder.map(|e| dir.join(&e.name));
        out.push(Column {
            dir,
            entries,
            picked,
        });
        match open {
            Some(d) if out.len() < 32 => dir = d,
            _ => return out,
        }
    }
}

/// Where the columns sit in a control `size` points big.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// One column's width, its bar or edge included.
    pub pitch: f64,
    /// How far the columns are scrolled sideways.
    pub shift: f64,
    /// Whether the sideways bar shows, and the rows that fit above it.
    pub sideways: bool,
    pub rows: usize,
}

impl Layout {
    #[must_use]
    pub fn of(cols: &[Column], column_width: Option<u32>, (w, h): (f64, f64)) -> Self {
        let pitch = column_width.map_or(COLUMN, f64::from) + 2.;
        let total = pitch * cols.len() as f64;
        let sideways = total > w + 0.5;
        let room = if sideways { h - HBAR } else { h };
        Self {
            pitch,
            shift: (total - w).max(0.),
            sideways,
            // Within half a point: a snapped rect may lose a hair.
            rows: ((room + 0.5) / ROW).floor().max(0.) as usize,
        }
    }

    /// Whether column `c` (of `len` rows) has its scrollbar.
    #[must_use]
    pub fn barred(&self, len: usize) -> bool {
        len > self.rows
    }

    /// The column and row index under (`x`, `y`) points, `tops` its first rows.
    #[must_use]
    pub fn hit(&self, cols: &[Column], tops: &[u32], (x, y): (f64, f64)) -> Option<(usize, usize)> {
        if x < 0. || y < 0. || (y / ROW).floor() as usize >= self.rows {
            return None;
        }
        let c = ((x + self.shift) / self.pitch).floor() as usize;
        let col = cols.get(c)?;
        let list = self.pitch
            - if self.barred(col.entries.len()) {
                BAR
            } else {
                0.
            };
        if x + self.shift - c as f64 * self.pitch >= list {
            return None;
        }
        let top = tops.get(c).copied().unwrap_or(0) as usize;
        let i = top + (y / ROW).floor() as usize;
        (i < col.entries.len()).then_some((c, i))
    }

    /// The first row a column of `len` rows may show.
    #[must_use]
    pub fn last_top(&self, len: usize) -> u32 {
        u32::try_from(len.saturating_sub(self.rows)).unwrap_or(u32::MAX)
    }
}

/// The selector drawn `width` by `height` points at scale `s`.
pub(super) fn draw(
    cols: &[Column],
    files: model::Files,
    tops: &[u32],
    lay: Layout,
    colors: &model::Colors,
    (width, height, s): (f64, f64, f64),
) -> El {
    let px = |v: f64| (v * s).round();
    let fill_rgba = |x: f64, y: f64, w: f64, h: f64, c: model::Rgba| {
        place_at(
            block(px(x + w) - px(x), px(y + h) - px(y))
                .radius(0.)
                .fill(super::color(c)),
            px(x) as f32,
            px(y) as f32,
        )
    };
    let fill = |x: f64, y: f64, w: f64, h: f64, c: u32| fill_rgba(x, y, w, h, model::Rgba::rgb(c));
    let highlight = colors.on.unwrap_or(model::Rgba::rgb(0xF6_F6F0));
    let arrow_col = colors.arrow.unwrap_or(model::Rgba::rgb(0xF6_F6F0));
    let sb_bg = colors.background.unwrap_or(model::Rgba::rgb(0xBF_BEB5));
    let sb_track = colors.off.unwrap_or(model::Rgba::rgb(0x84_847D));
    let sb_thumb = colors.bar.unwrap_or(model::Rgba::rgb(0xF3_F2EB));
    let mut parts = Vec::new();
    for (c, col) in cols.iter().enumerate() {
        let x0 = c as f64 * lay.pitch - lay.shift;
        let len = col.entries.len();
        let barred = lay.barred(len);
        let list = lay.pitch - if barred { BAR } else { 0. };
        let top = tops.get(c).copied().unwrap_or(0) as usize;
        for r in 0..lay.rows {
            let y = r as f64 * ROW;
            let at = top + r;
            if col.picked == Some(at) {
                parts.push(fill_rgba(x0, y, list, ROW - 1., highlight));
            }
            parts.push(fill(x0, y + ROW - 1., list, 1., 0xA6_A69E));
            let Some(e) = col.entries.get(at) else {
                continue;
            };
            parts.push(icon(e.folder, files, (x0 + 4., y + 2.), &fill));
            parts.push(place_at(
                text(e.name.clone())
                    .text_size((super::TEXT - 1.) * s)
                    .fill(Fill::from(super::color(model::Rgba::rgb(0xFE_FEFE))))
                    .lines(1)
                    .w((list - 24.).max(0.) * s)
                    .h((ROW - 1.) * s),
                px(x0 + 20.) as f32,
                px(y) as f32,
            ));
            if e.folder {
                // ▸ at the right, 3 points across.
                for k in 0..3 {
                    let k = f64::from(k);
                    parts.push(fill_rgba(
                        x0 + list - 9. + k,
                        y + 5. + k,
                        1.,
                        5. - 2. * k,
                        arrow_col,
                    ));
                }
            }
        }
        if barred {
            let bx = x0 + list;
            let h = lay.rows as f64 * ROW;
            parts.push(fill_rgba(bx, 0., BAR, h, sb_bg));
            parts.push(fill_rgba(bx - 1., 0., 1., h, sb_bg));
            parts.push(fill_rgba(bx + BAR - 1., 0., 1., h, sb_track));
            parts.push(fill_rgba(bx, h - 1., BAR - 1., 1., sb_bg));
            let t = h * top as f64 / len as f64;
            let th = (h * lay.rows as f64 / len as f64).max(8.);
            parts.push(fill(bx - 1., t, BAR + 1., th, 0x98_9790));
            parts.push(fill_rgba(bx, t + 1., BAR - 1., th - 2., sb_thumb));
            parts.push(fill(bx + BAR - 1., t, 1., th, 0x69_6963));
            parts.push(fill_rgba(bx, t + th - 1., BAR - 1., 1., sb_bg));
        } else {
            parts.push(fill(
                x0 + list - 1.,
                0.,
                1.,
                lay.rows as f64 * ROW,
                0xD2_D2CE,
            ));
        }
    }
    if lay.sideways {
        let y = height - HBAR;
        let total = lay.pitch * cols.len() as f64;
        parts.push(fill(0., y, width, HBAR, 0x2F_2F2F));
        let tw = width * width / total;
        parts.push(fill(width * lay.shift / total, y, tw, HBAR, 0x6C_6C6C));
    }
    stack(parts).w(width * s).h(height * s).clip()
}

/// A row's 12 point icon: a folder's outline; a file's light square with
/// a note (MIDI) or a waveform (the others, and a selector without a type).
fn icon(
    folder: bool,
    files: model::Files,
    (x, y): (f64, f64),
    fill: &dyn Fn(f64, f64, f64, f64, u32) -> El,
) -> El {
    let mut p = Vec::new();
    if folder {
        for (fx, fy, fw, fh) in [
            (0., 1., 12., 1.),
            (0., 10., 12., 1.),
            (0., 1., 1., 10.),
            (11., 1., 1., 10.),
        ] {
            p.push(fill(x + fx, y + fy, fw, fh, 0xF6_F6F0));
        }
        return stack(p);
    }
    p.push(fill(x, y, 12., 12., 0xF8_F7F3));
    let ink = 0x0C_0C0C;
    if files == model::Files::Midi {
        // Two stems under a beam, each on its head.
        p.extend([
            fill(x + 4., y + 2., 6., 1., ink),
            fill(x + 4., y + 2., 1., 7., ink),
            fill(x + 9., y + 2., 1., 6., ink),
            fill(x + 2., y + 8., 3., 2., ink),
            fill(x + 7., y + 7., 3., 2., ink),
        ]);
    } else {
        p.push(fill(x + 1., y + 6., 10., 1., ink));
        for (k, h) in [(2., 4.), (4., 8.), (6., 6.), (8., 8.), (10., 4.)] {
            p.push(fill(x + k, y + 6. - h / 2., 1., h, ink));
        }
    }
    stack(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_library_midi_folder_falls_back_to_its_ancestor() {
        let raw = std::env::temp_dir().join(format!("kontra-midifiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raw);
        std::fs::create_dir_all(raw.join("MIDIFiles")).unwrap();
        let root = std::fs::canonicalize(&raw).unwrap();
        let midi = root.join("MIDIFiles");
        std::fs::write(midi.join("groove.mid"), b"").unwrap();
        let missing = root.join("Instruments").join("MIDIFiles");
        let base = format!("{}/", missing.display());
        let cols = columns(&base, &base, model::Files::Midi);
        assert_eq!(cols.len(), 1);
        assert_eq!(cols[0].dir, midi);
        assert!(cols[0].entries.iter().any(|e| e.name == "groove.mid"));
        assert_eq!(cols[0].picked, None);

        let picked = midi.join("groove.mid");
        let cols = columns(&base, &picked.to_string_lossy(), model::Files::Midi);
        assert_eq!(cols[0].dir, midi);
        assert_eq!(
            cols[0].picked,
            cols[0].entries.iter().position(|e| e.name == "groove.mid")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parent_relative_midi_folder_matches_case_insensitively() {
        let root =
            std::env::temp_dir().join(format!("kontra-midifiles-parent-{}", std::process::id()));
        let midi = root.join("MIDIfiles");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&midi).unwrap();
        std::fs::create_dir_all(root.join("Instruments")).unwrap();
        std::fs::write(midi.join("demo.mid"), b"").unwrap();
        let base = format!("{}/Instruments/../MIDIFiles/", root.display());
        let cols = columns(&base, &base, model::Files::Midi);
        assert_eq!(cols.len(), 1);
        assert_eq!(
            std::fs::canonicalize(&cols[0].dir).unwrap(),
            std::fs::canonicalize(&midi).unwrap()
        );
        assert!(cols[0].entries.iter().any(|e| e.name == "demo.mid"));
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn fallback_does_not_climb_above_the_library_root() {
        let raw =
            std::env::temp_dir().join(format!("kontra-midifiles-scope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raw);
        let library = raw.join("Library");
        std::fs::create_dir_all(library.join("Instruments")).unwrap();
        std::fs::create_dir_all(raw.join("MIDIFiles")).unwrap();
        std::fs::write(raw.join("MIDIFiles/outside.mid"), b"").unwrap();
        let base = format!("{}/", library.join("Instruments/MIDIFiles").display());
        let cols = columns(&base, &base, model::Files::Midi);
        assert_eq!(cols.len(), 1);
        assert_eq!(cols[0].dir, library.join("Instruments/MIDIFiles"));
        assert!(!cols[0].entries.iter().any(|e| e.name == "outside.mid"));
        let _ = std::fs::remove_dir_all(&raw);
    }

    #[cfg(unix)]
    #[test]
    fn selected_path_through_a_symlink_matches_the_resolved_base() {
        let raw =
            std::env::temp_dir().join(format!("kontra-midifiles-alias-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raw);
        let library = raw.join("Library");
        let midi = library.join("MIDIFiles");
        std::fs::create_dir_all(&midi).unwrap();
        std::fs::write(midi.join("groove.mid"), b"").unwrap();
        let alias = raw.join("alias");
        std::os::unix::fs::symlink(&library, &alias).unwrap();
        let base = format!("{}/Instruments/MIDIFiles/", alias.display());
        let picked = alias.join("MIDIFiles/groove.mid");
        let cols = columns(&base, &picked.to_string_lossy(), model::Files::Midi);
        assert_eq!(
            cols[0].picked,
            cols[0].entries.iter().position(|e| e.name == "groove.mid")
        );
        let _ = std::fs::remove_dir_all(&raw);
    }
}
