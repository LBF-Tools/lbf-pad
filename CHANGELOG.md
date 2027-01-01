# Changelog

## 0.4.3 — 2027-01-01

- **Unsaved text is kept while you write**, about 5 seconds after a change and before every question or menu, so a crash or a
  restart of Windows costs a few seconds of typing at most. Long texts are kept less often (5 seconds more for every megabyte);
  texts over 16 MB only when the window is closed or Windows restarts.
- Text that you save or close without saving is removed from the drafts at once.

## 0.4.2 — 2027-01-01

- **Fixed: unsaved text was lost when Windows signed out, shut down or restarted** (for updates, for example). It was only
  kept when the window was closed.
- Fixed: the drafts of the last session were deleted before the new ones were written, so a full disk or a power cut at that
  moment could lose them. If unsaved text cannot be kept, LBF Pad asks before it closes.
- Saved documents and settings survive a power cut; a damaged settings or session file is kept as `….toml.broken`, and one that
  another program holds at the start is no longer replaced.
- Unsaved text of a portable copy is found again after its folder was moved.
- Fixed: the tab before the last active one was shown after a restart.

## 0.4.1 — 2026-12-30

- Fixed: if Windows closed the program while a question was open (for example "Save changes?"), the session with unsaved
  text was not saved.
- Fixed: files opened from Explorer while a dialog was open were ignored; they open as soon as it is closed.

## 0.4.0 — 2026-12-28

- Right-to-left documents are laid out from the right. Until now only the words were in order: Scintilla accepts its
  right-to-left mode but does not implement it on Windows. Mostly right-to-left documents now open in a RichEdit in
  plain-text mode (ADR-009): alignment, punctuation, mixed text, caret, printing and Markdown preview all follow.
  - A file RichEdit would not keep exactly, or one over 4 MB, stays in the code editor; opening never changes a file.
  - Find, replace (regular expressions too), go to line, encodings, line ends, sessions and zoom work as before;
    "Replace all" is one step to undo. Context menu with undo, cut, copy, paste, delete, select all.
  - A new document turns right-to-left by itself when its first words are.
  - Always wrapped; no syntax colouring or line numbers there.

## 0.3.0 — unreleased

- Default-app onboarding (plan §9.3) through the new `lbf-shell::defaults`: per-user capabilities (ProgID
  `LBF.Pad.Text`, `Applications\lbfpad.exe\SupportedTypes`, `Capabilities\FileAssociations`, `RegisteredApplications`,
  `OpenWithProgids`) for ~30 text/code types, then `ms-settings:defaultapps?registeredAppUser=LBF%20Pad`. A one-time bar
  on first start (not in portable mode, not when already chosen; remembered as `default_offered`), menu items to make
  default and to remove the registration; the registration follows the exe if it moves. `LBF_PAD_OFFER=1` /
  `LBF_PAD_NO_OFFER=1` force it on/off for tests.
- Dark-mode check boxes (find bar) now use the dark visual style with readable labels (`lbf-ui`).

## 0.2.0 — unreleased

- Markdown preview pane (Ctrl+Shift+M, remembered): CommonMark with tables, strikethrough and task lists through the new
  SDK crate `lbf-richdoc` (shared with LBF Mail); local pictures decoded off the UI thread, web pictures never fetched;
  links open in the browser; updates 250 ms after typing stops (via SCN_UPDATEUI, modification events stay off) and
  follows the editor's scrolling.
- Printing: Ctrl+P (system print dialog) and `--print`, `--print-to <printer>`, `--print-output <file>` on the command
  line; Scintilla page formatting with header (file name) and footer (page number), word wrap, no line numbers, light
  colours on paper even in the dark theme.

## 0.1.0 — unreleased

- Scintilla 5.7 + Lexilla 5.6 (statically linked, curated lexers), tabs on one view with per-tab documents.
- Encoding detection (BOM, UTF-8, UTF-16 without BOM, legacy code pages via chardetng); reopen/save with encoding; refuses lossy saves.
- Automatic RTL paragraphs for Persian/Arabic/Hebrew documents (DirectWrite only then; GDI otherwise for lower memory).
- Session restore including unsaved drafts; save prompts when closing a modified tab.
- Find/replace (case, regex), go to line, word wrap, line endings, syntax colouring (~30 languages), light/dark.
- English and Persian UI.
