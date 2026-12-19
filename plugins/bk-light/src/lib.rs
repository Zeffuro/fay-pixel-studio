#![forbid(unsafe_code)]

pub mod act1025;
pub mod animation;
pub mod ble;
pub mod memory;
mod palette;
mod text;

pub use text::text_packet;

pub fn stock_program(program: &pixel_outputs::PanelProgram) -> bool {
    // Stock 14.02 accepts score and timer writes without changing the display.
    use pixel_outputs::PanelProgram::*;
    !matches!(program, Score { .. } | Stopwatch)
}
