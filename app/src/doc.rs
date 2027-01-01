// SPDX-License-Identifier: MIT
//! Documents (one Scintilla document per tab), file I/O and session restore.

use crate::languages::{self, Lang};
use lbf_core::settings as cfg;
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
    /// The file with the unsaved text, as far as it is kept.
    pub kept: Option<Draft>,
    /// The text as it was when another tab was opened, until it is kept.
    pub held: Option<String>,
}

pub struct Draft {
    pub file: PathBuf,
    pub hash: u64,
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

fn write_flushed(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    std::io::Write::write_all(&mut f, bytes)?;
    f.sync_all()
}

/// Encodes and writes atomically (temp file + rename).
pub fn write_file(path: &Path, text: &str, enc: TextEncoding) -> Result<(), SaveError> {
    let bytes = encoding::encode(text, enc).ok_or(SaveError::Unrepresentable)?;
    let tmp = path.with_extension(format!("{}.lbfpad-tmp", path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()));
    // On the drive before it replaces the old file: a power cut leaves one or the other, never an empty one.
    write_flushed(&tmp, &bytes).and_then(|()| std::fs::rename(&tmp, path)).map_err(|e| {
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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionTab {
    pub path: Option<String>,
    /// Unsaved content kept in the data folder (UTF-8).
    pub backup: Option<String>,
    pub encoding: String,
    pub bom: bool,
    pub rtl: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub tabs: Vec<SessionTab>,
    pub active: usize,
}

pub fn hash(text: &str) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    h.write(text.as_bytes());
    h.finish()
}

/// Keeps unsaved text in `dir`, in the same file as before; nothing is written when it is there already.
pub fn keep_draft(dir: &Path, text: &str, kept: &mut Option<Draft>) -> std::io::Result<()> {
    let hash = hash(text);
    match kept {
        Some(k) if k.hash == hash && k.file.exists() => {}
        Some(k) => {
            std::fs::create_dir_all(dir)?;
            let tmp = k.file.with_extension("tmp");
            write_flushed(&tmp, text.as_bytes())?;
            std::fs::rename(&tmp, &k.file)?;
            k.hash = hash;
        }
        None => *kept = Some(Draft { file: write_draft(dir, text)?, hash }),
    }
    Ok(())
}

/// Keeps unsaved text in a new file of `dir`.
fn write_draft(dir: &Path, text: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let number = |e: std::io::Result<std::fs::DirEntry>| e.ok()?.path().file_stem()?.to_str()?.parse::<u64>().ok();
    let next = std::fs::read_dir(dir)?.filter_map(number).max().map_or(0, |n| n + 1);
    let f = dir.join(format!("{next}.txt"));
    write_flushed(&f, text.as_bytes())?;
    Ok(f)
}

/// Reads a draft. The folder of a portable copy may be somewhere else by now.
pub fn read_draft(dir: &Path, backup: &str) -> std::io::Result<String> {
    std::fs::read_to_string(backup).or_else(|e| match Path::new(backup).file_name() {
        Some(n) if e.kind() == std::io::ErrorKind::NotFound => std::fs::read_to_string(dir.join(n)),
        _ => Err(e),
    })
}

/// Saves the session to `file`, and only then removes the drafts in `dir` that it does not need. Returns tabs of the last
/// session that were not known before: they have to be part of every session from now on.
pub fn store_session(file: &Path, dir: &Path, mut s: Session) -> std::io::Result<Vec<SessionTab>> {
    let mut found = Vec::new();
    if let Err(e) = cfg::save(file, &s) {
        if e.raw_os_error().is_some() {
            return Err(e);
        }
        // Another program held the file when we started, so its tabs were not shown: they come back next time.
        let old: Session = cfg::load(file);
        s.active += old.tabs.len();
        s.tabs.splice(0..0, old.tabs.iter().cloned());
        cfg::save(file, &s)?;
        found = old.tabs;
    }
    let needed: Vec<_> = s.tabs.iter().filter_map(|t| Path::new(t.backup.as_ref()?).file_name()).collect();
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if !needed.contains(&f.file_name().as_os_str()) {
            let _ = std::fs::remove_file(f.path());
        }
    }
    Ok(found)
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
    #[test]
    fn drafts_are_only_removed_when_the_new_session_is_safe() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("lbfpad-session-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (file, dir) = (d.join("session.toml"), d.join("session"));
        let tab = |f: &Path| SessionTab { backup: Some(f.display().to_string()), ..Default::default() };
        let drafts = || {
            let mut v: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
            v.sort();
            v
        };
        let first = write_draft(&dir, "first").unwrap();
        store_session(&file, &dir, Session { tabs: vec![tab(&first)], active: 0 }).unwrap();
        // The next session: the old draft goes when the new one is saved.
        let second = write_draft(&dir, "second").unwrap();
        assert_eq!(drafts(), ["first", "second"]);
        store_session(&file, &dir, Session { tabs: vec![tab(&second)], active: 0 }).unwrap();
        assert_eq!(drafts(), ["second"]);
        // Another program holds the session while Pad starts.
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        assert!(cfg::load::<Session>(&file).tabs.is_empty());
        let third = write_draft(&dir, "third").unwrap();
        assert!(store_session(&file, &dir, Session { tabs: vec![tab(&third)], active: 0 }).is_err());
        assert_eq!(drafts(), ["second", "third"]);
        drop(lock);
        let found = store_session(&file, &dir, Session { tabs: vec![tab(&third)], active: 0 }).unwrap();
        assert_eq!(found, [tab(&second)]);
        let s: Session = cfg::load(&file);
        assert_eq!((s.tabs.len(), s.active, drafts().len()), (2, 1, 2));
        // A portable copy in another folder.
        assert_eq!(read_draft(&dir, r"Q:\old place\session\1.txt").unwrap(), "second");
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn a_draft_keeps_its_file_and_is_only_written_when_it_changed() {
        let dir = std::env::temp_dir().join(format!("lbfpad-draft-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut kept = None;
        keep_draft(&dir, "one", &mut kept).unwrap();
        let file = kept.as_ref().unwrap().file.clone();
        let time = || std::fs::metadata(&file).unwrap().modified().unwrap();
        let before = time();
        std::thread::sleep(std::time::Duration::from_millis(30));
        keep_draft(&dir, "one", &mut kept).unwrap();
        assert_eq!(time(), before);
        keep_draft(&dir, "دو", &mut kept).unwrap();
        assert_eq!((std::fs::read_to_string(&file).unwrap().as_str(), kept.as_ref().unwrap().file == file), ("دو", true));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // Removed by somebody else: written again.
        std::fs::remove_dir_all(&dir).unwrap();
        keep_draft(&dir, "دو", &mut kept).unwrap();
        assert!(file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
