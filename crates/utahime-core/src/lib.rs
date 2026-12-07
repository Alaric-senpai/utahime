//! Core domain types and queue logic for Utahime.
//!
//! This crate has no UI, audio, or database dependencies, so every rule here is unit
//! testable without a window, a sound device, or the network.

mod queue;
mod track;

pub use queue::{Queue, Repeat};
pub use track::{Track, TrackId, UNKNOWN_ALBUM, UNKNOWN_ARTIST, UNKNOWN_TITLE};

/// Formats a duration in milliseconds as `m:ss`, or `h:mm:ss` from one hour.
///
/// ```
/// use utahime_core::format_duration;
///
/// assert_eq!(format_duration(0), "0:00");
/// assert_eq!(format_duration(61_000), "1:01");
/// assert_eq!(format_duration(3_661_000), "1:01:01");
/// ```
pub fn format_duration(ms: u64) -> String {
    let total = ms / 1_000;
    let (hours, minutes, seconds) = (total / 3_600, (total / 60) % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::format_duration;

    #[test]
    fn formats_minutes_and_seconds() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(9_500), "0:09");
        assert_eq!(format_duration(61_000), "1:01");
        assert_eq!(format_duration(599_000), "9:59");
    }

    #[test]
    fn formats_hours_when_needed() {
        assert_eq!(format_duration(3_600_000), "1:00:00");
        assert_eq!(format_duration(3_661_000), "1:01:01");
    }

    #[test]
    fn truncates_partial_seconds() {
        assert_eq!(format_duration(1_999), "0:01");
    }
}
