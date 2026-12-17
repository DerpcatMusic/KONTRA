#![forbid(unsafe_code)]
//! Headless test scaffolding for plugin editors: a frame-by-frame [`Harness`] over a [`View`], and
//! the editor contract every plugin's [`MorfEditor`] must keep (renders, submits GPU work only to a
//! target, idles at 0 Hz, wakes once per change).

use morf::{
    Button, Buttons, Input, Key, KeyPress, Mods, PointerInput, Rect, Size, Ui, Vec2,
    host::View,
    renderer::{Pixmap, SoftwareRenderer},
};

use crate::{GpuActiveBackend, MorfEditor};

/// One view, its `Ui` and a window size, stepped a frame at a time.
#[derive(Debug)]
pub struct Harness<V: View> {
    pub ui: Ui,
    pub view: V,
    pub size: (u32, u32),
}

impl<V: View> Harness<V> {
    /// Lays out and paints a first frame.
    pub fn new(view: V, size: (u32, u32)) -> Self {
        let mut h = Self {
            ui: Ui::default(),
            view,
            size,
        };
        h.frame(Input::default());
        h
    }

    /// One frame with `input`; returns the RGBA pixels.
    pub fn frame(&mut self, input: Input) -> Vec<u8> {
        let (w, h) = self.size;
        self.ui
            .begin_frame(input, Size::new(w as f32, h as f32), 1.0 / 60.0);
        let root = self.view.build(&mut self.ui);
        let frame = self.ui.end_frame(root);
        let mut pixmap = Pixmap::new(w, h);
        SoftwareRenderer::new(w, h).render_scene(frame.scene, &mut pixmap);
        pixmap.data().to_vec()
    }

    /// The laid-out rect of `id`; panics naming it when it is missing.
    #[must_use]
    pub fn rect(&self, id: &str) -> Rect {
        self.ui
            .rect(id)
            .unwrap_or_else(|| panic!("{id} is laid out at {:?}", self.size))
    }

    fn pointer(&mut self, at: Vec2, down: bool, pressed: Option<Button>, released: Option<Button>) {
        self.frame(
            PointerInput {
                pos: Some(at),
                down: Buttons {
                    primary: down,
                    ..Buttons::default()
                },
                pressed,
                released,
                ..PointerInput::default()
            }
            .into(),
        );
    }
    /// A primary press at `at` (window coordinates).
    pub fn press_at(&mut self, at: Vec2) {
        self.pointer(at, true, Some(Button::Primary), None);
    }
    /// A primary release at `at`.
    pub fn release_at(&mut self, at: Vec2) {
        self.pointer(at, false, None, Some(Button::Primary));
    }
    /// Hover, press and release at the centre of `id`.
    pub fn click(&mut self, id: &str) {
        let r = self.rect(id);
        let at = Vec2::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
        self.pointer(at, false, None, None);
        self.press_at(at);
        self.release_at(at);
    }

    /// One frame of typed `text`.
    pub fn type_text(&mut self, text: &str) {
        self.frame(Input {
            text: text.into(),
            ..Input::default()
        });
    }
    /// One frame pasting `text`.
    pub fn paste(&mut self, text: &str) {
        self.frame(Input {
            paste: Some(text.into()),
            ..Input::default()
        });
    }
    /// One frame pressing `key` with no modifiers.
    pub fn key(&mut self, key: Key) {
        self.frame(Input {
            keys: vec![KeyPress {
                key,
                mods: Mods::default(),
            }],
            ..Input::default()
        });
    }

    /// Every id is laid out, has area and lies inside the window.
    pub fn assert_inside(&self, ids: &[&str]) {
        let (w, h) = (self.size.0 as f32 + 0.5, self.size.1 as f32 + 0.5);
        for id in ids {
            let r = self.rect(id);
            assert!(
                r.w > 0.0 && r.h > 0.0,
                "{id} has area at {:?}: {r:?}",
                self.size
            );
            assert!(
                r.x >= -0.5 && r.y >= -0.5 && r.x + r.w <= w && r.y + r.h <= h,
                "{id} inside the window at {:?}: {r:?}",
                self.size
            );
        }
    }
}

/// Whether two RGBA pixels match within `tol` per colour channel.
#[must_use]
pub fn near(a: &[u8], b: &[u8], tol: u8) -> bool {
    a.iter().zip(b).take(3).all(|(x, y)| x.abs_diff(*y) <= tol)
}

/// The contract of a freshly opened headless editor at `logical` size and `scale`: the first frame
/// fills the physical framebuffer with `bg` in the corner and content on the right half and submits
/// no GPU work (nothing would show it); once an offscreen target is attached the next tick submits a
/// full, non-empty GPU frame (hardware-dispatched and readable on Vulkan) without any scene change;
/// with the target removed again, untouched it idles at 0 Hz.
///
/// # Panics
/// When any part of the contract fails.
pub fn assert_editor_contract<V: View>(
    ed: &mut MorfEditor<V>,
    logical: (u32, u32),
    scale: f64,
    bg: [u8; 4],
) {
    let at = format!("logical={logical:?} scale={scale}");
    assert!(
        ed.tick(1.0 / 60.0).expect("initial tick renders"),
        "{at}: first frame renders"
    );
    let (w, h) = (
        (f64::from(logical.0) * scale).round() as usize,
        (f64::from(logical.1) * scale).round() as usize,
    );
    let px = ed
        .window()
        .headless_pixels()
        .expect("headless pixels present");
    assert_eq!(
        px.len(),
        w * h * 4,
        "{at}: framebuffer is the physical size"
    );
    assert!(
        near(&px[..4], &bg, 2),
        "{at}: corner pixel is the background: {:?}",
        &px[..4]
    );
    let content = (0..h)
        .flat_map(|y| (w / 2..w).map(move |x| (y * w + x) * 4))
        .filter(|&i| !near(&px[i..i + 4], &bg, 8))
        .count();
    assert!(
        content > 500,
        "{at}: the right half renders controls, got {content} px"
    );
    assert_eq!(
        (ed.gpu_presenter().frame_count(), ed.last_gpu_receipt()),
        (0, None),
        "{at}: no GPU work without a target"
    );
    ed.set_present_config(Some(crate::PresentConfig::default()));
    assert!(
        ed.tick(1.0 / 60.0).expect("target tick renders"),
        "{at}: a new target gets a frame"
    );
    let receipt = ed
        .last_gpu_receipt()
        .expect("the first tick with a target submits a GPU frame");
    assert_eq!(receipt.viewport, [w as u32, h as u32], "{at}: GPU viewport");
    assert!(
        receipt.primitive_count > 0
            && receipt.style_count > 0
            && receipt.uploaded_bytes > 0
            && receipt.draw_calls >= 1,
        "{at}: non-empty GPU frame: {receipt:?}"
    );
    if ed.gpu_backend() == GpuActiveBackend::Vulkan {
        assert!(
            receipt.hardware_dispatched,
            "{at}: Vulkan hardware-dispatches the frame: {receipt:?}"
        );
        #[cfg(all(target_os = "linux", feature = "vulkan-ffi"))]
        if w * h * 8 <= 4 * 1024 * 1024
            && let Some(dev) = ed.gpu_presenter_mut().vulkan_device_mut()
        {
            // morf-hal-native's readback staging buffer is 4 MiB.
            let texels = dev.read_target_linear().expect("vulkan target readback");
            assert!(
                texels.len() == w * h && texels.iter().flatten().any(|&v| v != 0.0),
                "{at}: Vulkan readback is the frame"
            );
        }
    }
    // Back to the CPU-presented window the plugin tests read pixels from.
    ed.set_present_config(None);
    let _ = ed.window_mut().wait_events_timeout(Some(0));
    assert!(
        !ed.tick(1.0 / 60.0).expect("idle tick"),
        "{at}: an untouched editor idles at 0 Hz"
    );
    assert!(
        !ed.window_mut().wait_events_timeout(Some(0)),
        "{at}: no spurious wake is pending"
    );
}

/// `poke` must signal the editor's OS wake handle; the editor then renders once and returns to idle.
pub fn assert_wakes<V: View>(ed: &mut MorfEditor<V>, what: &str, poke: impl FnOnce()) {
    poke();
    assert!(
        ed.window_mut().wait_events_timeout(Some(0)),
        "{what} signals the wake handle"
    );
    assert!(
        ed.tick(1.0 / 60.0).expect("wake tick"),
        "{what} renders a frame"
    );
    assert!(
        !ed.tick(1.0 / 60.0).expect("idle tick"),
        "{what}: the editor returns to 0 Hz idle"
    );
}

/// Bare vehicles for host tests: the least an element needs to take a drag, a click or typing.
/// They prove the editor's plumbing (input routing, gestures, focus, clipboard); real editors use
/// the `morf-kit` components, which carry the looks and the full behaviour.
pub mod probe {
    use morf::Ui;
    use morf::prelude::{A11y, El, Key, block};

    /// A vertical drag target: `value` moves by the drag over the target's height.
    /// Returns the element and whether `value` changed.
    pub fn drag(ui: &mut Ui, id: &str, value: &mut f32, size: (f32, f32)) -> (El, bool) {
        let (dy, h) = (
            ui.drag_delta_px(id).y,
            ui.rect(id).map_or(size.1, |r| r.h).max(1.0),
        );
        let before = *value;
        if dy != 0.0 {
            *value = (*value - dy / h).clamp(0.0, 1.0);
        }
        (
            block(size.0, size.1)
                .a11y(A11y::new(id, "slider"))
                .focusable()
                .id(id),
            *value != before,
        )
    }

    /// A textbox: focused, it takes typed text and pastes, Backspace, Ctrl+V and Ctrl+C.
    pub fn text(ui: &mut Ui, id: &str, value: &mut String, size: (f32, f32)) -> El {
        if ui.focused(id) {
            let keys = ui.keys().to_vec();
            for k in keys {
                match k.key {
                    Key::Backspace => {
                        value.pop();
                    }
                    Key::Char('v' | 'V') if k.mods.ctrl || k.mods.meta => {
                        if let Some(p) = ui.take_paste().or_else(|| ui.clipboard_in()) {
                            value.push_str(&p);
                        }
                    }
                    Key::Char('c' | 'C') if k.mods.ctrl || k.mods.meta => {
                        ui.set_clipboard(value.clone())
                    }
                    _ => {}
                }
            }
            if let Some(t) = ui.take_text(id) {
                value.extend(t.chars().filter(|c| !c.is_control()));
            }
            if let Some(p) = ui.take_paste() {
                value.push_str(&p);
            }
        }
        block(size.0, size.1)
            .a11y(A11y::new(id, "textbox"))
            .focusable()
            .id(id)
    }
}
