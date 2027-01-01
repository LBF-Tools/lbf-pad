# LBF Pad

**Fast, private text editor for Windows** — part of [LBF Tools](https://github.com/LBF-Tools). A Notepad replacement without AI, accounts or bloat.

[فارسی](README.fa.md)

- Starts in ~40 ms with **~2.4 MB** of memory (Windows 11 Notepad: ~52 MB).
- **Tabs**, and your session comes back — including **unsaved** text — like modern Notepad, but stored only on your PC.
- **Encodings done right:** UTF-8 (± BOM), UTF-16, and legacy code pages detected automatically (Windows-1256 Persian/Arabic, Shift-JIS, GBK, Big5, Windows-1251…). Reopen with another encoding; save never silently loses characters.
- **Persian/Arabic/Hebrew:** right-to-left documents are detected (also while you type the first words of a new one) and
  laid out from the right, with punctuation and Latin words where they belong, on screen and on paper. Switch any
  document by hand in the ☰ menu. These documents always wrap and have no syntax colouring or line numbers.
- Syntax colouring for ~30 languages (C/C++, C#, Java, JS/TS, Go, Rust, Python, JSON, Markdown, HTML/XML, CSS, PowerShell, Batch, SQL, YAML, TOML, INI, Makefile, Diff, Shell, Lua, CMake).
- Find / replace (match case, regex), go to line, word wrap, line endings (CRLF/LF/CR), zoom (Ctrl+wheel).
- **Markdown preview** beside the text (Ctrl+Shift+M): headings, emphasis, lists and task lists, quotes, code, tables,
  links and pictures from your disk — updated as you type, scrolling along with the editor. Nothing is loaded from
  the web.
- **Print** (Ctrl+P) with the file name and page numbers, dark themes printed on white; from the command line too:
  `lbfpad --print file.txt`, `lbfpad --print-to "Microsoft Print to PDF" --print-output out.pdf file.md`.
- **Make LBF Pad your text editor…** — offered once in a slim bar on first start (and always in the ☰ menu): lists LBF
  Pad in Windows' *Default apps* and *Open with* for ~30 text and code types, then opens Settings so you choose.
  Windows does not let apps change defaults silently. *Remove LBF Pad from Windows' app lists* undoes it (per user,
  nothing system-wide). Not offered in portable mode.
- English and Persian UI, light/dark theme. Built on [Scintilla](https://www.scintilla.org) 5.7 + Lexilla 5.6.

| Keys | |
|---|---|
| Ctrl+N / O / S / Shift+S / W | New, open, save, save as, close tab |
| Ctrl+F / H / G, F3 / Shift+F3 | Find, replace, go to line, next/previous |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab |
| Alt+Z | Word wrap |

| Measured (release, x64) | LBF Pad | Budget |
|---|---|---|
| Start → window | ~40 ms | ≤ 80 ms |
| Idle private memory | ~2.4 MB | ≤ 10 MB |
| Program size | ~2.8 MB | ≤ 3 MB |

## Install

Portable: download the zip from [Releases](https://github.com/LBF-Tools/lbf-pad/releases), extract it anywhere and run
`lbfpad.exe`. The program is not signed yet, so Windows SmartScreen may warn on first start; `SHA256SUMS` on the release
page lets you check the download.

## Uninstall

1. If you made it your text editor: in the menu, choose **Remove LBF Pad from Windows' app lists**.
2. Close the program and delete the folder you extracted it to.
3. To delete your settings and data too, delete `%APPDATA%\LBF\pad` and `%LOCALAPPDATA%\LBF\pad`, as far as they exist. They also hold text you have not saved yet.

With a file named `portable` next to the program, its data is in the `data` folder there instead. Preferences shared by all LBF
tools are in `%APPDATA%\LBF\common.toml`.

[Code signing policy](https://github.com/LBF-Tools/.github/blob/main/CODE_SIGNING.md) · [Privacy](https://github.com/LBF-Tools/.github/blob/main/PRIVACY.md)

## Data

Session data: `%LOCALAPPDATA%\LBF\pad\session.toml` and `session\` (unsaved drafts, UTF-8), kept every few seconds while you write.

Planned: multi-cursor/column editing, large-file viewer, optional "replace notepad.exe" redirection (opt-in, needs
administrator rights).

MIT License (Scintilla/Lexilla: their permissive license, see THIRD-PARTY-NOTICES).
