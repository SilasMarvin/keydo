use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

pub struct WidgetContext {}

pub enum DockPosition {
    Top,
    Bottom,
    Left,
    Right,
}

pub struct DockedWidget {
    pub widget: Box<dyn KeydoWidget + Send + Sync + 'static>,
    pub position: DockPosition,
    pub size: u16,    // Determines width / height following DockerPosition
    pub priority: u8, // Determines order (e.g., outer bar vs inner bar)
}

pub struct FloatingWidget {
    pub widget: Box<dyn KeydoWidget + Send + Sync + 'static>,
    pub z_index: u8,
    pub area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>, /* Logic to calculate
                                                                       * position relative to
                                                                       * screen */
}

pub trait KeydoWidget {
    fn render(&self, area: Rect, buf: &mut Buffer, ctx: &WidgetContext);
}
