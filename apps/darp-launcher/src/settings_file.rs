//! `settings.ini` read the way the runtime reads it, and changed one line
//! at a time.
//!
//! The runtime's rules (`crates/larp-hle/src/settings.rs` `read_text`,
//! `parse`, `layer_value`; `settings/file.rs` `File::parse`, `entry`,
//! `split_value`, `written`, `set`): the file is UTF-16 by its byte order
//! mark, else UTF-8 with a byte that is not UTF-8 read as U+FFFD; leading
//! byte order marks are dropped; lines are those of `str::lines`; a
//! `key = value` line is any line that is not blank, a comment or a header
//! and has a `=`; an old key reads as its current one; the last line of a
//! key counts.
//!
//! Unlike the runtime, which writes the whole file anew as UTF-8 with LF,
//! this keeps every line's own bytes and terminator, so a save changes the
//! bytes of the lines it edits or adds and nothing else. `tests` checks the
//! reading against the runtime's own `larp_hle::settings::layer_value`.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, Write as _};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};
use windows::core::PCWSTR;

use crate::hash::sha256_hex;
use crate::settings_table::{Page, Setting, TargetKind, find, renamed_key};

/// How the file's text is stored, from its first bytes (`decode_controls`
/// in the runtime).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// No byte order mark: UTF-8, a byte that is not UTF-8 read as U+FFFD
    /// (an accented letter in a code page) and written back as it was.
    Utf8,
    /// UTF-8 after `EF BB BF`.
    Utf8Bom,
    /// UTF-16 little-endian after `FF FE`.
    Utf16LeBom,
    /// UTF-16 big-endian after `FE FF`.
    Utf16BeBom,
}

impl Encoding {
    fn of(bytes: &[u8]) -> Encoding {
        // The runtime's order: FF FE, then FE FF, else UTF-8.
        match bytes {
            [0xFF, 0xFE, ..] => Encoding::Utf16LeBom,
            [0xFE, 0xFF, ..] => Encoding::Utf16BeBom,
            [0xEF, 0xBB, 0xBF, ..] => Encoding::Utf8Bom,
            _ => Encoding::Utf8,
        }
    }

    fn bom(self) -> &'static [u8] {
        match self {
            Encoding::Utf8 => b"",
            Encoding::Utf8Bom => b"\xEF\xBB\xBF",
            Encoding::Utf16LeBom => b"\xFF\xFE",
            Encoding::Utf16BeBom => b"\xFE\xFF",
        }
    }

    /// Bytes a unit of text takes: 1 for UTF-8, 2 for UTF-16.
    fn width(self) -> usize {
        match self {
            Encoding::Utf8 | Encoding::Utf8Bom => 1,
            Encoding::Utf16LeBom | Encoding::Utf16BeBom => 2,
        }
    }

    /// The units of `raw` (whole units only).
    fn units(self, raw: &[u8]) -> Vec<u16> {
        match self {
            Encoding::Utf8 | Encoding::Utf8Bom => raw.iter().map(|&b| u16::from(b)).collect(),
            Encoding::Utf16LeBom => raw
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect(),
            Encoding::Utf16BeBom => raw
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect(),
        }
    }

    fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Encoding::Utf8 | Encoding::Utf8Bom => text.as_bytes().to_vec(),
            Encoding::Utf16LeBom => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Encoding::Utf16BeBom => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        }
    }

    /// `raw` as the runtime reads it: a byte or unit that is not text is U+FFFD.
    fn decode(self, raw: &[u8]) -> String {
        match self {
            Encoding::Utf8 | Encoding::Utf8Bom => String::from_utf8_lossy(raw).into_owned(),
            Encoding::Utf16LeBom | Encoding::Utf16BeBom => char::decode_utf16(self.units(raw))
                .map(|c| c.unwrap_or('\u{FFFD}'))
                .collect(),
        }
    }

    /// The byte of `raw` where the text [`Self::decode`] makes of it
    /// reaches its byte `at` (a char boundary of that text).
    fn raw_offset(self, raw: &[u8], at: usize) -> usize {
        let (mut text, mut bytes) = (0, 0);
        match self {
            Encoding::Utf8 | Encoding::Utf8Bom => {
                for chunk in raw.utf8_chunks() {
                    let valid = chunk.valid().len();
                    if at <= text + valid {
                        return bytes + (at - text);
                    }
                    text += valid;
                    bytes += valid;
                    if !chunk.invalid().is_empty() {
                        // One U+FFFD for the whole invalid run, as `from_utf8_lossy`.
                        text += '\u{FFFD}'.len_utf8();
                        bytes += chunk.invalid().len();
                    }
                }
            }
            Encoding::Utf16LeBom | Encoding::Utf16BeBom => {
                for c in char::decode_utf16(self.units(raw)) {
                    if at <= text {
                        break;
                    }
                    let (len, units) = match c {
                        Ok(c) => (c.len_utf8(), c.len_utf16()),
                        Err(_) => ('\u{FFFD}'.len_utf8(), 1),
                    };
                    text += len;
                    bytes += units * 2;
                }
            }
        }
        bytes
    }

    fn terminator(self, term: Term) -> Vec<u8> {
        match term {
            Term::None => Vec::new(),
            Term::Lf => self.encode("\n"),
            Term::CrLf => self.encode("\r\n"),
        }
    }
}

/// A line's own end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Term {
    CrLf,
    Lf,
    /// The last line of a file with no newline at its end.
    None,
}

#[derive(Debug, Clone)]
struct Line {
    /// The line's bytes without its terminator, as read or as made.
    raw: Vec<u8>,
    /// Bytes at the start of `raw` that `text` leaves out: the byte order
    /// marks after the file's own on its first line, which the runtime drops.
    skip: usize,
    /// The line as the runtime reads it.
    text: String,
    term: Term,
}

impl Line {
    fn new(encoding: Encoding, text: String, term: Term) -> Line {
        Line {
            raw: encoding.encode(&text),
            skip: 0,
            text,
            term,
        }
    }

    /// The key of a `key = value` line, an old key as its current one.
    fn key(&self) -> Option<&str> {
        entry(&self.text).map(|(k, _)| renamed_key(k).unwrap_or(k))
    }
}

/// An option's value in the file, as the runtime takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// `default`: the title's own value (the layer's, for a layer option).
    Default,
    /// The option's choice at this index.
    Choice(usize),
    /// A value that is none of the option's (the runtime ignores it), as written.
    Unknown(String),
    /// No line for the option.
    Missing,
}

/// Why [`SettingsFile::save`] wrote nothing.
#[derive(Debug)]
pub enum SaveError {
    /// The file's bytes are not those read (the game's F10 menu saved, or
    /// it was edited or removed): a save would undo that change.
    ChangedSinceRead,
    Io(io::Error),
}

impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> SaveError {
        SaveError::Io(e)
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::ChangedSinceRead => f.write_str("settings.ini changed since it was read"),
            SaveError::Io(e) => write!(f, "{e}"),
        }
    }
}

/// `settings.ini` as lines that keep their own bytes.
#[derive(Debug, Clone)]
pub struct SettingsFile {
    encoding: Encoding,
    lines: Vec<Line>,
    /// A last odd byte of a UTF-16 file, which the runtime does not read.
    tail: Vec<u8>,
    /// Length and SHA-256 of the bytes read.
    fingerprint: (usize, String),
}

impl SettingsFile {
    /// The file at `path`. A missing file is `NotFound`: the launcher never
    /// makes one (the runtime writes it at its first start).
    pub fn read(path: &Path) -> io::Result<SettingsFile> {
        let bytes = fs::read(path)?;
        let fingerprint = (bytes.len(), sha256_hex(&bytes)?);
        let encoding = Encoding::of(&bytes);
        let body = &bytes[encoding.bom().len()..];
        let width = encoding.width();
        let (body, tail) = body.split_at(body.len() - body.len() % width);
        let units = encoding.units(body);
        // `str::lines`: split after each LF, a CR before it is part of the
        // end; a last line with no LF only if it is not empty.
        let mut lines = Vec::new();
        let mut start = 0;
        let mut push = |from: usize, to: usize, term: Term| {
            let raw = body[from * width..to * width].to_vec();
            let text = encoding.decode(&raw);
            lines.push(Line {
                raw,
                skip: 0,
                text,
                term,
            });
        };
        for (i, &unit) in units.iter().enumerate() {
            if unit == u16::from(b'\n') {
                let crlf = i > start && units[i - 1] == u16::from(b'\r');
                push(
                    start,
                    if crlf { i - 1 } else { i },
                    if crlf { Term::CrLf } else { Term::Lf },
                );
                start = i + 1;
            }
        }
        if start < units.len() {
            push(start, units.len(), Term::None);
        }
        // The runtime drops the byte order mark and any after it.
        if let Some(first) = lines.first_mut() {
            let kept = first.text.trim_start_matches('\u{FEFF}').len();
            let marks = (first.text.len() - kept) / '\u{FEFF}'.len_utf8();
            first.skip = marks * encoding.encode("\u{FEFF}").len();
            first.text.drain(..first.text.len() - kept);
        }
        Ok(SettingsFile {
            encoding,
            lines,
            tail: tail.to_vec(),
            fingerprint,
        })
    }

    #[cfg_attr(not(test), allow(dead_code, reason = "the reader's tests check it"))]
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// The value of `key`'s last line, as written (quotes and inline comment
    /// taken off); an old key's line counts for its current key. This is
    /// what `larp_hle::settings::layer_value` returns.
    pub fn value(&self, key: &str) -> Option<&str> {
        self.lines
            .iter()
            .rev()
            .find(|l| l.key() == Some(key))
            .and_then(|l| entry(&l.text))
            .map(|(_, v)| v)
    }

    /// The option's value as the runtime takes it (its `load`): the last
    /// line whose value it can read; a line it cannot read is ignored. With
    /// lines but none read, the last line's value as [`Pick::Unknown`].
    pub fn pick(&self, s: &Setting) -> Pick {
        let mut unknown = None;
        for l in self.lines.iter().rev() {
            if l.key() != Some(s.key) {
                continue;
            }
            let Some((_, value)) = entry(&l.text) else {
                continue;
            };
            match parse_choice(s, value) {
                Pick::Unknown(v) => {
                    unknown.get_or_insert(Pick::Unknown(v));
                }
                pick => return pick,
            }
        }
        unknown.unwrap_or(Pick::Missing)
    }

    /// `key = value` in place of the key's last line (an old key's line
    /// included), keeping that line's inline comment and its bytes; else
    /// after the last entry of the option's section, else in a new section
    /// at the end of the file. An old key is written as its current one. A
    /// key that is no option and has no line is not added: the launcher
    /// changes options only.
    pub fn set(&mut self, key: &str, value: &str) {
        let key = renamed_key(key).unwrap_or(key);
        let new = format!("{key} = {}", written(value));
        if let Some(i) = self.lines.iter().rposition(|l| l.key() == Some(key)) {
            let encoding = self.encoding;
            let old = &mut self.lines[i];
            let mut raw = old.raw[..old.skip].to_vec();
            match comment_span(&old.text) {
                Some((from, to)) => {
                    // The comment's own bytes, so one that is not UTF-8 stays as it was.
                    let body = &old.raw[old.skip..];
                    let span = encoding.raw_offset(body, from)..encoding.raw_offset(body, to);
                    raw.extend(encoding.encode(&format!("{new} ")));
                    raw.extend_from_slice(&body[span]);
                    old.text = format!("{new} {}", &old.text[from..to]);
                }
                None => {
                    raw.extend(encoding.encode(&new));
                    old.text = new;
                }
            }
            old.raw = raw;
            return;
        }
        let Some(setting) = find(key) else { return };
        let header = format!("[{}]", section(setting.page));
        match self.lines.iter().position(|l| l.text.trim() == header) {
            Some(start) => {
                // After the section's last entry, or its header.
                let end = self.lines[start + 1..]
                    .iter()
                    .position(|l| l.text.trim().starts_with('['))
                    .map_or(self.lines.len(), |n| start + 1 + n);
                let after = (start + 1..end)
                    .rev()
                    .find(|&i| entry(&self.lines[i].text).is_some())
                    .unwrap_or(start);
                self.insert(after + 1, new);
            }
            None => {
                let at = self.lines.len();
                self.insert(at, String::new());
                self.insert(at + 1, header);
                self.insert(at + 2, new);
            }
        }
    }

    /// A new line at `at`, ended as the file's first line with an end (CRLF
    /// in a file with none). At the end of a file that has no newline at its
    /// end, the line before gets one and the new line none.
    fn insert(&mut self, at: usize, text: String) {
        let term = self
            .lines
            .iter()
            .map(|l| l.term)
            .find(|&t| t != Term::None)
            .unwrap_or(Term::CrLf);
        let mut line = Line::new(self.encoding, text, term);
        if at == self.lines.len()
            && let Some(last) = self.lines.last_mut()
            && last.term == Term::None
        {
            last.term = term;
            line.term = Term::None;
        }
        self.lines.insert(at, line);
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = self.encoding.bom().to_vec();
        for l in &self.lines {
            out.extend_from_slice(&l.raw);
            out.extend(self.encoding.terminator(l.term));
        }
        out.extend_from_slice(&self.tail);
        out
    }

    /// Writes the file to `path` if its bytes there are still those read:
    /// to `settings.ini.darp-tmp` beside it, then in its place. Nothing is
    /// written when nothing changed. After a save the file's bytes are new,
    /// so a later save needs a new [`Self::read`].
    pub fn save(&self, path: &Path) -> Result<(), SaveError> {
        let now = match fs::read(path) {
            Ok(now) => now,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(SaveError::ChangedSinceRead);
            }
            Err(e) => return Err(e.into()),
        };
        if (now.len(), sha256_hex(&now)?) != self.fingerprint {
            return Err(SaveError::ChangedSinceRead);
        }
        let bytes = self.bytes();
        if bytes == now {
            return Ok(());
        }
        let tmp = temp_path(path)?;
        let written = write_through(&tmp, &bytes).and_then(|()| replace(&tmp, path));
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        Ok(written?)
    }
}

fn temp_path(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
    let mut tmp = OsString::from(name);
    tmp.push(".darp-tmp");
    Ok(path.with_file_name(tmp))
}

fn write_through(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// `from` moved over `to`, on disk when this returns.
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both are NUL-terminated UTF-16 strings that live through the call.
    unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|e| {
        // A Win32 error code as an HRESULT (`0x8007xxxx`): the code itself,
        // so that `io::Error::kind` knows it.
        let code = e.code().0 as u32;
        if code & 0xFFFF_0000 == 0x8007_0000 {
            io::Error::from_raw_os_error((code & 0xFFFF) as i32)
        } else {
            io::Error::from(e)
        }
    })
}

/// The section an option's page is in (`file.rs` `section`).
fn section(page: Page) -> &'static str {
    match page {
        Page::Picture => "picture",
        Page::Untested => "untested",
    }
}

/// A `key = value` line's value (the text after `=`) split into the value
/// and where its inline comment starts, if it has one. The runtime's
/// `split_value` (`crates/larp-hle/src/settings/file.rs`): a `;` or `#`
/// starts a comment; a value in double quotes is read up to its closing
/// quote, the first quote followed by spaces and a comment, or with none
/// the last quote followed only by spaces; a value with no such quote is
/// read the plain way.
fn split_value(value: &str) -> (&str, Option<usize>) {
    let start = value.len() - value.trim_start().len();
    if let Some(rest) = value[start..].strip_prefix('"') {
        let mut quotes = rest.match_indices('"').map(|(at, _)| at);
        let end = quotes
            .clone()
            .find(|&at| rest[at + 1..].trim_start().starts_with([';', '#']))
            .or_else(|| {
                quotes
                    .next_back()
                    .filter(|&at| rest[at + 1..].trim().is_empty())
            });
        if let Some(end) = end {
            let after = start + 1 + end + 1;
            let comment = value[after..].find([';', '#']).map(|at| after + at);
            return (&rest[..end], comment);
        }
    }
    let comment = value.find([';', '#']);
    (value[..comment.unwrap_or(value.len())].trim(), comment)
}

/// `value` as the runtime's save writes it (`file.rs` `written`): in
/// double quotes when, written plain, it would not read back as itself.
fn written(value: &str) -> std::borrow::Cow<'_, str> {
    if value.contains([';', '#']) || value.trim() != value || value.starts_with('"') {
        format!("\"{value}\"").into()
    } else {
        value.into()
    }
}

/// A line's key and value, if it is a `key = value` line (`file.rs` `entry`).
fn entry(line: &str) -> Option<(&str, &str)> {
    let t = line.trim();
    if t.is_empty() || t.starts_with([';', '#', '[']) {
        return None;
    }
    let (key, value) = t.split_once('=')?;
    Some((key.trim(), split_value(value).0))
}

/// Where a `key = value` line's inline comment is: from its `;` or `#` to
/// its end without trailing spaces (`file.rs` `inline_comment`).
fn comment_span(line: &str) -> Option<(usize, usize)> {
    let (key, value) = line.split_once('=')?;
    let at = split_value(value).1?;
    let from = key.len() + 1 + at;
    Some((from, from + value[at..].trim_end().len()))
}

/// The runtime's `parse`: `default` (any case), a choice's text (any case;
/// for the output size also `4k`, `1440p` and the like), or a number within
/// 1e-4 of a choice's.
pub fn parse_choice(s: &Setting, value: &str) -> Pick {
    if value.eq_ignore_ascii_case("default") {
        return Pick::Default;
    }
    let lookup = if s.target == TargetKind::OutputSize {
        output_size_alias(value)
    } else {
        value
    };
    if let Some(i) = s
        .choices
        .iter()
        .position(|c| c.text.eq_ignore_ascii_case(lookup))
    {
        return Pick::Choice(i);
    }
    value
        .parse::<f64>()
        .ok()
        .and_then(|n| s.choices.iter().position(|c| (c.value - n).abs() < 1e-4))
        .map_or_else(|| Pick::Unknown(value.to_owned()), Pick::Choice)
}

/// An output size's short name as its choice's text (the runtime's
/// `output_size_alias`); any other text trimmed.
pub fn output_size_alias(text: &str) -> &str {
    let t = text.trim();
    if t.eq_ignore_ascii_case("4k") || t.eq_ignore_ascii_case("2160p") {
        "3840x2160"
    } else if t.eq_ignore_ascii_case("1440p") {
        "2560x1440"
    } else if t.eq_ignore_ascii_case("1080p") {
        "1920x1080"
    } else if t.eq_ignore_ascii_case("936p") {
        "1664x936"
    } else if t.eq_ignore_ascii_case("720p") {
        "1280x720"
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::settings_table::{RENAMED_KEYS, SETTINGS};

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "darp-launcher-settings-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn units_le(units: &[u16]) -> Vec<u8> {
        units.iter().flat_map(|u| u.to_le_bytes()).collect()
    }

    fn utf16le(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(units_le(&text.encode_utf16().collect::<Vec<_>>()));
        bytes
    }

    fn utf16be(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xFE, 0xFF];
        bytes.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        bytes
    }

    fn idx(s: &Setting, text: &str) -> usize {
        s.choices.iter().position(|c| c.text == text).unwrap()
    }

    /// `before` written to a scratch `settings.ini`, read, changed by `edit`,
    /// saved; the bytes saved.
    fn edited(tag: &str, before: &[u8], edit: impl FnOnce(&mut SettingsFile)) -> Vec<u8> {
        let dir = scratch(tag);
        let path = dir.join("settings.ini");
        fs::write(&path, before).unwrap();
        let mut file = SettingsFile::read(&path).unwrap();
        edit(&mut file);
        file.save(&path).unwrap();
        let after = fs::read(&path).unwrap();
        let _ = fs::remove_dir_all(&dir);
        after
    }

    /// Keys compared besides the options and the old keys: the runtime's
    /// layer keys, the keys of the quoting fixture, a line with no key and
    /// a key no file has.
    const EXTRA_KEYS: &[&str] = &[
        "pipeline_cache_dir",
        "keep_graphics_pipelines",
        "a",
        "b",
        "c",
        "d",
        "e",
        "f",
        "g",
        "h",
        "i",
        "j",
        "k",
        "",
        "no_such_key",
    ];

    fn fixtures(dir: &Path) -> Vec<PathBuf> {
        let mut odd_utf16 = utf16le("hdr = on\r\nframe_rate = 30\r\n");
        odd_utf16.push(0x41);
        let files: Vec<Vec<u8>> = vec![
            // Plain CRLF.
            b"[picture]\r\nresolution = 1440p\r\nframe_rate = 60\r\nhdr = on ; mine\r\n\r\n[untested]\r\ntaa = off\r\n".to_vec(),
            // LF, spacing, no newline at the end.
            b"[picture]\nresolution = 1920x1080\nframe_rate=120\n  upscaler =   fsr   \n[untested]\nmotion_blur = on".to_vec(),
            // UTF-8 with a byte order mark, a key on the first line.
            b"\xEF\xBB\xBFupscaler = fsr ; comment\n[picture]\nreflex = on\n".to_vec(),
            // Two byte order marks.
            b"\xEF\xBB\xBF\xEF\xBB\xBFhdr = on\r\n[picture]\r\nframe_rate = 40\r\n".to_vec(),
            // UTF-16LE with its mark.
            utf16le("[picture]\r\nresolution = 4k ; mine\r\nframe_rate = 30\r\n"),
            // UTF-16BE with its mark, mixed terminators.
            utf16be("[picture]\nhdr = on\r\nframe_rate = 40\n"),
            // UTF-16LE with an odd byte at the end.
            odd_utf16,
            // An accented comment saved as ANSI (Windows-1252 0xE9, 0xE0).
            b"; r\xE9glages\r\n[picture]\r\nframe_rate = 120 ; d\xE9j\xE0 vu\r\nhdr = off # \xE9t\xE9\r\n".to_vec(),
            // The same key in [picture] and [untested].
            b"[picture]\nhdr = on\nframe_rate = 60\n[untested]\nhdr = off\nframe_rate = 30\n".to_vec(),
            // Old keys.
            b"[untested]\nlod_scale = 2\nobject_detail_distance = 1\nlod_scale = 0.5\ntex_lod_scale_global = 0.75 ; mine\n".to_vec(),
            // Quoted values holding ';' and '#'.
            b"[picture]\nupscaler = \"fsr ; x\" ; mine\nresolution = \"1920x1080\"\n[layer]\npipeline_cache_dir = \"D:\\My #1 games\\cache\" ; mine\n".to_vec(),
            // Inline comments.
            b"[picture]\nframe_rate = 60;x\nupscaler = fsr#y\nhdr = on # z\nreflex = ; nothing\n".to_vec(),
            // The runtime's own quoting cases (`file.rs` `a_quoted_value_keeps_its_semicolons_and_hashes`).
            concat!(
                "[untested]\n",
                "a = \"D:\\My #1 games\\cache\" ; mine\n",
                "b = \"E:\\a ; b\"#note\n",
                "c = \"D:\\C# games\"\n",
                "d = \" padded \"\n",
                "e = \"no end ; cut\n",
                "f = \"\"a\" b\" ; q\n",
                "g = \"a\"junk ; j\n",
                "h = a\"b\n",
                "i = \"b\" ; x\"\n",
                "j = \"b\" ; x\"y\n",
                "k = \"D:\\games\" ; \"old\"\n",
            )
            .as_bytes()
            .to_vec(),
            // Odd lines: indented, not an entry, no key, an unclosed header,
            // CR CR LF, a bare CR at the end.
            b"[picture]\r\n  hdr = on\r\nnot an entry\r\n= orphan\r\n[broken\r\nframe_rate = 60\r\r\nresolution = 720p\r".to_vec(),
            // Empty.
            Vec::new(),
        ];
        files
            .into_iter()
            .enumerate()
            .map(|(i, bytes)| {
                let path = dir.join(format!("f{i}.ini"));
                fs::write(&path, bytes).unwrap();
                path
            })
            .collect()
    }

    #[test]
    fn both_readers_agree_on_every_fixture() {
        let dir = scratch("agree");
        let files = fixtures(&dir);
        let last = files.len() - 1;
        for (n, f) in files.iter().enumerate() {
            let file = SettingsFile::read(f).unwrap();
            let keys = SETTINGS
                .iter()
                .map(|s| s.key)
                .chain(RENAMED_KEYS.iter().map(|&(old, _)| old))
                .chain(EXTRA_KEYS.iter().copied());
            let mut found = 0;
            for key in keys {
                let ours = file.value(key).map(str::to_owned);
                found += usize::from(ours.is_some());
                assert_eq!(
                    ours,
                    larp_hle::settings::layer_value(f, key),
                    "{} {key}",
                    f.display()
                );
            }
            // Only the empty file has no value at all.
            assert_eq!(found == 0, n == last, "{}", f.display());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn values_read_as_written_last_line_old_keys_as_current() {
        let dir = scratch("values");
        let files = fixtures(&dir);
        let read = |n: usize| SettingsFile::read(&files[n]).unwrap();
        assert_eq!(read(0).encoding(), Encoding::Utf8);
        assert_eq!(read(2).encoding(), Encoding::Utf8Bom);
        assert_eq!(read(4).encoding(), Encoding::Utf16LeBom);
        assert_eq!(read(5).encoding(), Encoding::Utf16BeBom);
        assert_eq!(read(0).value("hdr"), Some("on"));
        assert_eq!(read(2).value("upscaler"), Some("fsr"));
        assert_eq!(read(3).value("hdr"), Some("on"));
        assert_eq!(read(4).value("resolution"), Some("4k"));
        assert_eq!(read(5).value("frame_rate"), Some("40"));
        assert_eq!(read(7).value("frame_rate"), Some("120"));
        assert_eq!(read(8).value("hdr"), Some("off"));
        assert_eq!(read(9).value("object_detail_distance"), Some("0.5"));
        assert_eq!(read(9).value("texture_distance_all"), Some("0.75"));
        assert_eq!(read(9).value("lod_scale"), None);
        assert_eq!(read(10).value("upscaler"), Some("fsr ; x"));
        assert_eq!(read(11).value("reflex"), Some(""));
        assert_eq!(read(13).value("resolution"), Some("720p"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_choice_matches_runtime_rules() {
        let res = find("resolution").unwrap();
        assert_eq!(
            parse_choice(res, "1440P"),
            Pick::Choice(idx(res, "2560x1440"))
        );
        assert_eq!(parse_choice(res, "4K"), Pick::Choice(idx(res, "3840x2160")));
        assert_eq!(
            parse_choice(res, "2560X1440"),
            Pick::Choice(idx(res, "2560x1440"))
        );
        assert_eq!(parse_choice(res, "DEFAULT"), Pick::Default);
        assert_eq!(
            parse_choice(res, "800x600"),
            Pick::Unknown("800x600".to_owned())
        );
        let fr = find("frame_rate").unwrap();
        assert_eq!(parse_choice(fr, "60.00001"), Pick::Choice(idx(fr, "60")));
        assert!(matches!(parse_choice(fr, "59"), Pick::Unknown(_)));
        // An alias is for the output size only.
        assert!(matches!(parse_choice(fr, "1080p"), Pick::Unknown(_)));
        assert_eq!(output_size_alias(" 2160P "), "3840x2160");
        assert_eq!(output_size_alias("936p"), "1664x936");
        assert_eq!(output_size_alias("720p"), "1280x720");
        assert_eq!(output_size_alias(" other "), "other");
    }

    #[test]
    fn pick_is_the_last_line_the_runtime_takes() {
        let dir = scratch("pick");
        let path = dir.join("settings.ini");
        fs::write(
            &path,
            b"[picture]\nhdr = off\nhdr = on\nhdr = bogus\nframe_rate = bogus\nupscaler = Default\n[untested]\nobject_detail_distance = 1\nlod_scale = 2\n",
        )
        .unwrap();
        let file = SettingsFile::read(&path).unwrap();
        let _ = fs::remove_dir_all(&dir);
        let hdr = find("hdr").unwrap();
        // The runtime skips a value it cannot read and keeps the one before.
        assert_eq!(file.pick(hdr), Pick::Choice(idx(hdr, "on")));
        assert_eq!(
            file.pick(find("frame_rate").unwrap()),
            Pick::Unknown("bogus".to_owned())
        );
        assert_eq!(file.pick(find("upscaler").unwrap()), Pick::Default);
        assert_eq!(file.pick(find("resolution").unwrap()), Pick::Missing);
        let odd = find("object_detail_distance").unwrap();
        assert_eq!(file.pick(odd), Pick::Choice(idx(odd, "2")));
    }

    #[test]
    fn untouched_bytes_survive_edit_crlf_lf_mix_no_final_newline() {
        let before =
            b"[picture]\r\n; note\nresolution = 1920x1080 ; mine\r\nframe_rate = 60".to_vec();
        let after = edited("mix", &before, |f| f.set("frame_rate", "120"));
        assert_eq!(
            after,
            b"[picture]\r\n; note\nresolution = 1920x1080 ; mine\r\nframe_rate = 120".to_vec()
        );
        let after = edited("mix2", &before, |f| f.set("resolution", "1440p"));
        assert_eq!(
            after,
            b"[picture]\r\n; note\nresolution = 1440p ; mine\r\nframe_rate = 60".to_vec()
        );
    }

    #[test]
    fn untouched_bytes_survive_edit_utf16_and_ansi() {
        // UTF-16LE: a lone surrogate in a comment, mixed terminators, an odd
        // byte at the end.
        let text = |rate: &str| {
            let mut units: Vec<u16> = vec![0xFEFF];
            units.extend("; ".encode_utf16());
            units.push(0xD800);
            units.extend(format!(" note\r\n[picture]\r\nresolution = 4k ; mine\nframe_rate = {rate} ; caf\u{e9}\r\nhdr = off").encode_utf16());
            let mut bytes = units_le(&units);
            bytes.push(0x41);
            bytes
        };
        let after = edited("utf16", &text("60"), |f| f.set("frame_rate", "120"));
        assert_eq!(after, text("120"));

        // UTF-16BE.
        let before = utf16be("[picture]\nhdr = off ; \u{e9}t\u{e9}\nframe_rate = 60\n");
        let after = edited("utf16be", &before, |f| f.set("hdr", "on"));
        assert_eq!(
            after,
            utf16be("[picture]\nhdr = on ; \u{e9}t\u{e9}\nframe_rate = 60\n")
        );

        // ANSI: 0xE9 in a comment line and in the edited line's own comment.
        let before =
            b"; r\xE9glages\r\n[picture]\r\nframe_rate = 60 ; d\xE9j\xE0 vu  \r\nhdr = off\r\n";
        let after = edited("ansi", before, |f| f.set("frame_rate", "120"));
        assert_eq!(
            after,
            b"; r\xE9glages\r\n[picture]\r\nframe_rate = 120 ; d\xE9j\xE0 vu\r\nhdr = off\r\n"
        );

        // UTF-8 with its mark, the first line edited.
        let before = b"\xEF\xBB\xBFhdr = off ; first\r\n[picture]\r\n";
        let after = edited("bom", before, |f| f.set("hdr", "on"));
        assert_eq!(after, b"\xEF\xBB\xBFhdr = on ; first\r\n[picture]\r\n");
    }

    #[test]
    fn set_replaces_last_line_keeps_inline_comment() {
        let before = b"[picture]\nhdr = on ; first\n  hdr=off   ; mine  \nframe_rate = 60\n";
        let after = edited("last", before, |f| f.set("hdr", "on"));
        assert_eq!(
            after,
            b"[picture]\nhdr = on ; first\nhdr = on ; mine\nframe_rate = 60\n"
        );
        // A value that needs quotes gets them, as the runtime writes it.
        let before = b"[layer]\npipeline_cache_dir = D:\\old ; moved\n";
        let after = edited("quote", before, |f| {
            f.set("pipeline_cache_dir", "D:\\My #1 games")
        });
        assert_eq!(
            after,
            b"[layer]\npipeline_cache_dir = \"D:\\My #1 games\" ; moved\n"
        );
    }

    #[test]
    fn values_written_read_back_through_the_runtime() {
        // The runtime's own round-trip cases (`file.rs` `a_folder_saved_from_the_menu_reads_back_whole`).
        for (n, folder) in [
            "D:\\My #1 games\\cache",
            "D:\\My ; archive\\cache",
            "D:\\C# games",
            "E:\\a;b",
            "\"foo",
            "\"a\" b\"",
            " x\" ",
            "D:\\larp cache",
        ]
        .into_iter()
        .enumerate()
        {
            let dir = scratch(&format!("back{n}"));
            let path = dir.join("settings.ini");
            fs::write(&path, b"[layer]\npipeline_cache_dir = D:\\old ; moved\n").unwrap();
            let mut file = SettingsFile::read(&path).unwrap();
            file.set("pipeline_cache_dir", folder);
            assert_eq!(file.value("pipeline_cache_dir"), Some(folder));
            file.save(&path).unwrap();
            let runtime = larp_hle::settings::layer_value(&path, "pipeline_cache_dir");
            let ours = SettingsFile::read(&path)
                .unwrap()
                .value("pipeline_cache_dir")
                .map(str::to_owned);
            let _ = fs::remove_dir_all(&dir);
            assert_eq!(runtime.as_deref(), Some(folder));
            assert_eq!(ours.as_deref(), Some(folder));
        }
    }

    #[test]
    fn set_appends_missing_key_to_its_section_and_missing_section_at_end() {
        let before = b"[picture]\r\nresolution = 1440p\r\n; about the next\r\n\r\n[layer]\r\npipeline_cache_dir = default\r\n";
        let after = edited("append", before, |f| {
            f.set("frame_rate", "60");
            f.set("object_detail_distance", "2");
        });
        assert_eq!(
            after,
            b"[picture]\r\nresolution = 1440p\r\nframe_rate = 60\r\n; about the next\r\n\r\n[layer]\r\npipeline_cache_dir = default\r\n\r\n[untested]\r\nobject_detail_distance = 2\r\n"
        );
        // A section with no entry: after its header, with the file's first terminator.
        let after = edited("header", b"; top\r\n[picture]\n[untested]\n", |f| {
            f.set("hdr", "on")
        });
        assert_eq!(after, b"; top\r\n[picture]\nhdr = on\r\n[untested]\n");
        // No newline at the end stays so.
        let after = edited("nofinal", b"[picture]\nhdr = on", |f| {
            f.set("frame_rate", "60")
        });
        assert_eq!(after, b"[picture]\nhdr = on\nframe_rate = 60");
        let after = edited("nofinal2", b"[picture]\nhdr = on", |f| {
            f.set("object_detail_distance", "2")
        });
        assert_eq!(
            after,
            b"[picture]\nhdr = on\n\n[untested]\nobject_detail_distance = 2"
        );
        // An empty file: CRLF.
        let after = edited("empty", b"", |f| f.set("hdr", "on"));
        assert_eq!(after, b"\r\n[picture]\r\nhdr = on\r\n");
        // UTF-16: the new lines in UTF-16.
        let after = edited("append16", &utf16le("[picture]\nhdr = on\n"), |f| {
            f.set("frame_rate", "60")
        });
        assert_eq!(after, utf16le("[picture]\nhdr = on\nframe_rate = 60\n"));
        // A key that is no option and not in the file is not added.
        let after = edited("unknown", b"[picture]\n", |f| f.set("no_such_key", "1"));
        assert_eq!(after, b"[picture]\n");
    }

    #[test]
    fn old_key_is_written_as_current_key() {
        let after = edited("old", b"[untested]\nlod_scale = 1 ; mine\n", |f| {
            f.set("object_detail_distance", "2")
        });
        assert_eq!(after, b"[untested]\nobject_detail_distance = 2 ; mine\n");
        let after = edited("old2", b"[untested]\nlod_scale = 1\n", |f| {
            f.set("lod_scale", "2")
        });
        assert_eq!(after, b"[untested]\nobject_detail_distance = 2\n");
    }

    #[test]
    fn save_refuses_when_file_changed_since_read() {
        let dir = scratch("changed");
        let p = dir.join("settings.ini");
        fs::write(&p, b"[picture]\nhdr = off\n").unwrap();
        let mut f = SettingsFile::read(&p).unwrap();
        f.set("frame_rate", "60");
        fs::write(&p, b"[picture]\nhdr = on\n").unwrap();
        assert!(matches!(f.save(&p), Err(SaveError::ChangedSinceRead)));
        assert_eq!(fs::read(&p).unwrap(), b"[picture]\nhdr = on\n");
        // Same length, other bytes.
        fs::write(&p, b"[picture]\nhdr = no\n").unwrap();
        let g = SettingsFile::read(&p).unwrap();
        fs::write(&p, b"[picture]\nhdr = ok\n").unwrap();
        assert!(matches!(g.save(&p), Err(SaveError::ChangedSinceRead)));
        assert_eq!(fs::read(&p).unwrap(), b"[picture]\nhdr = ok\n");
        // Deleted since: not made again.
        fs::remove_file(&p).unwrap();
        assert!(matches!(g.save(&p), Err(SaveError::ChangedSinceRead)));
        assert!(!p.exists());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_not_created() {
        let dir = scratch("missing");
        let missing = dir.join("settings.ini");
        assert_eq!(
            SettingsFile::read(&missing).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(!missing.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_temp_file_left_after_save() {
        let dir = scratch("tmp");
        let p = dir.join("settings.ini");
        fs::write(&p, b"[picture]\nhdr = off\n").unwrap();
        let mut f = SettingsFile::read(&p).unwrap();
        f.set("hdr", "on");
        f.save(&p).unwrap();
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["settings.ini"]);
        assert_eq!(fs::read(&p).unwrap(), b"[picture]\nhdr = on\n");
        // A stale temp file from a killed save is replaced, not kept.
        fs::write(dir.join("settings.ini.darp-tmp"), b"stale").unwrap();
        let mut f = SettingsFile::read(&p).unwrap();
        f.set("hdr", "off");
        f.save(&p).unwrap();
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["settings.ini"]);
        assert_eq!(fs::read(&p).unwrap(), b"[picture]\nhdr = off\n");
        let _ = fs::remove_dir_all(&dir);
    }
}
