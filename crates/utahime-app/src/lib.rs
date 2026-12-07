//! The Utahime desktop interface.
//!
//! [`run`] opens the window and owns the library and playback workers for the life of the app.

mod app;
mod covers;
mod lyrics;

pub use app::{Utahime, run};
