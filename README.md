# Flint

A minimalist Markdown notes app for the desktop, written in Rust. It opens a plain folder of `.md` files, including an existing Obsidian vault, and needs no account or import.

![Reading a note](docs/images/read.png)

| Edit and preview | Graph | Light theme |
|:-:|:-:|:-:|
| ![Side by side](docs/images/split.png) | ![Graph](docs/images/graph.png) | ![Light](docs/images/light.png) |

## Features

- **Markdown:** tables, footnotes, highlights, callouts, properties, comments, code and image embeds
- **Checklists:** click a box in the reading view and the file updates
- **Links:** `[[wikilinks]]` with completion, embeds, backlinks, and link updates when you rename a note
- **Graph:** drag, zoom, filter, show tags and missing notes, or see only notes near the open one
- **Finding things:** quick open, search in all notes, tags and outline
- **Appearance:** light and dark themes, any accent color, adjustable window opacity and blur
- **Writing:** tabs, autosave, daily notes, templates and list continuation

## Install

You need Rust and a C linker. This installs to `~/.local/bin` and adds Flint to your app launcher:

```sh
./install.sh
flint "/path/to/notes"
```

Flint remembers the folder, so next time run `flint` alone.

## Shortcuts

| Keys | Action |
|:--|:--|
| Ctrl+P | All commands |
| Ctrl+O | Open or create a note |
| Ctrl+N | New note |
| Ctrl+E | Switch between reading and editing |
| Ctrl+\ | Edit and preview side by side |
| Ctrl+G | Graph |
| Ctrl+Shift+F | Search in all notes |
| Ctrl+D | Today's note |
| Ctrl+L | Create or toggle a task |
| Ctrl+B, Ctrl+I, Ctrl+K | Bold, italic, link |
| F2 | Rename or move |
| Alt+Left, Alt+Right | Back, forward |

Ctrl+click follows a link in the editor and opens a new tab in the reading view.

## Your files

- Saves are atomic. If another program changed the same note, Flint keeps that version as a separate note.
- Deleted notes move to `.trash` inside the folder.
- Flint never writes to `.obsidian`. Its settings are in `~/.config/flint/config.json`.
- Opening a note never loads anything from the internet. Remote images appear as links.

## Not supported

Background blur depends on the desktop. It works where `ext-background-effect` or the KDE blur protocol is available, such as niri 26.04 and Plasma.

The editor styles Markdown but keeps its symbols visible. Math and diagrams appear as source. There are no plugins, canvas, bases, sync or mobile apps. See [the comparison](docs/How%20Obsidian%20works/Obsidian%20and%20Flint%20compared.md).

## Development

```sh
cargo test
FLINT_SHOTS=/tmp cargo test every_view   # writes screenshots
cargo clippy --all-targets -- -D warnings
```

| File | Role |
|:--|:--|
| `src/vault.rs` | Index and file operations |
| `src/md.rs` | Links, tags, headings, tasks and properties |
| `src/render.rs` | Reading view |
| `src/editor.rs` | Source styling and text edits |
| `src/graph.rs` | Graph layout and drawing |
| `src/app.rs`, `src/ui.rs` | State and interface |

Flint is an independent project and is not affiliated with Obsidian. It bundles the Inter typeface under the [SIL Open Font License](assets/fonts/Inter-OFL.txt).
