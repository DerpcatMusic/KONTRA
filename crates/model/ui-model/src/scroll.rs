//! Regions a source asks to clip to their bounds and scroll inside (a UVI
//! `Viewport`): [`Widget::viewport`] marks one, its children are its content.

use crate::{Interface, Rect, Size, WidgetRef};

impl Interface {
    /// The nearest scrolling region `widget` sits inside, if any.
    #[must_use]
    pub fn scroller(&self, widget: WidgetRef) -> Option<WidgetRef> {
        let mut at = self.widgets.get(widget.0)?.parent;
        for _ in 0..self.widgets.len() {
            let p = at?;
            let w = self.widgets.get(p.0)?;
            if w.viewport.is_some() {
                return Some(p);
            }
            at = w.parent;
        }
        None
    }

    /// `widget`'s rectangle relative to `ancestor`'s unscrolled content origin
    /// (accumulating intermediate panel offsets without subtracting `ancestor.viewport`).
    #[must_use]
    pub fn rect_in_ancestor(&self, widget: WidgetRef, ancestor: WidgetRef) -> Rect {
        let Some(w) = self.widgets.get(widget.0) else {
            return Rect::default();
        };
        let (mut rect, mut parent) = (w.rect, w.parent);
        for _ in 0..self.widgets.len() {
            let Some(p_ref) = parent else {
                break;
            };
            if p_ref == ancestor {
                break;
            }
            let Some(p) = self.widgets.get(p_ref.0) else {
                break;
            };
            let [vx, vy] = p.viewport.unwrap_or([0, 0]);
            rect.x += p.rect.x - f64::from(vx);
            rect.y += p.rect.y - f64::from(vy);
            parent = p.parent;
        }
        rect
    }

    /// How far the content of the region `viewport` reaches from its
    /// origin: its own size at least, else every descendant's farthest edge
    /// inside `viewport` (including grandchildren extending past child panels).
    #[must_use]
    pub fn content(&self, viewport: WidgetRef) -> Size {
        let own = self.widgets.get(viewport.0).map(|w| w.rect);
        let init = own.map_or(Size::default(), |r| Size {
            width: r.width,
            height: r.height,
        });
        (0..self.widgets.len())
            .map(WidgetRef)
            .filter(|&w| self.scroller(w) == Some(viewport))
            .fold(init, |s, w: WidgetRef| {
                let r = self.rect_in_ancestor(w, viewport);
                Size {
                    width: s.width.max(r.x + r.width),
                    height: s.height.max(r.y + r.height),
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use crate::{Interface, Kind, PageRef, Rect, Widget, WidgetRef};

    #[test]
    fn a_region_holds_its_rows_and_reaches_as_far_as_they_do() {
        let at = |y, h| Rect {
            x: 0.,
            y,
            width: 100.,
            height: h,
        };
        let mut port = Widget::new("port", PageRef(0), at(40., 100.), Kind::Panel);
        port.viewport = Some([0, 0]);
        let mut list = Widget::new("list", PageRef(0), at(0., 400.), Kind::Panel);
        list.parent = Some(WidgetRef(0));
        let mut row = Widget::new("row", PageRef(0), at(380., 18.), Kind::Label);
        row.parent = Some(WidgetRef(1));
        let tree = Interface {
            widgets: vec![port, list, row],
            ..Interface::default()
        };
        assert_eq!(tree.scroller(WidgetRef(2)), Some(WidgetRef(0)));
        assert_eq!(tree.scroller(WidgetRef(0)), None);
        assert_eq!(tree.content(WidgetRef(0)).height, 400.);
    }

    #[test]
    fn content_includes_grandchildren_extending_past_child_panel() {
        let mut port = Widget::new("port", PageRef(0), Rect::new(0, 40, 100, 100), Kind::Panel);
        port.viewport = Some([0, 40]);
        let mut list = Widget::new("list", PageRef(0), Rect::new(10, 20, 80, 50), Kind::Panel);
        list.parent = Some(WidgetRef(0));
        let mut deep_row = Widget::new("deep", PageRef(0), Rect::new(5, 380, 90, 25), Kind::Label);
        deep_row.parent = Some(WidgetRef(1));
        let tree = Interface {
            widgets: vec![port, list, deep_row],
            ..Interface::default()
        };
        let c = tree.content(WidgetRef(0));
        assert_eq!(c.width, 105.0);
        assert_eq!(c.height, 425.0);
        // Unscrolled local rect inside `port` ignores `port.viewport` `[0, 40]`:
        assert_eq!(
            tree.rect_in_ancestor(WidgetRef(2), WidgetRef(0)),
            Rect::new(15, 400, 90, 25)
        );
    }
}
