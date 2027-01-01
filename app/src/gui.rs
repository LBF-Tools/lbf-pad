// SPDX-License-Identifier: MIT
//! The LBF Pad window: tab strip, editor, find bar, status line, session.

use crate::doc::{self, Doc, SaveError, Session, SessionTab};
use crate::languages::{self, PLAIN};
use crate::rich::{self, Rich};
use crate::{TOOL, WINDOW_CLASS, style};
use lbf_core::{AppPaths, CommonSettings, ThemePref, settings as cfg};
use lbf_editor::{Editor, msg::*};
use lbf_i18n::{Arg, num, tr, tr_args};
use lbf_text::encoding::{Eol, TextEncoding};
use lbf_ui::dialogs::{self, Icon};
use lbf_ui::layout::Rect;
use lbf_ui::theme::TextColor;
use lbf_ui::window::{self, Placement, WindowSpec};
use lbf_ui::{Accel, Ctl, EditOpts, Flow, Handler, NMHDR, Win};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{COLORREF, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{EM_GETFIRSTVISIBLELINE, EM_GETLINECOUNT, EM_LINESCROLL, EM_SETSEL};
use windows::Win32::UI::WindowsAndMessaging::*;

const ID_EDITOR: u16 = 100;
const ID_MENU: u16 = 101;
const ID_NEW: u16 = 102;
const ID_STATUS: u16 = 103;
const ID_PREVIEW: u16 = 104;
const ID_OFFER_TEXT: u16 = 105;
const ID_OFFER_MAKE: u16 = 106;
const ID_OFFER_LATER: u16 = 107;
const ID_RICH: u16 = 108;
const ID_FIND_WHAT: u16 = 110;
const ID_FIND_WITH: u16 = 111;
const ID_FIND_NEXT: u16 = 112;
const ID_FIND_PREV: u16 = 113;
const ID_REPLACE: u16 = 114;
const ID_REPLACE_ALL: u16 = 115;
const ID_FIND_CASE: u16 = 116;
const ID_FIND_REGEX: u16 = 117;
const ID_FIND_CLOSE: u16 = 118;

const CMD_NEW: u16 = 200;
const CMD_OPEN: u16 = 201;
const CMD_SAVE: u16 = 202;
const CMD_SAVE_AS: u16 = 203;
const CMD_CLOSE: u16 = 204;
const CMD_FIND: u16 = 205;
const CMD_REPLACE: u16 = 206;
const CMD_GOTO: u16 = 207;
const CMD_FIND_NEXT: u16 = 208;
const CMD_FIND_PREV: u16 = 209;
const CMD_NEXT_TAB: u16 = 210;
const CMD_PREV_TAB: u16 = 211;
const CMD_WRAP: u16 = 212;
const CMD_RTL: u16 = 213;
const CMD_PREVIEW: u16 = 214;
const CMD_PRINT: u16 = 215;
const CMD_DEFAULT_APP: u16 = 216;
const CMD_UNREGISTER: u16 = 217;

/// Default-app registration (plan §9.3): one ProgID for the text types LBF Pad offers to open.
const PROGID: &str = "LBF.Pad.Text";
const REG_NAME: &str = "LBF Pad";
const TEXT_TYPES: &[&str] = &[
    ".txt",
    ".text",
    ".log",
    ".md",
    ".markdown",
    ".ini",
    ".cfg",
    ".conf",
    ".json",
    ".jsonc",
    ".xml",
    ".csv",
    ".tsv",
    ".yaml",
    ".yml",
    ".toml",
    ".srt",
    ".nfo",
    ".bat",
    ".cmd",
    ".ps1",
    ".sh",
    ".py",
    ".js",
    ".ts",
    ".css",
    ".sql",
    ".rs",
    ".c",
    ".h",
    ".cpp",
    ".cs",
    ".java",
    ".go",
];

/// Runs `f` with LBF Pad's registration description (this exe, localized names).
fn with_registration<R>(f: impl FnOnce(&lbf_shell::defaults::App) -> R) -> Option<R> {
    let exe = std::env::current_exe().ok()?;
    let (description, type_name) = (tr("app-description"), tr("file-type-text"));
    Some(f(&lbf_shell::defaults::App {
        name: REG_NAME,
        key: r"LBF Tools\LBF Pad",
        description: &description,
        exe: &exe,
        progid: PROGID,
        type_name: &type_name,
        extensions: TEXT_TYPES,
    }))
}

fn is_registered() -> bool {
    with_registration(|a| lbf_shell::defaults::is_registered(lbf_shell::defaults::SOFTWARE, a)).unwrap_or(false)
}
const CMD_EOL_BASE: u16 = 220; // +0 CRLF, +1 LF, +2 CR
const CMD_ENC_BASE: u16 = 230; // save-with encodings
const CMD_REOPEN_BASE: u16 = 250;
const CMD_LANG_SYS: u16 = 280;
const CMD_LANG_EN: u16 = 281;
const CMD_LANG_FA: u16 = 282;
const CMD_THEME_SYS: u16 = 290;
const CMD_THEME_LIGHT: u16 = 291;
const CMD_THEME_DARK: u16 = 292;
const CMD_ABOUT: u16 = 298;
const CMD_EXIT: u16 = 299;

const MSG_NAV: u32 = lbf_ui::WM_TOOL + 1;
const MSG_PICS: u32 = lbf_ui::WM_TOOL + 2;
const MSG_RICH_MENU: u32 = lbf_ui::WM_TOOL + 3;
const MSG_GUESS_RTL: u32 = lbf_ui::WM_TOOL + 4;
/// A new document turns right-to-left by itself while it is at most this long (bytes).
const GUESS_RTL_BYTES: isize = 64;
const TIMER_PREVIEW: usize = 1;
const TIMER_KEEP: usize = 2;
/// Unsaved text is kept this soon after a change, longer texts less often (this long for every megabyte).
const KEEP_MS: u32 = 5000;
/// Longer texts are only kept when the window is closed or Windows ends.
const KEEP_BYTES: isize = 16 << 20;
/// Pictures larger than this are not shown in the preview.
const MAX_PICTURE: u64 = 20 * 1024 * 1024;

const SAVE_ENCODINGS: &[(&str, bool, &str)] =
    &[("utf-8", false, "UTF-8"), ("utf-8", true, "UTF-8 BOM"), ("utf-16le", true, "UTF-16 LE"), ("windows-1256", false, "windows-1256")];
const REOPEN_ENCODINGS: &[&str] = &["UTF-8", "windows-1256", "windows-1252", "windows-1251", "Shift_JIS", "GBK", "Big5", "EUC-KR"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FindMode {
    Find,
    Replace,
    GoTo,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct WindowPos {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    maximized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    wrap: bool,
    font: String,
    font_size: usize,
    window: Option<WindowPos>,
    /// Markdown preview beside the text (Markdown documents only).
    preview: bool,
    /// The one-time "use LBF Pad for text files?" bar was answered.
    default_offered: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { wrap: false, font: "Consolas".into(), font_size: 11, window: None, preview: true, default_offered: false }
    }
}

/// Printing from the command line (then LBF Pad exits).
#[derive(Debug, Clone, Default)]
pub struct PrintJob {
    /// None: the default printer.
    pub printer: Option<String>,
    /// Print into this file (e.g. with "Microsoft Print to PDF").
    pub output: Option<PathBuf>,
}

struct FindBar {
    what: Ctl,
    with: Ctl,
    next: Ctl,
    prev: Ctl,
    replace: Ctl,
    replace_all: Ctl,
    case: Ctl,
    regex: Ctl,
    close: Ctl,
}

struct App {
    paths: AppPaths,
    common: CommonSettings,
    settings: Settings,
    ed: Option<Editor>,
    docs: Vec<Doc>,
    active: usize,
    next_untitled: u32,
    menu_btn: Option<Ctl>,
    new_btn: Option<Ctl>,
    status: Option<Ctl>,
    find: Option<FindBar>,
    find_mode: Option<FindMode>,
    tabs: Vec<(Rect, Rect)>,
    strip: Rect,
    initial: Vec<String>,
    no_session: bool,
    preview: Option<Ctl>,
    print_job: Option<PrintJob>,
    /// Prepared pictures of the preview: file path → RTF (None: not a picture).
    pics: HashMap<String, Option<String>>,
    pics_loading: HashSet<String>,
    /// The default-app offer bar: text, "Make default…", "Not now" (None once answered).
    offer: Option<(Ctl, Ctl, Ctl)>,
    /// Tabs of the last session whose unsaved text could not be read: kept for the next one.
    unread: Vec<SessionTab>,
    /// The last session is back: from now on this one is kept.
    ready: bool,
    /// Something may have changed since the session was kept.
    keep_pending: bool,
    /// The session as it was saved last.
    stored: Option<Session>,
}

pub fn run(paths: AppPaths, common: CommonSettings, files: Vec<String>, no_session: bool, print_job: Option<PrintJob>) {
    let printing = print_job.is_some();
    let settings: Settings = cfg::load(&paths.settings_file());
    let saved = settings.window;
    let app = App {
        paths,
        common,
        settings,
        ed: None,
        docs: vec![],
        active: 0,
        next_untitled: 1,
        menu_btn: None,
        new_btn: None,
        status: None,
        find: None,
        find_mode: None,
        tabs: vec![],
        strip: Rect::default(),
        initial: files,
        no_session,
        preview: None,
        print_job,
        pics: HashMap::new(),
        pics_loading: HashSet::new(),
        offer: None,
        unread: vec![],
        ready: false,
        keep_pending: false,
        stored: None,
    };
    let spec = WindowSpec {
        class: WINDOW_CLASS.into(),
        title: tr("app-title"),
        width: 980,
        height: 680,
        min_width: 420,
        min_height: 260,
        accept_files: true,
        main: true,
        popup: false,
    };
    let Ok(w) = window::create(spec, Box::new(app)) else { return };
    if let Some(p) = saved {
        w.restore_placement(Placement { x: p.x, y: p.y, w: p.w, h: p.h, maximized: p.maximized });
    }
    if !printing {
        window::show(w);
    }
    let a = |ctrl, shift, alt, key: u16, cmd| Accel { ctrl, shift, alt, key, cmd };
    lbf_ui::app::set_accelerators(
        w.hwnd,
        &[
            a(true, false, false, b'N' as u16, CMD_NEW),
            a(true, false, false, b'O' as u16, CMD_OPEN),
            a(true, false, false, b'S' as u16, CMD_SAVE),
            a(true, true, false, b'S' as u16, CMD_SAVE_AS),
            a(true, false, false, b'W' as u16, CMD_CLOSE),
            a(true, false, false, b'F' as u16, CMD_FIND),
            a(true, false, false, b'H' as u16, CMD_REPLACE),
            a(true, false, false, b'G' as u16, CMD_GOTO),
            a(false, false, false, 0x72, CMD_FIND_NEXT),
            a(false, true, false, 0x72, CMD_FIND_PREV),
            a(true, false, false, 0x09, CMD_NEXT_TAB),
            a(true, true, false, 0x09, CMD_PREV_TAB),
            a(false, false, true, b'Z' as u16, CMD_WRAP),
            a(true, true, false, b'M' as u16, CMD_PREVIEW),
            a(true, false, false, b'P' as u16, CMD_PRINT),
        ],
    );
    lbf_ui::run();
}

/// '\n' line ends → the document's.
fn with_eol(text: &str, eol: Eol) -> String {
    match eol {
        Eol::CrLf => text.replace('\n', "\r\n"),
        Eol::Lf => text.to_string(),
        Eol::Cr => text.replace('\n', "\r"),
    }
}

fn colorref(bgr: u32) -> COLORREF {
    COLORREF(bgr)
}

fn trace(what: &str) {
    use std::io::Write;
    use std::sync::OnceLock;
    static T0: OnceLock<std::time::Instant> = OnceLock::new();
    let t0 = *T0.get_or_init(std::time::Instant::now);
    if std::env::var_os("LBF_TRACE").is_some()
        && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("lbfpad-trace.txt"))
    {
        let _ = writeln!(f, "{:>8.2} ms  {what}", t0.elapsed().as_secs_f64() * 1000.0);
    }
}

impl App {
    fn ed(&self) -> Editor {
        self.ed.expect("editor created")
    }

    fn dark(&self) -> bool {
        lbf_ui::theme::is_dark()
    }

    fn doc_title(&self, i: usize) -> String {
        self.docs[i].title(&tr("untitled"))
    }

    fn print_active(&self, dc: HDC, output: Option<&Path>) -> Result<usize, String> {
        let title = self.doc_title(self.active);
        let label = |n: usize| tr_args("print-page", &[("n", Arg::Str(num(n)))]);
        // Paper is white: print with the light colours even when the editor is dark.
        let d = &self.docs[self.active];
        if self.dark() {
            match d.rich {
                Some(r) => {
                    let p = style::palette(false);
                    r.style(p.fg, p.bg, &self.settings.font, self.settings.font_size);
                }
                None => style::apply(self.ed(), d.lang, false, &self.settings.font, self.settings.font_size),
            }
        }
        let source = match d.rich {
            Some(r) => crate::print::Source::Rich(r),
            None => crate::print::Source::Code(self.ed()),
        };
        let r = crate::print::print(source, dc, &title, &label, output);
        if self.dark() {
            self.apply_doc_style();
        }
        r
    }

    /// `--print…`: every opened file to the printer, then exit.
    fn run_print_job(&mut self, w: Win, job: PrintJob) {
        let Some(dc) = crate::print::printer_dc(job.printer.as_deref()) else {
            eprintln!("lbfpad: printer not found");
            w.close();
            return;
        };
        let with_files: Vec<usize> = (0..self.docs.len()).filter(|i| self.docs[*i].path.is_some()).collect();
        for (k, i) in with_files.iter().enumerate() {
            self.switch_to(w, *i);
            // Several files into one output file would overwrite each other: number them.
            let out = job
                .output
                .as_ref()
                .map(|o| if k == 0 { o.clone() } else { o.with_extension(format!("{}.{}", k + 1, o.extension().and_then(|e| e.to_str()).unwrap_or("pdf"))) });
            match self.print_active(dc, out.as_deref()) {
                Ok(n) => eprintln!("lbfpad: printed {} ({n} pages)", self.doc_title(*i)),
                Err(e) => eprintln!("lbfpad: {e}"),
            }
        }
        // SAFETY: our printer DC.
        unsafe {
            let _ = DeleteDC(dc);
        }
        w.close();
    }

    // ---- Markdown preview -----------------------------------------------------------

    fn preview_visible(&self) -> bool {
        self.settings.preview && self.docs.get(self.active).is_some_and(|d| d.lang.name == "Markdown")
    }

    /// Renders the active Markdown document into the preview (pictures arrive later, from a worker).
    fn update_preview(&mut self, w: Win) {
        if !self.preview_visible() {
            if let Some(p) = &self.preview {
                p.show(false);
            }
            return;
        }
        if self.preview.is_none() {
            let c = lbf_richdoc::view::rich_edit(w, ID_PREVIEW, true);
            lbf_richdoc::view::allow_pictures(&c);
            self.preview = Some(c);
            let r = w.client_rect();
            self.do_layout(w, r);
        }
        let Some(view) = self.preview else { return };
        let base = self.docs[self.active].path.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        let doc = lbf_richdoc::markdown_doc(&self.active_text(), base.as_deref());
        let pal = lbf_ui::theme::palette();
        let rgb = |c: COLORREF| (c.0 as u8, (c.0 >> 8) as u8, (c.0 >> 16) as u8);
        // Local pictures only: a preview never contacts a web server.
        let wanted: Vec<String> = lbf_richdoc::image_sources(&doc)
            .into_iter()
            .filter(|s| !s.to_ascii_lowercase().starts_with("http") && !s.starts_with("data:"))
            .filter(|s| !self.pics.contains_key(s) && !self.pics_loading.contains(s))
            .collect();
        if !wanted.is_empty() {
            self.pics_loading.extend(wanted.iter().cloned());
            let (h, bg) = (w.handle(), rgb(pal.ctl_bg));
            let max_w = ((w.client_rect().w / 2) as u32 * 96 / w.dpi().max(96)).saturating_sub(40).clamp(160, 1200);
            std::thread::spawn(move || {
                let _com = lbf_win::com::ComGuard::mta();
                let done: Vec<(String, Option<String>)> = wanted
                    .into_iter()
                    .map(|p| {
                        let small = std::fs::metadata(&p).is_ok_and(|m| m.len() <= MAX_PICTURE);
                        let pic = if small { std::fs::read(&p).ok().and_then(|b| lbf_richdoc::picture_rtf(&b, bg, max_w)) } else { None };
                        (p, pic)
                    })
                    .collect();
                h.post(MSG_PICS, done);
            });
        }
        let colors = lbf_richdoc::Colors { text: rgb(pal.fg), muted: rgb(pal.muted), link: rgb(pal.accent) };
        let pics = &self.pics;
        let rtf = lbf_richdoc::to_rtf(&doc, &colors, self.settings.font_size as u32, &|s| pics.get(s).cloned().flatten());
        // SAFETY: messages to our own control.
        let first = unsafe { SendMessageW(view.0, EM_GETFIRSTVISIBLELINE, None, None).0 };
        lbf_richdoc::view::set_rtf(&view, &rtf);
        // SAFETY: as above.
        unsafe {
            SendMessageW(view.0, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(0)));
            if first > 0 {
                SendMessageW(view.0, EM_LINESCROLL, Some(WPARAM(0)), Some(LPARAM(first)));
            }
        }
    }

    /// Scrolls the preview to the same place (proportionally) as the editor.
    fn sync_preview_scroll(&self) {
        let Some(view) = self.preview.filter(|_| self.preview_visible()) else { return };
        let ed = self.ed();
        let (top, lines) = match self.rich() {
            Some(r) => r.scroll(),
            None => (ed.send(SCI_GETFIRSTVISIBLELINE, 0, 0), ed.send(SCI_GETLINECOUNT, 0, 0).max(1)),
        };
        // SAFETY: messages to our own control.
        unsafe {
            let total = SendMessageW(view.0, EM_GETLINECOUNT, None, None).0.max(1);
            let now = SendMessageW(view.0, EM_GETFIRSTVISIBLELINE, None, None).0;
            let want = top as i64 * total as i64 / lines as i64;
            SendMessageW(view.0, EM_LINESCROLL, Some(WPARAM(0)), Some(LPARAM((want - now as i64) as isize)));
        }
    }

    // ---- right-to-left documents ------------------------------------------------

    /// The active document's right-to-left editor, if it has one.
    fn rich(&self) -> Option<Rich> {
        self.docs.get(self.active).and_then(|d| d.rich)
    }

    /// The active document's text, with the document's line ends.
    fn active_text(&self) -> String {
        match self.rich() {
            Some(r) => with_eol(&r.text(), self.docs[self.active].eol),
            None => self.ed().text(),
        }
    }

    fn focus_editor(&self) {
        match self.rich() {
            Some(r) => r.0.focus(),
            None => Ctl(self.ed().0).focus(),
        }
    }

    /// Moves the active document into a right-to-left editor. Documents that are too long, or that RichEdit would
    /// not keep exactly, stay where they are.
    fn enter_rich(&mut self, w: Win) {
        let (i, ed) = (self.active, self.ed());
        self.docs[i].rtl = true;
        if self.docs[i].rich.is_some() {
            return;
        }
        let text = ed.text();
        let rich = if text.len() <= rich::MAX_CHARS { Rich::create(w, ID_RICH, MSG_RICH_MENU) } else { None };
        if let Some(r) = rich {
            // At its final size before the text comes in: RichEdit keeps scroll positions from a tiny first layout.
            let c = w.client_rect();
            r.0.set_rect(Rect::new(0, self.strip.h, c.w, (c.h - self.strip.h - w.s(26)).max(w.s(40))));
            let p = style::palette(self.dark());
            r.style(p.fg, p.bg, &self.settings.font, self.settings.font_size);
            if r.load(&text) {
                let at = |m: u32| rich::to_cp(&rich::normalize(&text[..(ed.send(m, 0, 0).max(0) as usize).min(text.len())]), usize::MAX);
                r.select(at(SCI_GETSELECTIONSTART), at(SCI_GETSELECTIONEND));
                self.docs[i].rich = Some(r);
                // From here on notifications of the scratch document are ignored.
                ed.set_text("");
                ed.send(SCI_EMPTYUNDOBUFFER, 0, 0);
            } else {
                r.0.destroy();
            }
        }
        self.apply_doc_style();
        self.refresh_chrome(w);
        self.update_preview(w);
    }

    /// Moves the active document back into the code editor.
    fn leave_rich(&mut self, w: Win) {
        let (i, ed) = (self.active, self.ed());
        self.docs[i].rtl = false;
        if let Some(r) = self.docs[i].rich {
            let text = r.text();
            let (from, to) = r.selection();
            let eol = self.docs[i].eol;
            let at = |cp: i32| with_eol(&text[..rich::to_byte(&text, cp)], eol).len();
            ed.set_text(&with_eol(&text, eol));
            ed.send(SCI_EMPTYUNDOBUFFER, 0, 0);
            if !self.docs[i].modified {
                ed.send(SCI_SETSAVEPOINT, 0, 0);
            }
            ed.send(SCI_SETSEL, at(from), at(to) as isize);
            self.docs[i].rich = None;
            r.0.destroy();
        }
        self.apply_doc_style();
        self.refresh_chrome(w);
    }

    /// Lets the code editor search the right-to-left document: its text and selection go into the scratch document.
    /// Returns the text, or None when the code editor holds the document itself.
    fn lend_text(&self) -> Option<(Rich, String)> {
        let r = self.rich()?;
        let text = r.text();
        let (from, to) = r.selection();
        let ed = self.ed();
        ed.set_text(&text);
        ed.send(SCI_SETSEL, rich::to_byte(&text, from), rich::to_byte(&text, to) as isize);
        Some((r, text))
    }

    /// After a command changed or moved something in the right-to-left editor. Its own notifications do not get
    /// through then: they are sent while the command is still being handled.
    fn rich_changed(&mut self, w: Win) {
        let Some(r) = self.rich() else { return };
        let d = &mut self.docs[self.active];
        if r.is_modified() && !d.modified {
            d.modified = true;
            self.refresh_chrome(w);
        }
        self.keep_soon(w);
        if self.preview_visible() {
            w.set_timer(TIMER_PREVIEW, 250);
        }
    }

    fn rich_menu(&mut self, w: Win) {
        self.keep_now();
        let Some(r) = self.rich() else { return };
        let labels = [tr("edit-undo"), tr("edit-cut"), tr("edit-copy"), tr("edit-paste"), tr("edit-delete"), tr("edit-select-all")];
        let mut items: Vec<lbf_ui::tray::MenuItem> = labels.iter().enumerate().map(|(i, s)| Some((i as u16 + 1, s.as_str()))).collect();
        items.insert(5, None);
        items.insert(1, None);
        match lbf_ui::tray::popup_menu(w.hwnd, &items) {
            Some(1) => r.undo(),
            Some(2) => r.cut(),
            Some(3) => r.copy(),
            Some(4) => r.paste(),
            Some(5) => r.delete(),
            Some(6) => r.select_all(),
            _ => {}
        }
        self.rich_changed(w);
        self.update_status();
        r.0.focus();
    }

    // ---- documents ------------------------------------------------------------

    fn save_view_state(&mut self) {
        let ed = self.ed();
        if self.rich().is_some() {
            return; // each right-to-left editor keeps its own
        }
        if let Some(d) = self.docs.get_mut(self.active) {
            d.first_line = ed.send(SCI_GETFIRSTVISIBLELINE, 0, 0);
            d.sel = (ed.send(SCI_GETSELECTIONSTART, 0, 0), ed.send(SCI_GETSELECTIONEND, 0, 0));
        }
    }

    fn apply_doc_style(&self) {
        let d = &self.docs[self.active];
        let ed = self.ed();
        // Dark scrollbars for the editor (DarkMode_Explorer), light ones otherwise.
        lbf_ui::theme::apply_control(ed.0, lbf_ui::theme::CtlKind::ListView);
        if let Some(r) = d.rich {
            lbf_ui::theme::apply_control(r.0.0, lbf_ui::theme::CtlKind::ListView);
            let p = style::palette(self.dark());
            r.style(p.fg, p.bg, &self.settings.font, self.settings.font_size);
            return;
        }
        style::set_rtl(ed, d.rtl);
        style::apply(ed, d.lang, self.dark(), &self.settings.font, self.settings.font_size);
        ed.send(SCI_SETWRAPMODE, if self.settings.wrap { SC_WRAP_WORD } else { SC_WRAP_NONE }, 0);
        ed.send(
            SCI_SETEOLMODE,
            match d.eol {
                Eol::CrLf => SC_EOL_CRLF,
                Eol::Lf => SC_EOL_LF,
                Eol::Cr => SC_EOL_CR,
            },
            0,
        );
    }

    fn switch_to(&mut self, w: Win, i: usize) {
        trace("switch_to start");
        if i >= self.docs.len() {
            return;
        }
        if i != self.active {
            self.save_view_state();
            self.hold_text();
        }
        self.active = i;
        let ed = self.ed();
        ed.send(SCI_SETDOCPOINTER, 0, self.docs[i].ptr);
        self.apply_doc_style();
        trace("style applied");
        let d = &self.docs[i];
        ed.send(SCI_SETSEL, d.sel.0 as usize, d.sel.1);
        ed.send(SCI_SETFIRSTVISIBLELINE, d.first_line as usize, 0);
        self.refresh_chrome(w);
        self.update_preview(w);
        self.focus_editor();
    }

    #[allow(clippy::too_many_arguments)] // all are the new document's own properties
    fn add_doc(
        &mut self,
        w: Win,
        text: &str,
        path: Option<PathBuf>,
        encoding: TextEncoding,
        eol: Eol,
        lang: &'static languages::Lang,
        modified: bool,
    ) -> usize {
        let ed = self.ed();
        let ptr = ed.send(SCI_CREATEDOCUMENT, 0, 0);
        let untitled = if path.is_none() {
            self.next_untitled += 1;
            self.next_untitled - 1
        } else {
            0
        };
        self.docs.push(Doc {
            path,
            ptr,
            encoding,
            eol,
            lang,
            untitled,
            modified,
            rtl: false,
            rtl_chosen: false,
            rich: None,
            first_line: 0,
            sel: (0, 0),
            kept: None,
            held: None,
        });
        let i = self.docs.len() - 1;
        self.switch_to(w, i);
        ed.set_text(text);
        ed.send(SCI_EMPTYUNDOBUFFER, 0, 0);
        if !modified {
            ed.send(SCI_SETSAVEPOINT, 0, 0);
        }
        self.docs[i].modified = modified;
        ed.send(SCI_SETSEL, 0, 0);
        if doc::mostly_rtl(text) {
            self.enter_rich(w);
        }
        self.refresh_chrome(w);
        i
    }

    fn new_doc(&mut self, w: Win) {
        self.add_doc(w, "", None, TextEncoding::default(), Eol::CrLf, &PLAIN, false);
    }

    fn is_blank_untitled(&self, i: usize) -> bool {
        let d = &self.docs[i];
        let empty = || d.rich.map_or_else(|| self.ed().send(SCI_GETLENGTH, 0, 0) == 0, |r| r.is_empty());
        d.path.is_none() && !d.modified && (i != self.active || empty())
    }

    fn open_path(&mut self, w: Win, p: &Path) {
        self.keep_now();
        if let Some(i) = self.docs.iter().position(|d| d.path.as_deref() == Some(p)) {
            self.switch_to(w, i);
            return;
        }
        match doc::read_file(p) {
            Ok((text, enc, eol, lang)) => {
                let reuse = self.docs.len() == 1 && self.is_blank_untitled(0);
                self.add_doc(w, &text, Some(p.to_path_buf()), enc, eol, lang, false);
                if reuse {
                    self.release_doc(0);
                    self.active -= 1;
                    self.refresh_chrome(w);
                }
            }
            Err(e) => dialogs::message(
                Some(w.hwnd),
                &tr_args("error-open", &[("path", Arg::from(p.display().to_string())), ("msg", Arg::from(e.to_string()))]),
                &tr("app-title"),
                Icon::Error,
            ),
        }
    }

    fn release_doc(&mut self, i: usize) {
        let d = self.docs.remove(i);
        if let Some(r) = d.rich {
            r.0.destroy();
        }
        self.ed().send(SCI_RELEASEDOCUMENT, 0, d.ptr);
    }

    /// Saves document `i`. Returns false if cancelled or failed.
    fn save(&mut self, w: Win, i: usize, force_dialog: bool) -> bool {
        if i != self.active {
            self.switch_to(w, i);
        }
        let path = match (&self.docs[i].path, force_dialog) {
            (Some(p), false) => p.clone(),
            _ => {
                let name = self.doc_title(i);
                let default = if self.docs[i].path.is_some() { name } else { format!("{name}.txt") };
                let (ft, fa) = (tr("filter-text"), tr("filter-all"));
                match dialogs::save_file(Some(w.hwnd), &tr("dialog-save"), &default, &[(&ft, "*.txt"), (&fa, "*.*")], "") {
                    Some(p) => p,
                    None => return false,
                }
            }
        };
        let text = self.active_text();
        let mut enc = self.docs[i].encoding;
        let result = match doc::write_file(&path, &text, enc) {
            Err(SaveError::Unrepresentable) => {
                let q = tr_args("cannot-encode", &[("name", Arg::from(self.doc_title(i))), ("enc", Arg::from(enc.label()))]);
                if !dialogs::ask_yes_no(Some(w.hwnd), &q, &tr("app-title")) {
                    return false;
                }
                enc = TextEncoding::default();
                doc::write_file(&path, &text, enc)
            }
            r => r,
        };
        match result {
            Ok(()) => {
                let d = &mut self.docs[i];
                let lang_changed = d.path.as_deref() != Some(&path);
                d.encoding = enc;
                d.path = Some(path.clone());
                d.modified = false;
                if lang_changed {
                    d.lang = languages::for_path(&path);
                    self.apply_doc_style();
                }
                self.ed().send(SCI_SETSAVEPOINT, 0, 0);
                if let Some(r) = self.rich() {
                    r.set_unmodified();
                }
                self.refresh_chrome(w);
                // The draft is older than the file now: it must not come back.
                self.keep_now();
                true
            }
            Err(e) => {
                let msg = match e {
                    SaveError::Io(e) => e.to_string(),
                    SaveError::Unrepresentable => enc.label(),
                };
                dialogs::message(
                    Some(w.hwnd),
                    &tr_args("error-save", &[("path", Arg::from(path.display().to_string())), ("msg", Arg::from(msg))]),
                    &tr("app-title"),
                    Icon::Error,
                );
                false
            }
        }
    }

    fn close_tab(&mut self, w: Win, i: usize) {
        if self.docs[i].modified {
            if i != self.active {
                self.switch_to(w, i);
            }
            self.keep_now();
            let q = tr_args("save-changes", &[("name", Arg::from(self.doc_title(i)))]);
            let t = lbf_win::wide(&q);
            let c = lbf_win::wide(&tr("app-title"));
            let mut style = MB_YESNOCANCEL | MB_ICONQUESTION;
            if lbf_i18n::is_rtl() {
                style |= MB_RTLREADING | MB_RIGHT;
            }
            // SAFETY: strings outlive the call.
            let r = unsafe { MessageBoxW(Some(w.hwnd), windows::core::PCWSTR(t.as_ptr()), windows::core::PCWSTR(c.as_ptr()), style) };
            if r == IDCANCEL || (r == IDYES && !self.save(w, i, false)) {
                return;
            }
        }
        if self.docs.len() == 1 {
            self.new_doc(w);
            self.release_doc(0);
            self.active = 0;
            self.switch_to(w, 0);
            self.keep_now();
            return;
        }
        let next = if i + 1 < self.docs.len() { i + 1 } else { i - 1 };
        self.switch_to(w, next);
        self.release_doc(i);
        if self.active > i {
            self.active -= 1;
        }
        self.refresh_chrome(w);
        self.keep_now();
    }

    // ---- session ---------------------------------------------------------------

    fn session_dir(&self) -> PathBuf {
        self.paths.data_dir.join("session")
    }

    /// Keeps the session in a moment. Windows gives no time for it when it restarts while a question is open, and none at all
    /// after a crash.
    fn keep_soon(&mut self, w: Win) {
        if self.ready && !self.no_session && !self.keep_pending {
            self.keep_pending = true;
            let len = self.ed().send(SCI_GETLENGTH, 0, 0).clamp(0, KEEP_BYTES) as u32;
            w.set_timer(TIMER_KEEP, KEEP_MS * (1 + (len >> 20)));
        }
    }

    fn keep_now(&mut self) {
        if std::mem::take(&mut self.keep_pending) {
            let _ = self.save_session(false); // closing tells when it is not possible
        }
    }

    /// The text of the active document, unless it is too long to be kept often.
    fn text_to_keep(&self) -> Option<String> {
        let d = self.docs.get(self.active)?;
        match d.rich {
            Some(r) => Some(with_eol(&r.text(), d.eol)),
            None => (self.ed().send(SCI_GETLENGTH, 0, 0) <= KEEP_BYTES).then(|| self.ed().text()),
        }
    }

    /// Before another document is shown: what has changed here is kept with the rest.
    fn hold_text(&mut self) {
        if self.keep_pending && self.docs.get(self.active).is_some_and(|d| d.modified || d.path.is_none()) {
            let text = self.text_to_keep();
            self.docs[self.active].held = text;
        }
    }

    /// Keeps the open documents, unsaved text included, for the next start. With `all`, every text is read again; the editor may
    /// show another document afterwards (`switch_to` when the window stays). Without, it is not touched, and the other
    /// documents are kept as they were when they were left.
    #[allow(clippy::needless_range_loop)] // each iteration switches the editor to docs[i]
    fn save_session(&mut self, all: bool) -> std::io::Result<()> {
        self.save_view_state();
        let dir = self.session_dir();
        let ed = self.ed();
        let mut s = Session { tabs: self.unread.clone(), active: 0 };
        let mut lost = None;
        for i in 0..self.docs.len() {
            let held = self.docs[i].held.take();
            if self.docs[i].modified || self.docs[i].path.is_none() {
                let text = match self.docs[i].rich {
                    Some(r) if all => Some(with_eol(&r.text(), self.docs[i].eol)),
                    None if all => {
                        ed.send(SCI_SETDOCPOINTER, 0, self.docs[i].ptr);
                        Some(ed.text())
                    }
                    _ if i == self.active => self.text_to_keep(),
                    _ => held,
                };
                let d = &mut self.docs[i];
                if let Some(t) = text {
                    if d.path.is_none() && t.is_empty() {
                        d.kept = None;
                    } else if let Err(e) = doc::keep_draft(&dir, &t, &mut d.kept) {
                        lost = Some(e);
                    }
                }
                if d.path.is_none() && d.kept.is_none() {
                    continue;
                }
            } else {
                self.docs[i].kept = None;
            }
            if i == self.active {
                s.active = s.tabs.len();
            }
            let d = &self.docs[i];
            s.tabs.push(SessionTab {
                path: d.path.as_ref().map(|p| p.display().to_string()),
                backup: d.kept.as_ref().map(|k| k.file.display().to_string()),
                encoding: d.encoding.encoding.name().to_string(),
                bom: d.encoding.bom,
                rtl: d.rtl,
            });
        }
        if let Some(e) = lost {
            return Err(e); // the last session and its drafts stay
        }
        if !all && self.stored.as_ref() == Some(&s) {
            return Ok(());
        }
        self.stored = None;
        let found = doc::store_session(&self.paths.data_dir.join("session.toml"), &dir, s.clone())?;
        if found.is_empty() {
            self.stored = Some(s);
        }
        self.unread.extend(found);
        Ok(())
    }

    fn save_window(&mut self, w: Win) {
        let p = w.placement();
        self.settings.window = Some(WindowPos { x: p.x, y: p.y, w: p.w, h: p.h, maximized: p.maximized });
        let _ = cfg::save(&self.paths.settings_file(), &self.settings);
    }

    fn restore_session(&mut self, w: Win) {
        let s: Session = cfg::load(&self.paths.data_dir.join("session.toml"));
        let mut shown = None;
        for (n, t) in s.tabs.iter().enumerate() {
            let enc = TextEncoding::from_label(&t.encoding, t.bom).unwrap_or_default();
            let path = t.path.as_ref().map(PathBuf::from);
            match t.backup.as_ref().map(|b| doc::read_draft(&self.session_dir(), b)) {
                Some(Ok(text)) => {
                    let lang = path.as_deref().map(languages::for_path).unwrap_or(&PLAIN);
                    let eol = lbf_text::encoding::detect_eol(&text);
                    let i = self.add_doc(w, &text, path.clone(), enc, eol, lang, true);
                    if let Some(n) = t.backup.as_ref().and_then(|b| Path::new(b).file_name()) {
                        self.docs[i].kept = Some(doc::Draft { file: self.session_dir().join(n), hash: doc::hash(&text) });
                    }
                    self.restore_direction(w, t.rtl);
                    if n <= s.active {
                        shown = Some(self.active);
                    }
                    continue;
                }
                Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {
                    // In use or damaged: the draft stays for the next start.
                    self.unread.push(t.clone());
                    continue;
                }
                _ => {}
            }
            if let Some(p) = path
                && p.exists()
            {
                self.open_path(w, &p);
                self.restore_direction(w, t.rtl);
                if n <= s.active {
                    shown = Some(self.active);
                }
            }
        }
        if let Some(i) = shown {
            self.switch_to(w, i);
        }
    }

    /// The direction the active document had last time, where it differs from the guess.
    fn restore_direction(&mut self, w: Win, rtl: bool) {
        if self.docs[self.active].rtl != rtl {
            if rtl {
                self.enter_rich(w)
            } else {
                self.leave_rich(w)
            }
            self.docs[self.active].rtl_chosen = true;
        }
    }

    // ---- chrome: title, tabs, status ------------------------------------------------

    fn refresh_chrome(&mut self, w: Win) {
        if self.docs.is_empty() {
            return;
        }
        let d = &self.docs[self.active];
        let star = if d.modified { "● " } else { "" };
        w.set_title(&format!("{star}{} — {}", lbf_i18n::ltr(&self.doc_title(self.active)), TOOL.name));
        self.update_status();
        let r = w.client_rect();
        self.do_layout(w, r);
        // SAFETY: repaint the tab strip.
        unsafe {
            let rc = RECT { left: self.strip.x, top: self.strip.y, right: self.strip.right(), bottom: self.strip.bottom() };
            let _ = InvalidateRect(Some(w.hwnd), Some(&rc), true);
        }
        self.keep_soon(w);
    }

    fn update_status(&self) {
        let (Some(st), Some(ed)) = (&self.status, self.ed) else { return };
        let Some(d) = self.docs.get(self.active) else { return };
        let (line, col, zoom) = match d.rich {
            Some(r) => {
                let (line, col) = r.line_column();
                (line as isize, col as isize, r.zoom_percent() as isize)
            }
            None => {
                let pos = ed.send(SCI_GETCURRENTPOS, 0, 0);
                let line = ed.send(SCI_LINEFROMPOSITION, pos as usize, 0) + 1;
                (line, ed.send(SCI_GETCOLUMN, pos as usize, 0) + 1, (100 + ed.send(SCI_GETZOOM, 0, 0) * 10).max(10))
            }
        };
        st.set_text(&tr_args(
            "status",
            &[
                ("line", Arg::Str(num(line))),
                ("col", Arg::Str(num(col))),
                ("enc", Arg::from(d.encoding.label())),
                ("eol", Arg::from(d.eol.label())),
                ("lang", Arg::from(d.lang.name)),
                ("zoom", Arg::Str(num(zoom))),
            ],
        ));
    }

    fn tab_font_width(&self, w: Win, text: &str) -> i32 {
        let t: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: DC acquired and released; font selected and restored.
        unsafe {
            let dc = GetDC(Some(w.hwnd));
            let old = SelectObject(dc, HGDIOBJ(lbf_ui::font::get(w.dpi(), lbf_ui::font::FontKind::Normal).0));
            let mut sz = windows::Win32::Foundation::SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &t, &mut sz);
            SelectObject(dc, old);
            ReleaseDC(Some(w.hwnd), dc);
            sz.cx
        }
    }

    fn paint_tabs(&self, w: Win, dc: HDC) {
        let pal = lbf_ui::theme::palette();
        let ed_pal = style::palette(self.dark());
        // SAFETY: GDI drawing on the paint DC; objects created here are deleted here.
        unsafe {
            let old_font = SelectObject(dc, HGDIOBJ(lbf_ui::font::get(w.dpi(), lbf_ui::font::FontKind::Normal).0));
            SetBkMode(dc, TRANSPARENT);
            for (i, (tab, close)) in self.tabs.iter().enumerate() {
                let active = i == self.active;
                if active {
                    let b = CreateSolidBrush(colorref(ed_pal.bg));
                    let rc = RECT { left: tab.x, top: tab.y, right: tab.right(), bottom: tab.bottom() };
                    FillRect(dc, &rc, b);
                    let _ = DeleteObject(HGDIOBJ(b.0));
                    let a = CreateSolidBrush(pal.accent);
                    let bar = RECT { left: tab.x, top: tab.y, right: tab.right(), bottom: tab.y + w.s(2) };
                    FillRect(dc, &bar, a);
                    let _ = DeleteObject(HGDIOBJ(a.0));
                }
                SetTextColor(dc, if active { pal.fg } else { pal.muted });
                let mut text: Vec<u16> = self.doc_title(i).encode_utf16().collect();
                let mut rc = RECT { left: tab.x + w.s(10), top: tab.y, right: close.x - w.s(4), bottom: tab.bottom() };
                DrawTextW(dc, &mut text, &mut rc, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
                let mut glyph: Vec<u16> = if self.docs[i].modified { "●" } else { "×" }.encode_utf16().collect();
                let mut rc2 = RECT { left: close.x, top: close.y, right: close.right(), bottom: close.bottom() };
                DrawTextW(dc, &mut glyph, &mut rc2, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX);
            }
            SelectObject(dc, old_font);
        }
    }

    fn tab_at(&self, x: i32, y: i32) -> Option<(usize, bool)> {
        self.tabs.iter().enumerate().find_map(|(i, (t, c))| {
            let inside = |r: &Rect| x >= r.x && x < r.right() && y >= r.y && y < r.bottom();
            inside(t).then(|| (i, inside(c)))
        })
    }

    fn do_layout(&mut self, w: Win, client: Rect) {
        let (Some(ed), Some(menu), Some(new_btn), Some(status)) = (self.ed, self.menu_btn, self.new_btn, self.status) else { return };
        let strip_h = w.s(36);
        let pad = w.s(6);
        let btn = w.s(32);
        menu.set_rect(Rect::new(pad, (strip_h - btn) / 2, btn, btn));
        let x0 = pad + btn + pad;
        let avail = (client.w - x0 - btn - pad * 2).max(w.s(60));
        let close_w = w.s(22);
        let mut widths: Vec<i32> =
            (0..self.docs.len()).map(|i| (self.tab_font_width(w, &self.doc_title(i)) + w.s(20) + close_w).clamp(w.s(90), w.s(230))).collect();
        let total: i32 = widths.iter().sum();
        if total > avail && !widths.is_empty() {
            let each = (avail / widths.len() as i32).max(w.s(56));
            widths.iter_mut().for_each(|x| *x = each);
        }
        self.tabs.clear();
        let mut x = x0;
        for wd in widths {
            let tab = Rect::new(x, w.s(4), wd, strip_h - w.s(4));
            let close = Rect::new(x + wd - close_w - w.s(4), tab.y, close_w, tab.h);
            self.tabs.push((tab, close));
            x += wd + w.s(2);
        }
        new_btn.set_rect(Rect::new(x.min(client.w - btn - pad), (strip_h - btn) / 2, btn, btn));
        self.strip = Rect::new(0, 0, client.w, strip_h);
        let offer_h = if self.offer.is_some() { w.s(40) } else { 0 };
        if let Some((text, make, later)) = &self.offer {
            let mut fl = Flow::new(Rect::new(0, strip_h, client.w, offer_h), w.dpi(), 6, 6);
            let (mw, lw) = (make.preferred_width() + fl.s(24), later.preferred_width() + fl.s(24));
            let tw = (client.w - mw - lw - fl.s(40)).max(fl.s(80));
            let lh = fl.line_h();
            fl.place(text, tw, lh);
            fl.place_auto(make);
            fl.place_auto(later);
        }
        let strip_h = strip_h + offer_h;
        let status_h = w.s(26);
        let find_h = if self.find_mode.is_some() { w.s(40) } else { 0 };
        let ed_h = (client.h - strip_h - status_h - find_h).max(w.s(40));
        // The preview takes the right half (Markdown documents, when switched on).
        let pw = if self.preview_visible() && self.preview.is_some() { client.w / 2 } else { 0 };
        let area = Rect::new(0, strip_h, client.w - pw, ed_h);
        let shown = self.rich();
        for r in self.docs.iter().filter_map(|d| d.rich) {
            r.0.show(Some(r) == shown);
        }
        Ctl(ed.0).show(shown.is_none());
        shown.map_or(Ctl(ed.0), |r| r.0).set_rect(area);
        if let Some(p) = &self.preview {
            p.show(pw > 0);
            if pw > 0 {
                p.set_rect(Rect::new(client.w - pw + w.s(2), strip_h, pw - w.s(2), ed_h));
            }
        }
        if let Some(f) = &self.find {
            let visible = self.find_mode.is_some();
            for c in [f.what, f.with, f.next, f.prev, f.replace, f.replace_all, f.case, f.regex, f.close] {
                c.show(visible);
            }
            if let Some(mode) = self.find_mode {
                let mut fl = Flow::new(Rect::new(0, strip_h + ed_h, client.w, find_h), w.dpi(), 6, 6);
                let ew = fl.s(220);
                fl.place_edit(&f.what, ew);
                f.with.show(mode == FindMode::Replace);
                f.replace.show(mode == FindMode::Replace);
                f.replace_all.show(mode == FindMode::Replace);
                if mode == FindMode::Replace {
                    fl.place_edit(&f.with, ew);
                }
                if mode != FindMode::GoTo {
                    fl.place_auto(&f.prev);
                    fl.place_auto(&f.next);
                    if mode == FindMode::Replace {
                        fl.place_auto(&f.replace);
                        fl.place_auto(&f.replace_all);
                    }
                    let cw = f.case.preferred_width() + fl.s(8);
                    fl.place(&f.case, cw, fl.s(24));
                    let rw = f.regex.preferred_width() + fl.s(8);
                    fl.place(&f.regex, rw, fl.s(24));
                } else {
                    for c in [f.prev, f.next, f.case, f.regex] {
                        c.show(false);
                    }
                }
                let cw = fl.s(32);
                fl.x = fl.right - cw;
                fl.place(&f.close, cw, fl.line_h());
            }
        }
        status.set_rect(Rect::new(pad * 2, client.h - status_h, client.w - pad * 4, status_h));
    }

    // ---- find / replace / go to ------------------------------------------------------

    fn show_find(&mut self, w: Win, mode: FindMode) {
        self.find_mode = Some(mode);
        let Some(what) = self.find.as_ref().map(|f| f.what) else { return };
        what.set_cue(&tr(if mode == FindMode::GoTo { "goto-cue" } else { "find-cue" }));
        if mode != FindMode::GoTo {
            let sel = match self.rich() {
                Some(r) => {
                    let (text, (from, to)) = (r.text(), r.selection());
                    text[rich::to_byte(&text, from)..rich::to_byte(&text, to)].to_string()
                }
                None => self.ed().selected_text(),
            };
            if !sel.is_empty() && !sel.contains('\n') {
                what.set_text(&sel);
            }
        } else {
            what.set_text("");
        }
        let r = w.client_rect();
        self.do_layout(w, r);
        what.focus();
        // SAFETY: select-all in the edit (EM_SETSEL 0, -1).
        unsafe {
            SendMessageW(what.0, 0x00B1, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }

    fn hide_find(&mut self, w: Win) {
        self.find_mode = None;
        let r = w.client_rect();
        self.do_layout(w, r);
        self.focus_editor();
    }

    fn search_flags(&self) -> usize {
        let Some(f) = &self.find else { return 0 };
        let mut flags = 0;
        if f.case.checked() {
            flags |= SCFIND_MATCHCASE;
        }
        if f.regex.checked() {
            flags |= SCFIND_REGEXP | SCFIND_CXX11REGEX;
        }
        flags
    }

    fn search_range(&self, what: &[u8], start: isize, end: isize) -> Option<(isize, isize)> {
        let ed = self.ed();
        ed.send(SCI_SETTARGETRANGE, start as usize, end);
        let pos = ed.send(SCI_SEARCHINTARGET, what.len(), what.as_ptr() as isize);
        (pos >= 0).then(|| (ed.send(SCI_GETTARGETSTART, 0, 0), ed.send(SCI_GETTARGETEND, 0, 0)))
    }

    fn find_step(&mut self, forward: bool) -> bool {
        let Some(f) = &self.find else { return false };
        let what = f.what.text();
        if what.is_empty() {
            return false;
        }
        let ed = self.ed();
        let lent = self.lend_text();
        ed.send(SCI_SETSEARCHFLAGS, self.search_flags(), 0);
        let (s, e) = (ed.send(SCI_GETSELECTIONSTART, 0, 0), ed.send(SCI_GETSELECTIONEND, 0, 0));
        let len = ed.send(SCI_GETLENGTH, 0, 0);
        let bytes = what.as_bytes();
        let hit = if forward {
            self.search_range(bytes, e, len).or_else(|| self.search_range(bytes, 0, len))
        } else {
            self.search_range(bytes, s, 0).or_else(|| self.search_range(bytes, len, 0))
        };
        if lent.is_some() {
            ed.set_text("");
        }
        match hit {
            Some((a, b)) => {
                match lent {
                    Some((r, text)) => {
                        r.select(rich::to_cp(&text, a as usize), rich::to_cp(&text, b as usize));
                        r.show_caret();
                        self.update_status();
                    }
                    None => {
                        ed.send(SCI_SETSEL, a as usize, b);
                        ed.send(SCI_SCROLLCARET, 0, 0);
                    }
                }
                true
            }
            None => {
                if let Some(st) = &self.status {
                    st.set_text(&tr_args("not-found", &[("what", Arg::from(what))]));
                    st.set_color(Some(TextColor::Bad));
                }
                false
            }
        }
    }

    fn replace_one(&mut self, w: Win) {
        let Some(f) = &self.find else { return };
        let (what, with) = (f.what.text(), f.with.text());
        let ed = self.ed();
        let lent = self.lend_text();
        ed.send(SCI_SETSEARCHFLAGS, self.search_flags(), 0);
        let (s, e) = (ed.send(SCI_GETSELECTIONSTART, 0, 0), ed.send(SCI_GETSELECTIONEND, 0, 0));
        // Replace only if the selection is exactly a match.
        if s != e && self.search_range(what.as_bytes(), s, e) == Some((s, e)) {
            let regex = self.search_flags() & SCFIND_REGEXP != 0;
            let with_c = std::ffi::CString::new(with.clone()).unwrap_or_default();
            ed.send(if regex { 2195 } else { SCI_REPLACETARGET }, usize::MAX, with_c.as_ptr() as isize);
            let end = ed.send(SCI_GETTARGETEND, 0, 0);
            match &lent {
                Some((r, _)) => {
                    let new = ed.text();
                    r.replace_selection(new.get(s as usize..end as usize).unwrap_or_default());
                }
                None => {
                    ed.send(SCI_SETSEL, end as usize, end);
                }
            }
        }
        if lent.is_some() {
            ed.set_text("");
            self.rich_changed(w);
        }
        self.find_step(true);
    }

    fn replace_all(&mut self, w: Win) {
        let Some(f) = &self.find else { return };
        let (what, with) = (f.what.text(), f.with.text());
        if what.is_empty() {
            return;
        }
        let ed = self.ed();
        let lent = self.lend_text();
        ed.send(SCI_SETSEARCHFLAGS, self.search_flags(), 0);
        let regex = self.search_flags() & SCFIND_REGEXP != 0;
        let with_c = std::ffi::CString::new(with).unwrap_or_default();
        ed.send(2078, 0, 0); // SCI_BEGINUNDOACTION
        let mut start = 0isize;
        let mut count = 0usize;
        loop {
            let len = ed.send(SCI_GETLENGTH, 0, 0);
            let Some((a, b)) = self.search_range(what.as_bytes(), start, len) else { break };
            ed.send(if regex { 2195 } else { SCI_REPLACETARGET }, usize::MAX, with_c.as_ptr() as isize);
            count += 1;
            let end = ed.send(SCI_GETTARGETEND, 0, 0);
            start = if b == a { end + 1 } else { end };
            if count > 1_000_000 {
                break;
            }
        }
        ed.send(2079, 0, 0); // SCI_ENDUNDOACTION
        if let Some((r, _)) = lent {
            if count > 0 {
                let at = r.selection().0;
                r.replace_everything(&ed.text());
                r.select(at, at);
                r.show_caret();
            }
            ed.set_text("");
            ed.send(SCI_EMPTYUNDOBUFFER, 0, 0);
            self.rich_changed(w);
        }
        if let Some(st) = &self.status {
            st.set_text(&tr_args("replaced", &[("count", Arg::Str(num(count)))]));
            st.set_color(Some(TextColor::Ok));
        }
    }

    fn goto_line(&mut self, w: Win) {
        let Some(f) = &self.find else { return };
        let digits = lbf_text::digits::to_ascii(f.what.text().trim());
        if let Ok(n) = digits.parse::<usize>() {
            match self.rich() {
                Some(r) => r.go_to_line(n.min(i32::MAX as usize) as i32),
                None => {
                    let ed = self.ed();
                    ed.send(SCI_GOTOLINE, n.saturating_sub(1), 0);
                    ed.send(SCI_SCROLLCARET, 0, 0);
                }
            }
            self.hide_find(w);
        }
    }

    fn on_nav(&mut self, w: Win, vk: u32, mods: isize) {
        match (vk, self.find_mode) {
            (0x1B, _) => self.hide_find(w),
            (0x0D, Some(FindMode::GoTo)) => self.goto_line(w),
            (0x0D, _) => {
                self.find_step(mods & 2 == 0);
            }
            _ => {}
        }
    }

    // ---- commands ------------------------------------------------------------------

    fn menu(&mut self, w: Win) {
        let check = |b: bool, s: String| if b { format!("✓ {s}") } else { s };
        let d = &self.docs[self.active];
        let lang = self.common.language.clone().unwrap_or_default();
        let mut items: Vec<Option<(u16, String)>> = vec![
            Some((CMD_NEW, tr("cmd-new"))),
            Some((CMD_OPEN, tr("cmd-open"))),
            Some((CMD_SAVE, tr("cmd-save"))),
            Some((CMD_SAVE_AS, tr("cmd-save-as"))),
            Some((CMD_PRINT, tr("cmd-print"))),
            Some((CMD_CLOSE, tr("cmd-close"))),
            None,
            Some((CMD_FIND, tr("cmd-find"))),
            Some((CMD_REPLACE, tr("cmd-replace"))),
            Some((CMD_GOTO, tr("cmd-goto"))),
            None,
            Some((CMD_WRAP, check(self.settings.wrap, tr("cmd-wrap")))),
            Some((CMD_RTL, check(d.rtl, tr("cmd-rtl")))),
            Some((CMD_PREVIEW, check(self.settings.preview, tr("cmd-preview")))),
            None,
            Some((CMD_DEFAULT_APP, tr("cmd-default-app"))),
        ];
        if d.rich.is_some() {
            items.retain(|i| i.as_ref().is_none_or(|(id, _)| *id != CMD_WRAP)); // always wrapped
        }
        if is_registered() {
            items.push(Some((CMD_UNREGISTER, tr("cmd-unregister"))));
        }
        items.push(None);
        for (i, e) in [Eol::CrLf, Eol::Lf, Eol::Cr].iter().enumerate() {
            items.push(Some((CMD_EOL_BASE + i as u16, check(d.eol == *e, tr_args("cmd-eol", &[("eol", Arg::from(e.label()))])))));
        }
        items.push(None);
        for (i, (label, bom, display)) in SAVE_ENCODINGS.iter().enumerate() {
            let cur = d
                .encoding
                .encoding
                .name()
                .eq_ignore_ascii_case(&TextEncoding::from_label(label, *bom).map(|e| e.encoding.name().to_string()).unwrap_or_default())
                && d.encoding.bom == *bom;
            items.push(Some((CMD_ENC_BASE + i as u16, check(cur, tr_args("cmd-encoding", &[("enc", Arg::from(*display))])))));
        }
        if d.path.is_some() {
            for (i, e) in REOPEN_ENCODINGS.iter().enumerate() {
                items.push(Some((CMD_REOPEN_BASE + i as u16, tr_args("cmd-reopen", &[("enc", Arg::from(*e))]))));
            }
        }
        items.extend([
            None,
            Some((CMD_LANG_SYS, check(lang.is_empty(), tr("menu-lang-system")))),
            Some((CMD_LANG_EN, check(lang == "en", tr("menu-lang-en")))),
            Some((CMD_LANG_FA, check(lang == "fa", tr("menu-lang-fa")))),
            None,
            Some((CMD_THEME_SYS, check(self.common.theme == ThemePref::System, tr("menu-theme-system")))),
            Some((CMD_THEME_LIGHT, check(self.common.theme == ThemePref::Light, tr("menu-theme-light")))),
            Some((CMD_THEME_DARK, check(self.common.theme == ThemePref::Dark, tr("menu-theme-dark")))),
            None,
            Some((CMD_ABOUT, tr("about"))),
            Some((CMD_EXIT, tr("cmd-exit"))),
        ]);
        let refs: Vec<lbf_ui::tray::MenuItem> = items.iter().map(|i| i.as_ref().map(|(id, s)| (*id, s.as_str()))).collect();
        if let Some(c) = lbf_ui::tray::popup_menu(w.hwnd, &refs) {
            self.command(w, c);
        }
    }

    fn command(&mut self, w: Win, id: u16) {
        match id {
            CMD_NEW => self.new_doc(w),
            CMD_PRINT => {
                if let Some(dc) = crate::print::ask(w.hwnd) {
                    let r = self.print_active(dc, None);
                    // SAFETY: the DC came from the print dialog and is ours to delete.
                    unsafe {
                        let _ = DeleteDC(dc);
                    }
                    if let (Err(e), Some(st)) = (r, &self.status) {
                        st.set_text(&e);
                        st.set_color(Some(TextColor::Bad));
                    }
                }
            }
            CMD_PREVIEW => {
                self.settings.preview = !self.settings.preview;
                let _ = cfg::save(&self.paths.settings_file(), &self.settings);
                self.update_preview(w);
                let r = w.client_rect();
                self.do_layout(w, r);
            }
            CMD_OPEN => {
                let (ft, fa) = (tr("filter-text"), tr("filter-all"));
                for f in dialogs::open_files(Some(w.hwnd), &tr("dialog-open"), &[(&fa, "*.*"), (&ft, "*.txt;*.md;*.log;*.json;*.xml;*.ini")], true) {
                    self.open_path(w, &f);
                }
            }
            CMD_SAVE => {
                self.save(w, self.active, false);
            }
            CMD_SAVE_AS => {
                self.save(w, self.active, true);
            }
            CMD_CLOSE => self.close_tab(w, self.active),
            CMD_FIND => self.show_find(w, FindMode::Find),
            CMD_REPLACE => self.show_find(w, FindMode::Replace),
            CMD_GOTO => self.show_find(w, FindMode::GoTo),
            CMD_FIND_NEXT => {
                self.find_step(true);
            }
            CMD_FIND_PREV => {
                self.find_step(false);
            }
            CMD_NEXT_TAB => {
                let n = (self.active + 1) % self.docs.len();
                self.switch_to(w, n);
            }
            CMD_PREV_TAB => {
                let n = (self.active + self.docs.len() - 1) % self.docs.len();
                self.switch_to(w, n);
            }
            CMD_WRAP => {
                self.settings.wrap = !self.settings.wrap;
                self.ed().send(SCI_SETWRAPMODE, if self.settings.wrap { SC_WRAP_WORD } else { SC_WRAP_NONE }, 0);
            }
            CMD_RTL => {
                if self.docs[self.active].rtl {
                    self.leave_rich(w)
                } else {
                    self.enter_rich(w)
                }
                self.docs[self.active].rtl_chosen = true;
                self.focus_editor();
            }
            id if (CMD_EOL_BASE..CMD_EOL_BASE + 3).contains(&id) => {
                let (eol, mode) = [(Eol::CrLf, SC_EOL_CRLF), (Eol::Lf, SC_EOL_LF), (Eol::Cr, SC_EOL_CR)][(id - CMD_EOL_BASE) as usize];
                let d = &mut self.docs[self.active];
                // The right-to-left editor has one kind of line end; the document's is written when saving.
                d.modified |= d.rich.is_some() && d.eol != eol;
                d.eol = eol;
                let ed = self.ed();
                ed.send(SCI_SETEOLMODE, mode, 0);
                ed.send(SCI_CONVERTEOLS, mode, 0);
                self.refresh_chrome(w);
            }
            id if (CMD_ENC_BASE..CMD_ENC_BASE + SAVE_ENCODINGS.len() as u16).contains(&id) => {
                let (label, bom, _) = SAVE_ENCODINGS[(id - CMD_ENC_BASE) as usize];
                if let Some(e) = TextEncoding::from_label(label, bom) {
                    self.docs[self.active].encoding = e;
                    self.docs[self.active].modified = true;
                    self.refresh_chrome(w);
                }
            }
            id if (CMD_REOPEN_BASE..CMD_REOPEN_BASE + REOPEN_ENCODINGS.len() as u16).contains(&id) => {
                let label = REOPEN_ENCODINGS[(id - CMD_REOPEN_BASE) as usize];
                if let (Some(p), Some(enc)) = (self.docs[self.active].path.clone(), TextEncoding::from_label(label, false))
                    && let Ok(bytes) = std::fs::read(&p)
                {
                    let text = lbf_text::encoding::decode_with(&bytes, enc);
                    let ed = self.ed();
                    if let Some(r) = self.docs[self.active].rich.take() {
                        r.0.destroy();
                    }
                    ed.set_text(&text);
                    ed.send(SCI_EMPTYUNDOBUFFER, 0, 0);
                    ed.send(SCI_SETSAVEPOINT, 0, 0);
                    ed.send(SCI_SETSEL, 0, 0);
                    let d = &mut self.docs[self.active];
                    d.encoding = enc;
                    d.modified = false;
                    d.rtl = false;
                    if doc::mostly_rtl(&text) {
                        self.enter_rich(w);
                    }
                    self.apply_doc_style();
                    self.refresh_chrome(w);
                    self.focus_editor();
                }
            }
            CMD_LANG_SYS | CMD_LANG_EN | CMD_LANG_FA => {
                self.common.language = match id {
                    CMD_LANG_EN => Some("en".into()),
                    CMD_LANG_FA => Some("fa".into()),
                    _ => None,
                };
                let _ = cfg::save(&self.paths.common_file, &self.common);
                dialogs::message(Some(w.hwnd), &tr("restart-to-apply"), &tr("app-title"), Icon::Info);
            }
            CMD_THEME_SYS | CMD_THEME_LIGHT | CMD_THEME_DARK => {
                self.common.theme = match id {
                    CMD_THEME_LIGHT => ThemePref::Light,
                    CMD_THEME_DARK => ThemePref::Dark,
                    _ => ThemePref::System,
                };
                let _ = cfg::save(&self.paths.common_file, &self.common);
                lbf_ui::theme::init(self.common.theme);
                w.retheme();
                self.apply_doc_style();
                w.invalidate();
            }
            CMD_ABOUT => {
                let text = tr_args("about-text", &[("name", Arg::from(TOOL.name)), ("version", Arg::from(TOOL.version))]);
                dialogs::message(Some(w.hwnd), &text, &tr("about"), Icon::Info);
            }
            CMD_EXIT => w.close(),
            CMD_DEFAULT_APP => self.make_default(w),
            CMD_UNREGISTER => match with_registration(|a| lbf_shell::defaults::unregister(lbf_shell::defaults::SOFTWARE, a)) {
                Some(Ok(())) => dialogs::message(Some(w.hwnd), &tr("unregistered"), TOOL.name, Icon::Info),
                Some(Err(e)) => dialogs::message(Some(w.hwnd), &e.message(), TOOL.name, Icon::Error),
                None => {}
            },
            _ => {}
        }
    }
}

impl App {
    /// Registers LBF Pad with Windows (per user) and opens Settings → Default apps, where the user decides.
    fn make_default(&mut self, w: Win) {
        match with_registration(|a| lbf_shell::defaults::register(lbf_shell::defaults::SOFTWARE, a)) {
            Some(Ok(())) => {
                let _ = lbf_shell::defaults::open_settings(REG_NAME);
            }
            Some(Err(e)) => dialogs::message(Some(w.hwnd), &e.message(), TOOL.name, Icon::Error),
            None => {}
        }
        self.close_offer(w);
    }

    fn close_offer(&mut self, w: Win) {
        if let Some((a, b, c)) = self.offer.take() {
            for ctl in [a, b, c] {
                ctl.destroy();
            }
            self.settings.default_offered = true;
            let _ = cfg::save(&self.paths.settings_file(), &self.settings);
            self.do_layout(w, w.client_rect());
        }
    }

    /// First runs: offer to become the text editor, unless already chosen, portable, printing, or answered.
    fn maybe_offer(&mut self, w: Win) {
        let chosen = lbf_shell::defaults::current_choice(".txt").as_deref() == Some(PROGID);
        // LBF_PAD_OFFER=1 shows it regardless (screenshots of portable test builds); LBF_PAD_NO_OFFER=1 never.
        let forced = std::env::var_os("LBF_PAD_OFFER").is_some();
        if !forced && (self.settings.default_offered || self.paths.portable || chosen) || std::env::var_os("LBF_PAD_NO_OFFER").is_some() {
            return;
        }
        let text = Ctl::label(w, ID_OFFER_TEXT, &tr("offer-default"));
        self.offer = Some((text, Ctl::button(w, ID_OFFER_MAKE, &tr("offer-make")), Ctl::button(w, ID_OFFER_LATER, &tr("offer-later"))));
    }
}

impl Handler for App {
    fn on_create(&mut self, w: Win) {
        trace("on_create");
        let Some(ed) = Editor::create(w.hwnd, ID_EDITOR) else { return };
        trace("editor created");
        // Scintilla does not support mirrored windows; keep it left-to-right and use bidi instead.
        // SAFETY: style change on our child window.
        unsafe {
            let ex = GetWindowLongPtrW(ed.0, GWL_EXSTYLE);
            SetWindowLongPtrW(ed.0, GWL_EXSTYLE, ex & !(WS_EX_LAYOUTRTL.0 as isize));
        }
        ed.send(SCI_USEPOPUP, SC_POPUP_ALL, 0);
        ed.send(SCI_SETSCROLLWIDTHTRACKING, 1, 0);
        ed.send(SCI_SETMODEVENTMASK, 0, 0);
        self.ed = Some(ed);
        self.menu_btn = Some(Ctl::button(w, ID_MENU, "☰"));
        self.new_btn = Some(Ctl::button(w, ID_NEW, "+"));
        let status = Ctl::label(w, ID_STATUS, "");
        status.set_color(Some(TextColor::Muted));
        self.status = Some(status);
        let find = FindBar {
            what: Ctl::edit(w, ID_FIND_WHAT, "", EditOpts::default()),
            with: Ctl::edit(w, ID_FIND_WITH, "", EditOpts::default()),
            next: Ctl::button(w, ID_FIND_NEXT, &tr("find-next")),
            prev: Ctl::button(w, ID_FIND_PREV, &tr("find-prev")),
            replace: Ctl::button(w, ID_REPLACE, &tr("replace")),
            replace_all: Ctl::button(w, ID_REPLACE_ALL, &tr("replace-all")),
            case: Ctl::checkbox(w, ID_FIND_CASE, &tr("match-case"), false),
            regex: Ctl::checkbox(w, ID_FIND_REGEX, &tr("regex"), false),
            close: Ctl::button(w, ID_FIND_CLOSE, "×"),
        };
        find.with.set_cue(&tr("replace-cue"));
        lbf_ui::controls::forward_nav_keys(find.what, MSG_NAV);
        lbf_ui::controls::forward_nav_keys(find.with, MSG_NAV);
        self.find = Some(find);
        // The editor starts with its own document; take a reference so tabs own their documents uniformly.
        let ptr = ed.send(SCI_GETDOCPOINTER, 0, 0);
        ed.send(SCI_ADDREFDOCUMENT, 0, ptr);
        self.docs.push(Doc {
            path: None,
            ptr,
            encoding: TextEncoding::default(),
            eol: Eol::CrLf,
            lang: &PLAIN,
            untitled: 1,
            modified: false,
            rtl: false,
            rtl_chosen: false,
            rich: None,
            first_line: 0,
            sel: (0, 0),
            kept: None,
            held: None,
        });
        self.next_untitled = 2;
        self.switch_to(w, 0);
        if !self.no_session {
            self.restore_session(w);
            // Drop the initial blank tab if the session brought documents back.
            if self.docs.len() > 1 && self.is_blank_untitled(0) {
                let keep = self.active.saturating_sub(1);
                self.release_doc(0);
                self.active = usize::MAX;
                self.switch_to(w, keep);
            }
        }
        trace("before files");
        for f in std::mem::take(&mut self.initial) {
            self.open_path(w, Path::new(&f));
            trace("file opened");
        }
        if self.print_job.is_none() {
            self.maybe_offer(w);
            // Moved or updated since it registered: keep Windows pointing at this copy.
            with_registration(|a| lbf_shell::defaults::follow_exe(lbf_shell::defaults::SOFTWARE, a));
        }
        self.ready = true;
        self.refresh_chrome(w);
        if let Some(job) = self.print_job.take() {
            self.run_print_job(w, job);
        }
        trace("on_create done");
    }

    fn layout(&mut self, w: Win, client: Rect) {
        self.do_layout(w, client);
    }

    fn on_command(&mut self, w: Win, id: u16, code: u16) {
        // Not for notifications of text boxes: a button, a menu or a key. Questions and menus hold up the timer.
        let command = code <= 1;
        if command {
            self.keep_now();
        }
        match id {
            ID_MENU => self.menu(w),
            ID_OFFER_MAKE => self.make_default(w),
            ID_OFFER_LATER => self.close_offer(w),
            ID_NEW => self.new_doc(w),
            ID_FIND_NEXT => {
                self.find_step(true);
            }
            ID_FIND_PREV => {
                self.find_step(false);
            }
            ID_REPLACE => self.replace_one(w),
            ID_REPLACE_ALL => self.replace_all(w),
            ID_FIND_CLOSE => self.hide_find(w),
            ID_FIND_WHAT if code == 0x0300 && self.find_mode != Some(FindMode::GoTo) => {
                if let Some(st) = &self.status {
                    st.set_color(Some(TextColor::Muted));
                }
            }
            ID_RICH if code == 0x0300 => {
                // EN_CHANGE: typed, pasted, undone…
                if let Some(d) = self.docs.get_mut(self.active).filter(|d| d.rich.is_some()) {
                    let first = !d.modified;
                    d.modified = true;
                    if first {
                        self.refresh_chrome(w);
                    }
                    self.keep_soon(w);
                    if self.preview_visible() {
                        w.set_timer(TIMER_PREVIEW, 250);
                    }
                }
            }
            ID_RICH if code == 0x0602 => self.sync_preview_scroll(), // EN_VSCROLL
            id if id >= CMD_NEW => self.command(w, id),
            _ => {}
        }
        if command && self.ed.is_some() {
            self.keep_soon(w);
        }
    }

    fn on_notify(&mut self, w: Win, nm: &NMHDR, lparam: LPARAM) -> Option<LRESULT> {
        if nm.idFrom == ID_PREVIEW as usize && nm.code == windows::Win32::UI::Controls::RichEdit::EN_LINK {
            // SAFETY: EN_LINK carries ENLINK.
            let l = unsafe { &*(lparam.0 as *const windows::Win32::UI::Controls::RichEdit::ENLINK) };
            if l.msg == WM_LBUTTONUP
                && let Some(p) = &self.preview
                && let Some(url) = lbf_richdoc::view::link_url(p.0, l.chrg.cpMin, l.chrg.cpMax)
                && ["http://", "https://", "mailto:"].iter().any(|s| url.to_ascii_lowercase().starts_with(s))
            {
                let _ = lbf_win::process::open_with_shell(&url);
            }
            return Some(LRESULT(0));
        }
        if nm.idFrom == ID_RICH as usize && nm.code == windows::Win32::UI::Controls::RichEdit::EN_SELCHANGE {
            self.update_status();
            return Some(LRESULT(0));
        }
        if nm.idFrom != ID_EDITOR as usize {
            return None;
        }
        if self.rich().is_some() {
            return Some(LRESULT(0)); // only its scratch document
        }
        match nm.code {
            SCN_SAVEPOINTLEFT | SCN_SAVEPOINTREACHED => {
                if let Some(d) = self.docs.get_mut(self.active) {
                    d.modified = nm.code == SCN_SAVEPOINTLEFT;
                }
                self.refresh_chrome(w);
            }
            SCN_UPDATEUI => {
                self.update_status();
                // SAFETY: SCN_* notifications carry SCNotification; `updated` says what changed (4 = vertical scroll).
                let updated = unsafe { (*(lparam.0 as *const lbf_editor::msg::SCNotification)).updated };
                if updated & 4 != 0 {
                    self.sync_preview_scroll();
                }
                // 1 = the text changed (modification events are off for speed; this one is free).
                if updated & 1 != 0 {
                    self.keep_soon(w);
                }
                if updated & 1 != 0 && self.preview_visible() {
                    w.set_timer(TIMER_PREVIEW, 250);
                }
                // The first words of a new document decide its direction.
                if updated & 1 != 0
                    && let Some(d) = self.docs.get(self.active)
                    && d.path.is_none()
                    && !d.rtl
                    && !d.rtl_chosen
                    && (4..=GUESS_RTL_BYTES).contains(&self.ed().send(SCI_GETLENGTH, 0, 0))
                {
                    w.handle().signal(MSG_GUESS_RTL, 0);
                }
            }
            _ => {}
        }
        Some(LRESULT(0))
    }

    fn on_message(&mut self, w: Win, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let xy = || ((lparam.0 & 0xFFFF) as i16 as i32, ((lparam.0 >> 16) & 0xFFFF) as i16 as i32);
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                // SAFETY: standard paint cycle on our window.
                unsafe {
                    let dc = BeginPaint(w.hwnd, &mut ps);
                    self.paint_tabs(w, dc);
                    let _ = EndPaint(w.hwnd, &ps);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let (x, y) = xy();
                if let Some((i, on_close)) = self.tab_at(x, y) {
                    if on_close {
                        self.close_tab(w, i);
                    } else {
                        self.switch_to(w, i);
                    }
                }
                Some(LRESULT(0))
            }
            WM_MBUTTONUP => {
                let (x, y) = xy();
                if let Some((i, _)) = self.tab_at(x, y) {
                    self.close_tab(w, i);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = xy();
                if y < self.strip.bottom() && self.tab_at(x, y).is_none() {
                    self.new_doc(w);
                }
                Some(LRESULT(0))
            }
            WM_ENDSESSION if wparam.0 != 0 && self.ed.is_some() && !self.no_session => {
                // Windows signs out or restarts. It does not close windows first, and ends us as soon as we return.
                let _ = self.save_session(true);
                self.switch_to(w, self.active);
                self.save_window(w);
                None
            }
            _ => None,
        }
    }

    fn on_app(&mut self, w: Win, msg: u32, wparam: WPARAM, lparam: LPARAM) {
        if msg == MSG_NAV {
            self.on_nav(w, wparam.0 as u32, lparam.0);
        } else if msg == MSG_RICH_MENU {
            self.rich_menu(w);
        } else if msg == MSG_GUESS_RTL {
            if self.rich().is_none() && !self.docs[self.active].rtl && doc::mostly_rtl(&self.ed().text()) {
                self.enter_rich(w);
                self.focus_editor();
            }
        } else if msg == MSG_PICS {
            // SAFETY: posted with Vec<(String, Option<String>)>.
            let done = unsafe { lbf_ui::post::take::<Vec<(String, Option<String>)>>(lparam) };
            for (k, p) in done {
                self.pics_loading.remove(&k);
                self.pics.insert(k, p);
            }
            self.update_preview(w);
        }
    }

    fn on_timer(&mut self, w: Win, id: usize) {
        w.kill_timer(id);
        match id {
            TIMER_PREVIEW => self.update_preview(w),
            TIMER_KEEP => self.keep_now(),
            _ => {}
        }
    }

    fn on_drop_files(&mut self, w: Win, files: Vec<PathBuf>) {
        for f in files.into_iter().filter(|f| f.is_file()) {
            self.open_path(w, &f);
        }
    }

    fn on_forwarded_args(&mut self, w: Win, args: Vec<String>) {
        w.activate();
        if args.is_empty() {
            self.new_doc(w);
        }
        for a in args {
            self.open_path(w, Path::new(&a));
        }
    }

    fn on_theme_changed(&mut self, w: Win) {
        self.apply_doc_style();
        self.update_preview(w);
        w.invalidate();
    }

    fn on_activate(&mut self, _w: Win, active: bool) {
        if active && self.find_mode.is_none() && self.ed.is_some() {
            self.focus_editor();
        }
    }

    fn on_close(&mut self, w: Win) -> bool {
        if self.ed.is_some()
            && !self.no_session
            && let Err(e) = self.save_session(true)
        {
            self.switch_to(w, self.active);
            if self.docs.iter().any(|d| d.modified)
                && dialogs::ask_yes_no(Some(w.hwnd), &tr_args("close-unsaved", &[("msg", Arg::from(e.to_string()))]), &tr("app-title"))
            {
                return false;
            }
        }
        self.save_window(w);
        true
    }
}
