# Roadmap

The goal: writing and finding notes in Flint should take fewer steps, and move the page around less,
than in any other Markdown app. Everything stays in plain files.

Items are checked off in the commit that finishes them.

## 1. Editor

- [x] Text buffer with undo by word and several cursors
- [x] Live editor: formatting is shown while you type, and Markdown symbols appear only next to the cursor
- [x] Text never jumps sideways: heading marks hang in the margin, list marks are drawn as bullets
- [x] Reading is the same view with editing locked, so switching keeps your place
- [x] Tables edited in place, one cell at a time
- [x] Images, embeds, callouts and properties drawn inside the editor
- [x] Lists that number, indent and continue themselves
- [x] Move, duplicate and delete lines; select the next occurrence
- [x] Completion for links, headings and tags; a menu of blocks after `/`
- [x] Formatting bar for selected text
- [x] Folding of headings and lists

## 2. Finding things

- [ ] Find and replace in a note
- [ ] Search with `tag:`, `path:`, quotes and `-`, ignoring accents, with highlighted matches
- [ ] Replace across all notes, with a preview
- [ ] One box to jump to notes, headings and commands, recent notes first
- [ ] Previews when hovering over a link
- [ ] Unlinked mentions with a button that links them

## 3. Workspace

- [x] Notes side by side
- [x] Reorder, reopen and pin tabs
- [x] Every session reopens where you left it: tabs, scroll position and cursor
- [x] Rename by editing the title
- [ ] Undo for moving, renaming and deleting files
- [ ] Files changed by other programs appear at once

## 4. Planning

- [ ] Tasks from all notes in one list
- [ ] Calendar for daily notes
- [ ] Bookmarks

## 5. Safety

- [ ] History of every note, with differences and restore
- [ ] Trash that can be browsed and restored

## 6. Fitting in

- [ ] Follow the daily note, template and attachment folders already set in Obsidian (read only)
- [ ] Paste images into the vault
- [ ] Shortcuts that can be changed
- [ ] Typeset math
- [ ] Mermaid diagrams
- [ ] Export to HTML

## Rules that do not change

- Files on disk are the source of truth, and Flint never rewrites a note you did not edit.
- `.obsidian/` is never written to.
- Nothing is sent over the network.
