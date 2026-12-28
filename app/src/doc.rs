// SPDX-License-Identifier: MIT
//! Documents (one Scintilla document per tab), file I/O and session restore.

use crate::languages::{self, Lang};
use lbf_text::encoding::{self, Eol, TextEncoding};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Files larger than this are refused (they belong in a dedicated large-file viewer).
pub const MAX_FILE_BYTES: u64 = 512 << 20;

pub struct Doc {
    pub path: Option<PathBuf>,
    /// Scintilla document pointer (we hold one reference).
    pub ptr: isize,
    pub encoding: TextEncoding,
    pub eol: Eol,
    pub lang: &'static Lang,
    /// Number for "Untitled N".
    pub untitled: u32,
    pub modified: bool,
    /// Right-to-left paragraphs (Persian/Arabic/Hebrew documents).
    pub rtl: bool,
    /// The user chose the direction; it is no longer guessed from the text.
    pub rtl_chosen: bool,
    /// The editor of a right-to-left document, which then holds the text; `ptr` is an empty scratch document.
    pub rich: Option<crate::rich::Rich>,
    /// Saved view state when another tab is active.
    pub first_line: isize,
    pub sel: (isize, isize),
}

impl Doc {
    pub fn title(&self, untitled_label: &str) -> String {
        match &self.path {
            Some(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            None => format!("{untitled_label} {}", self.untitled),
        }
    }
}

/// Reads and decodes a file.
pub fn read_file(path: &Path) -> std::io::Result<(String, TextEncoding, Eol, &'static Lang)> {
    let len = std::fs::metadata(path)?.len();
    if len > MAX_FILE_BYTES {
        return Err(std::io::Error::other(format!("file is larger than {} MB", MAX_FILE_BYTES >> 20)));
    }
    let bytes = std::fs::read(path)?;
    let (text, enc) = encoding::decode(&bytes);
    let eol = encoding::detect_eol(&text);
    Ok((text, enc, eol, languages::for_path(path)))
}

#[derive(Debug)]
pub enum SaveError {
    /// Some characters cannot be represented in the file's encoding.
    Unrepresentable,
    Io(std::io::Error),
}

/// Encodes and writes atomically (temp file + rename).
pub fn write_file(path: &Path, text: &str, enc: TextEncoding) -> Result<(), SaveError> {
    let bytes = encoding::encode(text, enc).ok_or(SaveError::Unrepresentable)?;
    let tmp = path.with_extension(format!("{}.lbfpad-tmp", path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()));
    std::fs::write(&tmp, &bytes).map_err(SaveError::Io)?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        SaveError::Io(e)
    })
}

/// True when most letters are from right-to-left scripts (Arabic, Persian, Hebrew…).
pub fn mostly_rtl(text: &str) -> bool {
    let (mut rtl, mut letters) = (0usize, 0usize);
    for c in text.chars().take(65536) {
        if c.is_alphabetic() {
            letters += 1;
            if matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF) {
                rtl += 1;
            }
        }
    }
    letters > 0 && rtl * 2 > letters
}

// ---- session ------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionTab {
    pub path: Option<String>,
    /// Unsaved content kept in the data folder (UTF-8).
    pub backup: Option<String>,
    pub encoding: String,
    pub bom: bool,
    pub rtl: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub tabs: Vec<SessionTab>,
    pub active: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rtl_detection() {
        assert!(mostly_rtl("سلام دنیا، این یک متن فارسی است. Hello"));
        assert!(!mostly_rtl("fn main() { println!(\"سلام\"); }"));
        assert!(!mostly_rtl(""));
    }
    #[test]
    fn write_read_roundtrip_preserves_encoding() {
        let p = std::env::temp_dir().join(format!("lbfpad-test-{}.txt", std::process::id()));
        let enc = TextEncoding::from_label("utf-16le", true).unwrap();
        write_file(&p, "line1\r\nسطر۲\r\n", enc).unwrap();
        let (text, e, eol, _) = read_file(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        assert_eq!((text.as_str(), e, eol), ("line1\r\nسطر۲\r\n", enc, Eol::CrLf));
    }
    #[test]
    fn unrepresentable_is_reported() {
        let p = std::env::temp_dir().join(format!("lbfpad-test2-{}.txt", std::process::id()));
        let r = write_file(&p, "سلام", TextEncoding::from_label("windows-1252", false).unwrap());
        assert!(matches!(r, Err(SaveError::Unrepresentable)));
        assert!(!p.exists());
    }
}
