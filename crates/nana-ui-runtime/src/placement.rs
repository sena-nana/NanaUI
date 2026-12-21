//! Authoritative local layout placement box.

use crate::LayoutBox;

#[derive(Debug, Default, Clone)]
pub(crate) struct PlacementTable {
    layout: LayoutBox,
}

impl PlacementTable {
    #[inline]
    pub(crate) fn layout(&self) -> LayoutBox {
        self.layout
    }

    #[inline]
    pub(crate) fn set_explicit(&mut self, layout: LayoutBox) {
        self.layout = layout;
    }

    #[inline]
    pub(crate) fn set_origin(&mut self, [x, y]: [f32; 2]) {
        self.layout.x = x;
        self.layout.y = y;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_an_origin_keeps_the_box_extent() {
        let mut table = PlacementTable::default();
        table.set_explicit(LayoutBox {
            x: 12.0,
            y: 34.0,
            width: 56.0,
            height: 78.0,
        });
        table.set_origin([-0.0, 9.5]);
        let placed = table.layout();
        assert_eq!(placed.x.to_bits(), (-0.0f32).to_bits());
        assert_eq!((placed.y, placed.width, placed.height), (9.5, 56.0, 78.0));
    }
}
