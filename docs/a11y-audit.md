# Accessibility and usability audit

Step 8.2, 2026-12-18. Checked on Linux under Xvfb (X11, no desktop session) with the app
driven by keys only, plus the automated tests named below. Items marked **manual** can't be
checked from Linux CI and need a Mac or Windows machine.

## Summary

| Area | State |
| --- | --- |
| Keyboard only | Works: every screen, list, form and approval has keys; the main story runs without a mouse |
| Contrast | Passes WCAG AA (4.5:1) in all 19 shipped themes, checked by a test |
| Text scaling | Partial: terminal font size is a setting; interface text has no scale yet |
| Screen readers (VoiceOver, Narrator, Orca) | Not available: GPUI 0.3 exposes no accessibility tree |
| Copy and paste | Works in every text field, the terminal and Watch mode |

## Screen readers

GPUI 0.3 draws every view itself and publishes no accessibility tree (no NSAccessibility
elements on macOS, no UI Automation provider on Windows, no AT-SPI on Linux). VoiceOver and
Narrator see one window with no controls, so labels and roles can't be added from Tako's
side. What Tako does meanwhile:

- Every control has a visible text label (icon buttons carry their name in the tooltip and a
  key hint), so the screens read correctly to a person using zoom or a magnifier.
- Status is never colour alone: pills and dots carry a word (Running, Stopped, Backlog).
- The `tako` CLI prints projects, workspaces and tasks as plain text, which screen readers
  read well (approvals are not in the CLI yet, see PROGRESS.md 4.5).

Follow-up: adopt GPUI's accessibility support when it lands (Zed is adding AccessKit), then
add roles and labels to the components in `components/`. **Manual** check then: VoiceOver
rotor over the sidebar, a task card and an approval; Narrator scan mode on Windows.

## Keyboard

Main story, keys only (vim preset; the Mac preset differs only where docs/using-tako.md says):

1. Ctrl+N (Cmd+N, or Space n) opens New task, type what should be done, Tab through the chips
   (project, when Tako asks, Ask me first, More), Ctrl+Enter starts it. Checked under Xvfb.
2. Needs you (Ctrl+2): j/k picks the merge approval or the stage that waits, Enter opens the task, a approves, c asks
   for changes and x rejects. Covered by GPUI tests in `needs/` and `dashboard/`.
3. Watch (w on a task or on Sessions): j/k scroll the page, g g and G go to its ends, f picks the kinds
   that show, / searches, Ctrl+C copies an entry.
   Covered by `watch/tests.rs`.
4. Sessions (Ctrl+4): h/l, Enter opens a pane, j/k to Attach, Watch and Terminal and back, i
   starts Insert mode, Ctrl+Space goes back to Normal. Checked under Xvfb.
5. Final approval and merge from Needs you, as in 2. Covered by tests.

Fixed in this step:
- Ctrl+N (⌘N) only worked in the Mac preset; it now opens New task in both.
- Empty states said "⌘N" and "⌘K" on Linux and Windows; they now name the platform's key.
- Text fields had no paste, copy or cut, and Option or AltGr characters (like `@` or `~` on
  many layouts) were dropped. All forms, the palette, the task filter and the Needs you note
  now take Ctrl+V, Ctrl+C and Ctrl+X (Cmd on a Mac) and Option/AltGr characters.

Focus order: forms move top to bottom with Tab and Shift+Tab; screens put the list first, the
detail second and, on Sessions, the side panel last, with the keys shown next to each control. The palette
(Ctrl+P, or Cmd+K on a Mac) reaches every command by name.

## Contrast

`theme::tests::every_builtin_theme_passes_the_contrast_check` checks body, secondary and meta
text on every surface, and status, accent and workspace colours as pill text and on raised
panels, in all 19 themes. `terminal_text_reads_on_its_background_and_selection` adds the
terminal's text on its background (4.5:1) and on the selection highlight (3:1). All pass.

## Text size

The interface size is a setting (Settings, General, 11 to 16 pt) and scales the theme's sizes,
the terminal included; many components still set sizes in pixels directly.
Follow-up: move every component's size onto the theme's `sizes`, then scale them by a
setting and by the system text size (macOS has no system-wide Dynamic Type for desktop apps;
Windows "Make text bigger" is readable from the registry). **Manual**: Windows display scaling
at 150% and 200%, macOS "Larger text" display modes; GPUI follows the display's scale factor.

## Usability fixes from the app check

- Add a workspace: pasted paths with quotes, a trailing slash, a file:// prefix, `\ ` escapes
  or a folder inside the repo were refused; Tako now cleans the path and finds the repo's top.
  A path that differs from git's only in letter case (case-blind macOS and Windows disks) was
  refused as "not the top of the repo"; it now compares the folders themselves. A Choose…
  button (Ctrl+O, Cmd+O) opens the system folder picker; where there is none (a bare X
  server), a note says to type or paste the path.
- Terminal: double-click selects a word, triple-click a line, right-click opens Copy, Paste,
  Select All and Clear Selection, and the selection highlight is clearer. Pasting into a
  program that asked for bracketed paste showed stray `[200~` marks (the paste was bracketed
  twice); fixed.

## Manual checks left

- macOS: VoiceOver (expected: nothing beyond the window, see above), Cmd+V into each form,
  the folder picker sheet, Option characters on a German or French layout, increased contrast.
- Windows: Narrator (same), Ctrl+V, the folder picker, AltGr characters, high contrast mode
  (Tako keeps its own theme colours).
