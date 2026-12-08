//! The Utahime desktop interface.
//!
//! [`run`] opens the window and owns the library and playback workers for the life of the app.

mod app;
mod covers;
mod design;
mod lyrics;
mod media;

pub use app::{Utahime, run};
pub use media::MediaCommand;
