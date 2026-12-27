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

- [x] Find and replace in a note
- [x] Search with `tag:`, `path:`, quotes and `-`, ignoring accents, with highlighted matches
- [x] Replace across all notes, with a preview
- [x] Results of a search inside of a note
- [x] One box to jump to notes, headings and commands, recent notes first
- [x] Previews when hovering over a link
- [x] A graph that can be read: names that find a place, colors by folder, a filter, previews
- [x] A small map of links next to the open note
- [x] Unlinked mentions with a button that links them

## 3. Workspace

- [x] Notes side by side
- [x] Reorder, reopen and pin tabs
- [x] Every session reopens where you left it: tabs, scroll position and cursor
- [x] Rename by editing the title
- [x] Undo for moving, renaming and deleting files
- [x] Files changed by other programs appear at once
- [x] Side panels that make room in narrow windows

## 4. Planning

- [x] Tasks from all notes in one list
- [x] Calendar for daily notes
- [x] Bookmarks
- [x] Quick capture into today's note, from the desktop and the terminal

## 5. Safety

- [x] History of every note, with differences and restore
- [x] Trash that can be browsed and restored
- [x] The same notes on several computers, through a server of one's own
- [x] The same notes on an Android phone

## 6. Fitting in

- [x] Follow the daily note, template and attachment folders already set in Obsidian (read only)
- [x] Paste images into the vault
- [x] Shortcuts that can be changed
- [x] Typeset math
- [x] Mermaid diagrams
- [x] Export to HTML and PDF, and formatted text for other programs

## 7. Looks

- [x] Page colors, any accent color, opacity and blur
- [x] Fonts for notes and for code
- [x] Pictures shown large, and made smaller by dragging

## 8. Next

- [x] Rename tags in all notes
- [x] Turn a selection or section into a note of its own
- [x] PDF files, to read beside notes and to show in them
- [ ] Canvas files, in the open format that Obsidian uses for them
- [ ] A table of notes by their properties
- [x] Spelling, with the dictionaries of the system

## Rules that do not change

- Files on disk are the source of truth, and Flint never rewrites a note you did not edit.
- `.obsidian/` is never written to.
- Nothing is sent over the network, except to a server that you run yourself.
