use ratatui::layout::Rect;

mod sealed {
    pub trait Sealed {}
}

impl sealed::Sealed for Rect {}

pub trait RectExt: sealed::Sealed {
    fn clip_top(self, height: u16) -> Rect;
}

impl RectExt for Rect {
    // Returns a new Rect with height reduced from the top.
    // This changes the `y` coordinate and clamps it to the bottom
    // edge of the original Rect.
    fn clip_top(self, height: u16) -> Rect {
        let height = std::cmp::min(height, self.height);
        Rect {
            y: self.y.saturating_add(height),
            height: self.height.saturating_sub(height),
            ..self
        }
    }
}
