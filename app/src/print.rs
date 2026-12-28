// SPDX-License-Identifier: MIT
//! Printing through the editor's own page formatter (Scintilla's, or RichEdit's for right-to-left documents): the file
//! name on top, page numbers below, word wrap, no line numbers, and dark themes printed as dark text on white.

use crate::rich::Rich;
use lbf_editor::Editor;
use std::path::Path;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows::core::PCWSTR;

const SCI_FORMATRANGE: u32 = 2151;
const SCI_SETPRINTCOLOURMODE: u32 = 2148;
const SCI_SETPRINTWRAPMODE: u32 = 2406;
const SCI_GETMARGINWIDTHN: u32 = 2243;
const SCI_SETMARGINWIDTHN: u32 = 2242;
const SCI_GETLENGTH: u32 = 2006;
const SC_PRINT_COLOURONWHITE: usize = 3;

/// The editor that holds the document.
#[derive(Clone, Copy)]
pub enum Source {
    Code(Editor),
    Rich(Rich),
}

#[repr(C)]
struct RangeToFormat {
    hdc: HDC,
    target: HDC,
    rc: RECT,
    page: RECT,
    min: i32,
    max: i32,
}

/// Prints the editor's document on `dc` (a printer DC). `output` sends it to a file instead of the device
/// (for "Microsoft Print to PDF" and similar). Returns the number of pages.
pub fn print(source: Source, dc: HDC, title: &str, page_label: &dyn Fn(usize) -> String, output: Option<&Path>) -> Result<usize, String> {
    let wtitle = lbf_win::wide(title);
    let wout = output.map(lbf_win::wide::wide_path);
    let di = DOCINFOW {
        cbSize: std::mem::size_of::<DOCINFOW>() as i32,
        lpszDocName: PCWSTR(wtitle.as_ptr()),
        lpszOutput: wout.as_ref().map(|w| PCWSTR(w.as_ptr())).unwrap_or(PCWSTR::null()),
        ..Default::default()
    };
    let mut margins = 0;
    if let Source::Code(ed) = source {
        margins = ed.send(SCI_GETMARGINWIDTHN, 0, 0);
        ed.send(SCI_SETMARGINWIDTHN, 0, 0);
        ed.send(SCI_SETPRINTCOLOURMODE, SC_PRINT_COLOURONWHITE, 0);
        ed.send(SCI_SETPRINTWRAPMODE, 1, 0);
    }
    // SAFETY: GDI printing on a DC the caller owns; strings outlive the calls.
    let r = unsafe {
        if StartDocW(dc, &di) <= 0 {
            Err("the printer refused the document".to_string())
        } else {
            let (dx, dy) = (GetDeviceCaps(Some(dc), LOGPIXELSX), GetDeviceCaps(Some(dc), LOGPIXELSY));
            let (w, h) = (GetDeviceCaps(Some(dc), HORZRES), GetDeviceCaps(Some(dc), VERTRES));
            // 15 mm margins, a 9-pt line for header and footer.
            let (mx, my) = (dx * 15 / 25, dy * 15 / 25);
            let line = dy * 9 / 72;
            let face = lbf_win::wide("Segoe UI");
            let font =
                CreateFontW(-line, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, DEFAULT_QUALITY, 0, PCWSTR(face.as_ptr()));
            let page = RECT { left: 0, top: 0, right: w, bottom: h };
            let body = RECT { left: mx, top: my + line * 2, right: w - mx, bottom: h - my - line * 2 };
            let len = match source {
                Source::Code(ed) => ed.send(SCI_GETLENGTH, 0, 0) as i32,
                Source::Rich(r) => r.length(),
            };
            let mut pos = 0;
            let mut n = 0;
            loop {
                n += 1;
                StartPage(dc);
                let saved = SaveDC(dc);
                let next = match source {
                    Source::Code(ed) => {
                        let fr = RangeToFormat { hdc: dc, target: dc, rc: body, page, min: pos, max: len };
                        ed.send(SCI_FORMATRANGE, 1, &fr as *const _ as isize) as i32
                    }
                    Source::Rich(r) => r.print_page(dc, (dx, dy), body, page, pos),
                };
                let _ = RestoreDC(dc, saved);
                // Header and footer after the text (Scintilla paints and clips the page as it likes).
                SelectClipRgn(dc, None);
                let old = SelectObject(dc, HGDIOBJ(font.0));
                SetTextColor(dc, windows::Win32::Foundation::COLORREF(0x0055_5555));
                SetBkMode(dc, TRANSPARENT);
                let mut t = lbf_win::wide(title);
                t.pop();
                let mut rc = RECT { left: mx, top: my, right: w - mx, bottom: my + line * 2 };
                DrawTextW(dc, &mut t, &mut rc, DT_SINGLELINE | DT_LEFT | DT_END_ELLIPSIS | DT_NOPREFIX);
                let mut p = lbf_win::wide(&page_label(n));
                p.pop();
                let mut rc = RECT { left: mx, top: h - my - line * 2, right: w - mx, bottom: h - my };
                DrawTextW(dc, &mut p, &mut rc, DT_SINGLELINE | DT_CENTER | DT_BOTTOM | DT_NOPREFIX);
                SelectObject(dc, old);
                EndPage(dc);
                if next <= pos || next >= len || n > 10_000 {
                    break;
                }
                pos = next;
            }
            match source {
                Source::Code(ed) => {
                    ed.send(SCI_FORMATRANGE, 0, 0);
                }
                Source::Rich(r) => r.print_end(),
            }
            let _ = DeleteObject(HGDIOBJ(font.0));
            EndDoc(dc);
            Ok(n)
        }
    };
    if let Source::Code(ed) = source {
        ed.send(SCI_SETMARGINWIDTHN, 0, margins);
    }
    r
}

/// A DC for a printer by name (None: the default printer).
pub fn printer_dc(name: Option<&str>) -> Option<HDC> {
    let name = match name {
        Some(n) => n.to_string(),
        None => {
            let mut buf = [0u16; 512];
            let mut n = buf.len() as u32;
            // SAFETY: buffer and length describe each other.
            // winspool.drv is loaded only when printing (a static import would cost every start).
            type GetDefault = unsafe extern "system" fn(*mut u16, *mut u32) -> windows::core::BOOL;
            let f: GetDefault = load(windows::core::w!("winspool.drv"), windows::core::s!("GetDefaultPrinterW"))?;
            // SAFETY: buffer and length describe each other.
            if !unsafe { f(buf.as_mut_ptr(), &mut n) }.as_bool() {
                return None;
            }
            String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)])
        }
    };
    let w = lbf_win::wide(&name);
    // SAFETY: plain DC creation; the caller deletes it.
    let dc = unsafe { CreateDCW(windows::core::w!("WINSPOOL"), PCWSTR(w.as_ptr()), PCWSTR::null(), None) };
    (!dc.is_invalid()).then_some(dc)
}

/// The system print dialog; the chosen printer's DC (None if cancelled).
pub fn ask(owner: windows::Win32::Foundation::HWND) -> Option<HDC> {
    use windows::Win32::UI::Controls::Dialogs::*;
    let mut pd = PRINTDLGW {
        lStructSize: std::mem::size_of::<PRINTDLGW>() as u32,
        hwndOwner: owner,
        Flags: PD_RETURNDC | PD_NOSELECTION | PD_NOPAGENUMS | PD_USEDEVMODECOPIESANDCOLLATE,
        ..Default::default()
    };
    // comdlg32.dll is loaded only when printing.
    type PrintDlg = unsafe extern "system" fn(*mut PRINTDLGW) -> windows::core::BOOL;
    let print_dlg: PrintDlg = load(windows::core::w!("comdlg32.dll"), windows::core::s!("PrintDlgW"))?;
    // SAFETY: a modal system dialog with a correctly sized structure; its memory handles are freed here.
    unsafe {
        let ok = print_dlg(&mut pd).as_bool();
        if !pd.hDevMode.is_invalid() {
            let _ = windows::Win32::Foundation::GlobalFree(Some(pd.hDevMode));
        }
        if !pd.hDevNames.is_invalid() {
            let _ = windows::Win32::Foundation::GlobalFree(Some(pd.hDevNames));
        }
        (ok && !pd.hDC.is_invalid()).then_some(pd.hDC)
    }
}

/// A function from a system DLL loaded on first use. `F` must be the function's true signature.
fn load<F: Copy>(dll: windows::core::PCWSTR, name: windows::core::PCSTR) -> Option<F> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    // SAFETY: a system DLL from System32; the pointer is reinterpreted as the signature the caller names.
    unsafe {
        let h = LoadLibraryExW(dll, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let p = GetProcAddress(h, name)?;
        Some(std::mem::transmute_copy(&p))
    }
}
