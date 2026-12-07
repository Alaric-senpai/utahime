//! LRC parsing.
//!
//! The parser accepts `[mm:ss.xx]` stamps, several stamps on one line, `[offset:±ms]`,
//! `[ti:]`/`[ar:]`/`[al:]`/`[by:]` metadata, and enhanced `<mm:ss.xx>` word stamps. Anything it
//! cannot use is skipped, never fatal: lyric files in the wild are often hand-edited.

/// A parsed lyric file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Lyrics {
    /// Title from `[ti:]`.
    pub title: Option<String>,
    /// Artist from `[ar:]`.
    pub artist: Option<String>,
    /// Album from `[al:]`.
    pub album: Option<String>,
    /// Uploader or author from `[by:]`.
    pub author: Option<String>,
    /// Whether timestamps drive the display.
    pub synced: bool,
    /// Lines in playback order.
    pub lines: Vec<Line>,
}

/// One lyric line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// When the line starts, adjusted for `[offset:]`.
    pub at_ms: u64,
    /// The line with enhanced stamps removed.
    pub text: String,
    /// Word-level timing from enhanced stamps, in order.
    pub words: Vec<Word>,
}

/// One word of an enhanced line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    /// When the word starts, adjusted for `[offset:]`.
    pub at_ms: u64,
    /// The word's text, including any trailing space that separated it.
    pub text: String,
}

impl Lyrics {
    /// The line active at `position_ms`, found by binary search.
    ///
    /// Returns `None` before the first line and for unsynced lyrics.
    #[must_use]
    pub fn line_at(&self, position_ms: u64) -> Option<usize> {
        if !self.synced || self.lines.is_empty() {
            return None;
        }
        let count = self.lines.partition_point(|line| line.at_ms <= position_ms);
        (count > 0).then(|| count - 1)
    }

    /// The word active within `line` at `position_ms`.
    ///
    /// Returns `None` before the first word or when the line has no word stamps.
    #[must_use]
    pub fn word_at(&self, line: usize, position_ms: u64) -> Option<usize> {
        let words = &self.lines.get(line)?.words;
        let count = words.partition_point(|word| word.at_ms <= position_ms);
        (count > 0).then(|| count - 1)
    }
}

/// Parses lyric text. A file without any timestamp becomes unsynced plain text.
#[must_use]
pub fn parse(text: &str) -> Lyrics {
    let mut lyrics = Lyrics::default();
    let mut offset_ms = 0_i64;
    let mut raw = Vec::new();

    for source in text.lines() {
        let source = source.trim_end_matches('\r');
        let trimmed = source.trim_start();
        let mut rest = trimmed;
        let mut stamps = Vec::new();
        let mut malformed = false;

        while let Some(after) = rest.strip_prefix('[') {
            let Some(end) = after.find(']') else {
                malformed = true;
                break;
            };
            let tag = &after[..end];
            rest = &after[end + 1..];
            if let Some(stamp) = parse_timestamp(tag) {
                stamps.push(stamp);
            } else if let Some((key, value)) = tag.split_once(':') {
                let value = value.trim();
                match key.trim().to_ascii_lowercase().as_str() {
                    "offset" => offset_ms = value.parse().unwrap_or(0),
                    "ti" => lyrics.title = Some(value.to_owned()),
                    "ar" => lyrics.artist = Some(value.to_owned()),
                    "al" => lyrics.album = Some(value.to_owned()),
                    "by" => lyrics.author = Some(value.to_owned()),
                    _ => {}
                }
            } else {
                malformed = true;
                break;
            }
        }

        if malformed || stamps.is_empty() {
            // Timed files frequently carry untimed section labels; those are not lyric lines.
            continue;
        }
        let (line_text, words) = parse_words(rest);
        for stamp in stamps {
            raw.push(RawLine {
                at_ms: stamp,
                text: line_text.clone(),
                words: words.clone(),
            });
        }
    }

    if raw.is_empty() {
        return parse_plain(text);
    }

    raw.sort_by_key(|line| line.at_ms);
    lyrics.synced = true;
    lyrics.lines = raw
        .into_iter()
        .map(|line| Line {
            at_ms: shift(line.at_ms, offset_ms),
            text: line.text,
            words: line
                .words
                .into_iter()
                .map(|word| Word {
                    at_ms: shift(word.at_ms, offset_ms),
                    text: word.text,
                })
                .collect(),
        })
        .collect();
    lyrics
}

/// Parses lyric bytes, decoding UTF-8 or falling back to Windows-1252.
#[must_use]
pub fn parse_bytes(bytes: &[u8]) -> Lyrics {
    parse(&decode(bytes))
}

/// Parses bytes as unsynced text regardless of any timestamps they contain.
#[must_use]
pub fn parse_plain_bytes(bytes: &[u8]) -> Lyrics {
    parse_plain(&decode(bytes))
}

/// Treats every non-blank line as a lyric line, with no timing.
#[must_use]
pub fn parse_plain(text: &str) -> Lyrics {
    let mut lines: Vec<Line> = text
        .lines()
        .map(|line| line.trim_end_matches('\r').trim_end().to_owned())
        .map(|text| Line {
            at_ms: 0,
            text,
            words: Vec::new(),
        })
        .collect();
    while lines.first().is_some_and(|line| line.text.is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|line| line.text.is_empty()) {
        lines.pop();
    }
    Lyrics {
        synced: false,
        lines,
        ..Lyrics::default()
    }
}

struct RawLine {
    at_ms: u64,
    text: String,
    words: Vec<Word>,
}

/// Parses `mm:ss.xx`, also accepting a colon before the fraction and one to three fraction
/// digits. Seconds out of range and stray text are rejected.
fn parse_timestamp(tag: &str) -> Option<u64> {
    let (minutes, rest) = tag.split_once(':')?;
    let minutes: u64 = minutes.trim().parse().ok()?;
    let (seconds, fraction) = match rest.split_once('.') {
        Some((seconds, fraction)) => (seconds, fraction),
        None => match rest.split_once(':') {
            Some((seconds, fraction)) => (seconds, fraction),
            None => (rest, ""),
        },
    };
    let seconds: u64 = seconds.trim().parse().ok()?;
    if seconds >= 60 {
        return None;
    }
    let fraction = fraction.trim();
    if !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let fraction_ms = match fraction.len() {
        0 => 0,
        1 => fraction.parse::<u64>().ok()? * 100,
        2 => fraction.parse::<u64>().ok()? * 10,
        3 => fraction.parse::<u64>().ok()?,
        _ => return None,
    };
    Some(minutes * 60_000 + seconds * 1_000 + fraction_ms)
}

/// Splits enhanced word stamps from the display text.
fn parse_words(input: &str) -> (String, Vec<Word>) {
    let mut display = String::new();
    let mut words = Vec::new();
    let mut pending = None;
    let mut text_start = 0;
    let mut search = 0;

    while search < input.len() {
        let Some(open) = input[search..].find('<').map(|index| search + index) else {
            break;
        };
        let Some(close) = input[open..].find('>').map(|index| open + index) else {
            break;
        };
        let Some(at_ms) = parse_timestamp(&input[open + 1..close]) else {
            search = open + 1;
            continue;
        };
        let chunk = &input[text_start..open];
        display.push_str(chunk);
        if let Some(previous) = pending.replace(at_ms) {
            words.push(Word {
                at_ms: previous,
                text: chunk.to_owned(),
            });
        }
        text_start = close + 1;
        search = close + 1;
    }

    let tail = &input[text_start..];
    display.push_str(tail);
    if let Some(at_ms) = pending {
        words.push(Word {
            at_ms,
            text: tail.to_owned(),
        });
    }
    (display.trim().to_owned(), words)
}

/// Applies the LRC offset: a positive offset shows each line earlier.
fn shift(at_ms: u64, offset_ms: i64) -> u64 {
    if offset_ms >= 0 {
        at_ms.saturating_sub(offset_ms.unsigned_abs())
    } else {
        at_ms.saturating_add(offset_ms.unsigned_abs())
    }
}

/// Decodes lyric bytes as UTF-8, falling back to Windows-1252.
fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&byte| windows1252(byte)).collect(),
    }
}

/// Maps one byte to the character Windows-1252 assigns it.
fn windows1252(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}',
        '\u{8f}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}',
        '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}',
        '\u{178}',
    ];
    if (0x80..=0x9f).contains(&byte) {
        HIGH[usize::from(byte - 0x80)]
    } else {
        char::from(byte)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_metadata_stamps_and_offset() {
        let lyrics = parse(
            "[ti:Example]\n[ar:Someone]\n[al:An Album]\n[by:A Person]\n\
             [offset:+500]\n[00:01.00]First\n[00:02.50]Second\n",
        );
        assert!(lyrics.synced);
        assert_eq!(lyrics.title.as_deref(), Some("Example"));
        assert_eq!(lyrics.artist.as_deref(), Some("Someone"));
        assert_eq!(lyrics.album.as_deref(), Some("An Album"));
        assert_eq!(lyrics.author.as_deref(), Some("A Person"));
        assert_eq!(lyrics.lines.len(), 2);
        assert_eq!(lyrics.lines[0].at_ms, 500, "positive offset moves lines up");
        assert_eq!(lyrics.lines[1].at_ms, 2_000);
        assert_eq!(lyrics.lines[1].text, "Second");
    }

    #[test]
    fn negative_offset_and_underflow_are_safe() {
        let lyrics = parse("[offset:-250]\n[00:00.10]Early\n");
        assert_eq!(lyrics.lines[0].at_ms, 350);
        let lyrics = parse("[offset:+9000]\n[00:01.00]Gone\n");
        assert_eq!(lyrics.lines[0].at_ms, 0);
    }

    #[test]
    fn several_stamps_on_one_line_repeat_the_text() {
        let lyrics = parse("[00:01.00][00:03.50]Chorus\n");
        assert_eq!(lyrics.lines.len(), 2);
        assert_eq!(lyrics.lines[0].text, "Chorus");
        assert_eq!(lyrics.lines[1].at_ms, 3_500);
        assert_eq!(lyrics.lines[1].text, "Chorus");
    }

    #[test]
    fn malformed_lines_are_skipped_without_panicking() {
        let lyrics = parse(
            "[00:01.00]Good\n[oops]bad\n[00:99.00]bad seconds\n[00:02.00\n[00:03.00]\n\
             [abc:def]ignored\n",
        );
        assert_eq!(lyrics.lines.len(), 2);
        assert_eq!(lyrics.lines[0].text, "Good");
        assert_eq!(lyrics.lines[1].text, "");
    }

    #[test]
    fn fraction_digits_and_colon_separator_are_accepted() {
        let lyrics = parse("[01:02.5]A\n[01:02:50]B\n[00:03.125]C\n");
        let times: Vec<u64> = lyrics.lines.iter().map(|line| line.at_ms).collect();
        assert_eq!(times, [3_125, 62_500, 62_500], "lines come out sorted");
    }

    #[test]
    fn line_lookup_uses_binary_search_and_returns_none_before_first() {
        let lyrics = parse("[00:05.00]First\n[00:10.00]Second\n[00:10.00]Again\n");
        assert_eq!(lyrics.line_at(0), None);
        assert_eq!(lyrics.line_at(4_999), None);
        assert_eq!(lyrics.line_at(5_000), Some(0));
        assert_eq!(lyrics.line_at(7_000), Some(0));
        assert_eq!(lyrics.line_at(10_000), Some(2));
        assert_eq!(lyrics.line_at(90_000), Some(2));
    }

    #[test]
    fn word_stamps_build_display_text_and_timing() {
        let lyrics = parse("[00:01.00]<00:01.00>Hello <00:01.60>wide <00:02.20>world\n");
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Hello wide world");
        assert_eq!(line.words.len(), 3);
        assert_eq!(line.words[0].at_ms, 1_000);
        assert_eq!(line.words[0].text, "Hello ");
        assert_eq!(line.words[2].at_ms, 2_200);
        assert_eq!(lyrics.word_at(0, 900), None);
        assert_eq!(lyrics.word_at(0, 1_000), Some(0));
        assert_eq!(lyrics.word_at(0, 1_900), Some(1));
        assert_eq!(lyrics.word_at(0, 5_000), Some(2));
    }

    #[test]
    fn unknown_angle_brackets_stay_in_the_text() {
        let lyrics = parse("[00:01.00]a < b <00:02.00>c\n");
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "a < b c");
        assert_eq!(line.words.len(), 1);
        assert_eq!(line.words[0].text, "c");
    }

    #[test]
    fn text_without_timestamps_is_unsynced() {
        let lyrics = parse("Just words\nNo timing here\n");
        assert!(!lyrics.synced);
        assert_eq!(lyrics.lines.len(), 2);
        assert_eq!(lyrics.lines[0].text, "Just words");
        assert_eq!(lyrics.line_at(10_000), None);
    }

    #[test]
    fn plain_text_trims_outer_blanks_and_keeps_inner_ones() {
        let lyrics = parse_plain("\n\nFirst\n\nSecond\n\n");
        assert_eq!(lyrics.lines.len(), 3);
        assert_eq!(lyrics.lines[1].text, "");
        assert_eq!(lyrics.lines[2].text, "Second");
    }

    #[test]
    fn empty_input_is_empty() {
        let lyrics = parse_bytes(b"");
        assert!(!lyrics.synced);
        assert!(lyrics.lines.is_empty());
    }
}
