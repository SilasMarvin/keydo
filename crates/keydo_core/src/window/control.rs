use crate::mode::ModeId;

#[derive(Debug, Clone, Copy)]
pub enum WindowControl {
    ExitOnModeChangeFrom(ModeId),
    CloseWindow,
}
