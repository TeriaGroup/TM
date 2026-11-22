//! Windows appearance and accessible desktop controls shared by the task manager.
mod data;
mod palette;
mod search;
mod typography;
mod widgets;
pub use data::{fitted_text, meter_link, reveal_row};
pub use palette::{Palette, SystemLook};
pub use search::search_field;
pub use typography::{fonts, section};
pub use widgets::{Tone, accent_button, busy, keycap, notice, switch_row, tab, toolbar_button};
