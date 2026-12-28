// SPDX-License-Identifier: MIT
//! The editor for right-to-left documents (Persian, Arabic, Hebrew): a RichEdit in plain-text mode.
//!
//! Scintilla orders the words of a right-to-left phrase correctly but always lays lines out from the left: it accepts
//! `SC_BIDIRECTIONAL_R2L`, and its Windows code never uses it (ADR-009). RichEdit does the whole job: alignment,
//! punctuation, mixed text, caret and mouse. In plain-text mode it cannot pick up formatting from the clipboard.
//!
//! Lines are separated by '\n' in every text going in or out; positions are RichEdit's: UTF-16 units, one per line end.

use lbf_ui::{Ctl, Win};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::UI::Controls::RichEdit::*;
use windows::Win32::UI::Controls::{
    EM_EMPTYUNDOBUFFER, EM_GETFIRSTVISIBLELINE, EM_GETLINECOUNT, EM_GETMODIFY, EM_REPLACESEL, EM_SCROLLCARET, EM_SETMARGINS, EM_SETMODIFY, EM_UNDO,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Interface;

/// Longer documents stay in Scintilla (RichEdit gets slow, and every search copies the text).
pub const MAX_CHARS: usize = 4 << 20;

const TOM_PARAGRAPH: i32 = 4;
/// PARAFORMAT.wEffects: the paragraph runs from right to left (PFM_RTLPARA >> 16; missing from the bindings).
const PFE_RTLPARA: u16 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Rich(pub Ctl);

/// Any line ends → '\n'.
pub fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Position in RichEdit → byte offset in the text.
pub fn to_byte(text: &str, cp: i32) -> usize {
    let mut left = cp.max(0) as usize;
    for (i, c) in text.char_indices() {
        if left == 0 {
            return i;
        }
        left = left.saturating_sub(c.len_utf16());
    }
    text.len()
}

/// Byte offset in the text → position in RichEdit.
pub fn to_cp(text: &str, byte: usize) -> i32 {
    text.char_indices().take_while(|(i, _)| *i < byte).map(|(_, c)| c.len_utf16() as i32).sum()
}

impl Rich {
    /// `menu_msg` is posted to the parent when the user asks for the context menu.
    pub fn create(w: Win, id: u16, menu_msg: u32) -> Option<Rich> {
        // msftedit.dll is loaded for the first right-to-left document only.
        // SAFETY: a system DLL that registers RICHEDIT50W.
        unsafe {
            windows::Win32::System::LibraryLoader::LoadLibraryW(windows::core::w!("msftedit.dll")).ok()?;
        }
        // ES_MULTILINE | ES_AUTOVSCROLL | ES_NOHIDESEL | ES_WANTRETURN. Long lines always wrap: unwrapped right-to-left
        // lines are aligned to the end of the longest one, which can push the whole text out of the window.
        let style = WS_VSCROLL.0 | WS_TABSTOP.0 | 0x4 | 0x40 | 0x100 | 0x1000;
        let c = Ctl::raw(w, "RICHEDIT50W", "", style, 0, id);
        if c.0.is_invalid() {
            return None;
        }
        // SAFETY: styles, options and a subclass on our own control.
        unsafe {
            // Never mirrored (RichEdit does right-to-left itself); the scroll bar on the left, as in such documents.
            let ex = GetWindowLongPtrW(c.0, GWL_EXSTYLE);
            SetWindowLongPtrW(c.0, GWL_EXSTYLE, (ex & !(WS_EX_LAYOUTRTL.0 as isize)) | WS_EX_LEFTSCROLLBAR.0 as isize);
            let r = Rich(c);
            r.send(EM_SETTEXTMODE, (TM_PLAINTEXT.0 | TM_MULTILEVELUNDO.0 | TM_MULTICODEPAGE.0) as usize, 0);
            r.send(EM_EXLIMITTEXT, 0, 0x7FFF_FFFE);
            r.send(EM_SETUNDOLIMIT, 10_000, 0);
            r.send(EM_AUTOURLDETECT, 0, 0);
            r.send(EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, (w.s(8) | w.s(8) << 16) as isize);
            r.right_to_left();
            let _ = windows::Win32::UI::Shell::SetWindowSubclass(c.0, Some(keys), 0x5254, menu_msg as usize);
            Some(r)
        }
    }

    fn send(&self, m: u32, w: usize, l: isize) -> isize {
        // SAFETY: a message to our own control; structures passed by address outlive the call.
        unsafe { SendMessageW(self.0.0, m, Some(WPARAM(w)), Some(LPARAM(l))).0 }
    }

    /// Every paragraph from right to left. (RichEdit can also guess, but from the start of the text only: an English
    /// heading would turn a whole Persian document around.)
    fn right_to_left(&self) {
        let mut pf = PARAFORMAT { cbSize: std::mem::size_of::<PARAFORMAT>() as u32, dwMask: PFM_RTLPARA, ..Default::default() };
        pf.Anonymous.wEffects = PFE_RTLPARA;
        let sel = self.selection();
        self.select(0, -1);
        self.send(EM_SETPARAFORMAT, 0, &pf as *const _ as isize);
        self.select(sel.0, sel.1);
    }

    /// Runs `f` without change notifications.
    fn quietly<R>(&self, f: impl FnOnce() -> R) -> R {
        self.send(EM_SETEVENTMASK, 0, 0);
        let r = f();
        self.send(EM_SETEVENTMASK, 0, (ENM_CHANGE | ENM_SELCHANGE | ENM_SCROLL) as isize);
        r
    }

    /// Replaces the document. False if it does not come back exactly as given: then this control must not be used
    /// for it, because saving would change the file.
    pub fn load(&self, text: &str) -> bool {
        let text = normalize(text);
        let wide: Vec<u16> = text.replace('\n', "\r").encode_utf16().chain([0]).collect();
        self.quietly(|| {
            let st = SETTEXTEX { flags: ST_DEFAULT, codepage: 1200 };
            // The direction is set once, on the empty control: the text takes it over, and nothing is laid out twice.
            self.send(EM_SETTEXTEX, &st as *const _ as usize, wide.as_ptr() as isize);
            self.select(0, 0);
            self.send(EM_EMPTYUNDOBUFFER, 0, 0);
            self.send(EM_SETMODIFY, 0, 0);
        });
        self.text() == text
    }

    pub fn text(&self) -> String {
        let gl = GETTEXTLENGTHEX { flags: GTL_NUMCHARS | GTL_PRECISE, codepage: 1200 };
        let n = self.send(EM_GETTEXTLENGTHEX, &gl as *const _ as usize, 0).max(0) as usize;
        let mut buf = vec![0u16; n + 1];
        let gt = GETTEXTEX { cb: (buf.len() * 2) as u32, flags: GT_DEFAULT, codepage: 1200, ..Default::default() };
        let got = self.send(EM_GETTEXTEX, &gt as *const _ as usize, buf.as_mut_ptr() as isize).max(0) as usize;
        String::from_utf16_lossy(&buf[..got.min(n)]).replace('\r', "\n")
    }

    pub fn is_empty(&self) -> bool {
        let gl = GETTEXTLENGTHEX { flags: GTL_NUMCHARS, codepage: 1200 };
        self.send(EM_GETTEXTLENGTHEX, &gl as *const _ as usize, 0) <= 0
    }

    pub fn style(&self, fg: u32, bg: u32, font: &str, points: usize) {
        self.quietly(|| {
            self.send(EM_SETBKGNDCOLOR, 0, bg as isize);
            let mut cf = CHARFORMAT2W::default();
            cf.Base.cbSize = std::mem::size_of::<CHARFORMAT2W>() as u32;
            cf.Base.dwMask = CFM_COLOR | CFM_FACE | CFM_SIZE;
            cf.Base.crTextColor = COLORREF(fg);
            cf.Base.yHeight = points as i32 * 20;
            for (d, s) in cf.Base.szFaceName[..31].iter_mut().zip(font.encode_utf16()) {
                *d = s;
            }
            // Formatting a long text takes as long as loading it: not again when nothing changed (every tab switch).
            let mut now = CHARFORMAT2W::default();
            now.Base.cbSize = cf.Base.cbSize;
            self.send(EM_GETCHARFORMAT, SCF_DEFAULT as usize, &mut now as *mut _ as isize);
            if (now.Base.crTextColor, now.Base.yHeight, now.Base.szFaceName) != (cf.Base.crTextColor, cf.Base.yHeight, cf.Base.szFaceName) {
                self.send(EM_SETCHARFORMAT, SCF_ALL as usize, &cf as *const _ as isize);
            }
        });
    }

    pub fn selection(&self) -> (i32, i32) {
        let mut r = CHARRANGE::default();
        self.send(EM_EXGETSEL, 0, &mut r as *mut _ as isize);
        (r.cpMin, r.cpMax)
    }

    pub fn select(&self, from: i32, to: i32) {
        let r = CHARRANGE { cpMin: from, cpMax: to };
        self.send(EM_EXSETSEL, 0, &r as *const _ as isize);
    }

    pub fn show_caret(&self) {
        self.send(EM_SCROLLCARET, 0, 0);
    }

    /// Changed since it was loaded or saved?
    pub fn is_modified(&self) -> bool {
        self.send(EM_GETMODIFY, 0, 0) != 0
    }

    pub fn set_unmodified(&self) {
        self.send(EM_SETMODIFY, 0, 0);
    }

    /// Replaces the selection (one step to undo).
    pub fn replace_selection(&self, text: &str) {
        let wide: Vec<u16> = text.replace('\n', "\r").encode_utf16().chain([0]).collect();
        self.send(EM_REPLACESEL, 1, wide.as_ptr() as isize);
    }

    /// Replaces the whole text in one step to undo.
    pub fn replace_everything(&self, text: &str) {
        self.select(0, -1);
        self.replace_selection(text);
    }

    fn document(&self) -> Option<ITextDocument> {
        let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
        self.send(EM_GETOLEINTERFACE, 0, &mut p as *mut _ as isize);
        // SAFETY: EM_GETOLEINTERFACE hands out a reference that from_raw takes over.
        unsafe { if p.is_null() { None } else { windows::core::IUnknown::from_raw(p).cast().ok() } }
    }

    /// Line and column of the caret, from 1; wrapped lines count as one.
    pub fn line_column(&self) -> (i32, i32) {
        let at = self.selection().1;
        let find = || -> windows::core::Result<(i32, i32)> {
            let d = self.document().ok_or_else(windows::core::Error::empty)?;
            // SAFETY: TOM calls on a live document.
            unsafe {
                let r = d.Range(at, at)?;
                let line = r.GetIndex(TOM_PARAGRAPH)?;
                r.StartOf(TOM_PARAGRAPH, 0)?;
                Ok((line, at - r.GetStart()? + 1))
            }
        };
        find().unwrap_or((1, 1))
    }

    /// Puts the caret at the start of a line (from 1).
    pub fn go_to_line(&self, line: i32) {
        if let Some(d) = self.document() {
            // SAFETY: TOM calls on a live document.
            unsafe {
                if let Ok(r) = d.Range(0, 0) {
                    let at = if r.SetIndex(TOM_PARAGRAPH, line.max(1), 0).is_ok() { r.GetStart().unwrap_or(0) } else { i32::MAX };
                    self.select(at, at);
                }
            }
        }
        self.show_caret();
    }

    pub fn zoom_percent(&self) -> i32 {
        let (mut n, mut d) = (0i32, 0i32);
        self.send(EM_GETZOOM, &mut n as *mut _ as usize, &mut d as *mut _ as isize);
        if d == 0 { 100 } else { n * 100 / d }
    }

    /// First visible line and number of lines, as shown (for the preview's scrolling).
    pub fn scroll(&self) -> (isize, isize) {
        (self.send(EM_GETFIRSTVISIBLELINE, 0, 0), self.send(EM_GETLINECOUNT, 0, 0).max(1))
    }

    pub fn undo(&self) {
        self.send(EM_UNDO, 0, 0);
    }
    pub fn cut(&self) {
        self.send(WM_CUT, 0, 0);
    }
    pub fn copy(&self) {
        self.send(WM_COPY, 0, 0);
    }
    pub fn paste(&self) {
        self.send(EM_PASTESPECIAL, 13 /* CF_UNICODETEXT */, 0);
    }
    pub fn delete(&self) {
        self.replace_selection("");
    }
    pub fn select_all(&self) {
        self.select(0, -1);
    }

    /// Draws one page of text from position `from`; returns where the next page starts. Rectangles in printer pixels.
    pub fn print_page(&self, dc: HDC, dpi: (i32, i32), body: RECT, page: RECT, from: i32) -> i32 {
        let twips = |r: RECT| RECT { left: r.left * 1440 / dpi.0, top: r.top * 1440 / dpi.1, right: r.right * 1440 / dpi.0, bottom: r.bottom * 1440 / dpi.1 };
        let fr = FORMATRANGE { hdc: dc, hdcTarget: dc, rc: twips(body), rcPage: twips(page), chrg: CHARRANGE { cpMin: from, cpMax: -1 } };
        self.send(EM_FORMATRANGE, 1, &fr as *const _ as isize) as i32
    }

    pub fn print_end(&self) {
        self.send(EM_FORMATRANGE, 0, 0);
    }

    pub fn length(&self) -> i32 {
        let gl = GETTEXTLENGTHEX { flags: GTL_NUMCHARS | GTL_PRECISE, codepage: 1200 };
        self.send(EM_GETTEXTLENGTHEX, &gl as *const _ as usize, 0) as i32
    }
}

unsafe extern "system" fn keys(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, menu_msg: usize) -> LRESULT {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
    use windows::Win32::UI::Shell::DefSubclassProc;
    // SAFETY: standard subclass contract; messages to ourselves and our parent only.
    unsafe {
        let shift_return = || wparam.0 == 0x0D && GetKeyState(VK_SHIFT.0 as i32) < 0 && GetKeyState(VK_CONTROL.0 as i32) >= 0;
        match msg {
            // Shift+Enter would insert a "soft" line break (U+000B), which does not belong in a text file.
            WM_KEYDOWN if shift_return() => {
                SendMessageW(hwnd, EM_REPLACESEL, Some(WPARAM(1)), Some(LPARAM(windows::core::w!("\r").as_ptr() as isize)));
                return LRESULT(0);
            }
            WM_CHAR if shift_return() => return LRESULT(0),
            // Tab, Enter and Escape are for the text, not for moving between controls.
            WM_GETDLGCODE => return LRESULT(DefSubclassProc(hwnd, msg, wparam, lparam).0 | 0x4 /* DLGC_WANTALLKEYS */),
            WM_CONTEXTMENU => {
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = PostMessageW(Some(parent), menu_msg as u32, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::POINTL;
    use windows::Win32::UI::Controls::EM_POSFROMCHAR;

    /// A real RichEdit in a window that is never shown.
    fn with_rich(f: impl FnOnce(Rich)) {
        let _com = lbf_win::com::ComGuard::sta();
        // SAFETY: a plain hidden parent, destroyed with its child at the end.
        unsafe {
            let parent = CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), None, WS_OVERLAPPED, 0, 0, 400, 300, None, None, None, None).unwrap();
            let r = Rich::create(Win { hwnd: parent }, 1, WM_APP).expect("RichEdit");
            r.0.set_rect(lbf_ui::layout::Rect::new(0, 0, 380, 200));
            f(r);
            let _ = DestroyWindow(parent);
        }
    }

    fn is_rtl(r: Rich) -> bool {
        let mut pf = PARAFORMAT { cbSize: std::mem::size_of::<PARAFORMAT>() as u32, ..Default::default() };
        r.select(0, -1);
        r.send(EM_GETPARAFORMAT, 0, &mut pf as *mut _ as isize);
        // SAFETY: a plain integer member.
        pf.dwMask.0 & PFM_RTLPARA.0 != 0 && unsafe { pf.Anonymous.wEffects } & PFE_RTLPARA != 0
    }

    #[test]
    fn keeps_texts_exactly_or_refuses_them() {
        with_rich(|r| {
            let long = "یک سطر فارسی با عدد ۱۲۳ و 456.\r\n".repeat(20_000);
            for t in
                ["", "سلام", "سلام\r\nدنیا\r\n", "\n\n\nالف\n\n", "می\u{200c}شود \u{200f}و\u{200e} \u{202b}x\u{202c}", "😀 ا\tب", "a\rb", "{\\rtf1 سلام}", &long]
            {
                assert!(r.load(t), "refused {:?}", t.chars().take(20).collect::<String>());
                assert_eq!(r.text(), normalize(t));
                assert!(is_rtl(r));
            }
            // A NUL ends the text for RichEdit: such a file must be refused, never shortened.
            assert!(!r.load("الف\0ب"));
            // Whatever RichEdit does with these, "accepted" must mean "unchanged".
            for t in ["الف\u{b}ب", "الف\u{c}ب", "الف\u{2028}ب", "الف\u{2029}ب", "الف\u{fffc}ب", "الف\u{85}ب", "\u{feff}الف", "e\u{301}\u{0}", "\u{1f}\u{1}"]
            {
                if r.load(t) {
                    assert_eq!(r.text(), normalize(t), "{t:?}");
                }
            }
        });
    }

    /// Long documents (with a scroll bar) and long lines once showed an empty window.
    #[test]
    fn text_starts_at_the_right_edge() {
        with_rich(|r| {
            let text = format!("عنوان\n{}\n{}", "یک سطر بسیار بلند ".repeat(60), "سطر\n".repeat(200));
            assert!(r.load(&text));
            for width in [380, 250, 390] {
                r.0.set_rect(lbf_ui::layout::Rect::new(0, 0, width, 200));
                let mut p = POINTL::default();
                r.send(EM_POSFROMCHAR, &mut p as *mut _ as usize, 0);
                assert!(p.x > width - 60 && p.x <= width && p.y < 30, "first letter at {}, {} in a window of {width}", p.x, p.y);
            }
        });
    }

    #[test]
    fn edits_lines_and_undo() {
        with_rich(|r| {
            assert!(r.is_empty() && r.load("سطر یک\r\nسطر دو\r\nسطر سه"));
            assert_eq!(r.line_column(), (1, 1));
            r.go_to_line(2);
            assert_eq!((r.line_column(), r.selection()), ((2, 1), (7, 7)));
            r.select(9, 9);
            assert_eq!(r.line_column(), (2, 3));
            r.go_to_line(99);
            assert_eq!(r.line_column().0, 3);
            r.select(0, 3);
            r.replace_selection("خط");
            assert_eq!(r.text(), "خط یک\nسطر دو\nسطر سه");
            r.replace_everything("خط یک\nخط دو");
            assert_eq!(r.text(), "خط یک\nخط دو");
            assert!(is_rtl(r), "still right to left after replacing everything");
            r.undo();
            assert_eq!(r.text(), "خط یک\nسطر دو\nسطر سه", "one step back");
            r.undo();
            assert_eq!(r.text(), "سطر یک\nسطر دو\nسطر سه");
            r.undo();
            assert_eq!(r.text(), "سطر یک\nسطر دو\nسطر سه", "loading cannot be undone");
            // Colours are not edits.
            r.style(0, 0xFFFFFF, "Consolas", 11);
            r.undo();
            assert_eq!(r.text(), "سطر یک\nسطر دو\nسطر سه");
            assert_eq!(r.zoom_percent(), 100);
        });
    }

    #[test]
    fn positions_map_both_ways() {
        let t = "سلام 😀\nab";
        // Positions between characters, including after the two-unit emoji and the line end.
        for (cp, byte) in [(0, 0), (4, 8), (5, 9), (7, 13), (8, 14), (10, 16)] {
            assert_eq!(to_byte(t, cp), byte, "cp {cp}");
            assert_eq!(to_cp(t, byte), cp, "byte {byte}");
        }
        assert_eq!(to_byte(t, 99), t.len());
        assert_eq!(normalize("a\r\nb\rc\nd"), "a\nb\nc\nd");
    }
}
