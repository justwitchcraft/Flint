# Flint

A minimalist Markdown notes app for Linux, macOS, Windows and Android, written in Rust. It opens a plain folder of `.md` files, including an existing Obsidian vault, and needs no account or import. There is also [a page about it](https://justwitchcraft.github.io/Flint/).

![Writing a note](docs/images/write.png)

| Side by side | The tasks of all notes |
|:-:|:-:|
| ![Side by side](docs/images/panes.png) | ![Tasks](docs/images/tasks.png) |
| **Graph** | **Light theme** |
| ![Graph](docs/images/graph.png) | ![Light](docs/images/light.png) |

A PDF beside a note. What the note quotes is marked on the page:

![Reading a PDF](docs/images/paper.png)

On an Android phone:

| | | |
|:-:|:-:|:-:|
| ![Notes](docs/images/phone-notes.png) | ![A note](docs/images/phone-note.png) | ![Tasks](docs/images/phone-tasks.png) |

## Why Flint instead of Obsidian?

Both work on the same plain folder of Markdown files. Open your vault in Flint, keep Obsidian installed, and go back whenever you like: nothing has to be imported or exported.

| | Flint | Obsidian |
|:--|--:|--:|
| Start, until your notes are there | 0.15 s | 1.0 s |
| Memory | 51 MiB, 1 process | 268 MiB, 7 processes |
| Size on disk | 54 MiB | 363 MiB |

<sub>Measured in December 2026 with the same example notes, fresh settings and no plugins: Obsidian 1.16.2 with Electron 43 as packaged by Arch Linux, on a computer with 4 cores. Start is the median of three. Memory is that of all processes together, without the memory of the graphics card.</sub>

- **It is there at once.** Flint is one native program without a web browser inside.
- **Your own server for notes.** Any computer with Flint can keep a folder the same on all your others, encrypted on the way, without an account or a subscription. What two devices write into one note is joined.
- **Planning without plugins.** One page has the tasks of all notes, with due dates and tasks that come back, and a calendar leads to daily notes.
- **PDF files beside your notes.** One shortcut quotes selected text with a link to its page, and what you quoted is marked in the file.
- **Replace in all notes,** with a preview of every change and a way back.
- **A translucent window,** with adjustable opacity on every system, and blur on macOS and Linux. In Obsidian this exists only on macOS.
- **Quick capture.** `flint add` in a terminal, or a small window for a key of your desktop, writes a thought into today's note.
- **A long memory.** Older versions of every note stay, with the changes marked, and deleting, moving and renaming can be undone.
- **Private by design.** Opening a note never loads anything from the internet, not even the pictures it links to.

Stay with Obsidian if you need an app for the iPhone, community plugins, Canvas or Bases, or a program that many people have used for years: Flint is very young. [The full comparison](docs/How%20Obsidian%20works/Obsidian%20and%20Flint%20compared.md) goes through it feature by feature.

## Features

- **Live editor:** text is formatted while you type, and Markdown symbols appear only next to the cursor
- **Markdown:** tables, footnotes, highlights, callouts, comments, colored code, math, images and embeds
- **Properties:** lists, dates with a calendar, boxes to tick and links, right at the top of a note. Ctrl+; adds one and suggests what other notes use
- **Diagrams:** Mermaid blocks are drawn while you write them, in the colors of your theme
- **Tables:** edited in place, cell by cell, with columns that line themselves up
- **Checklists:** click a box and the file updates
- **Links:** `[[wikilinks]]` with suggestions, previews under the pointer, embeds, backlinks, and link updates when you rename or move notes, files and folders. Ctrl+Shift+N makes a section or selection a note of its own
- **Pictures and files:** paste a screenshot, drop a file, or drag a note into the text to link it. A click shows pictures and diagrams in the whole window
- **PDF:** read files in a tab beside your notes, find and copy text without its line breaks, link to a page, or show it in a note, on white or dark paper. Ctrl+Shift+9 quotes selected text in the note, and everything quoted is marked in the file, which itself is never changed
- **Workspace:** notes side by side, tabs you can drag and pin, and everything reopens where you left it. In narrow windows the side panels make room for the note
- **Map:** what the open note is connected with, always in sight in the right panel
- **Graph:** notes in the colors of their folders or tags, with readable names, previews, a filter that understands searches, and a view of what is around one note. Thousands of notes move smoothly
- **Finding things:** bookmarks, quick open, search in all notes with operators such as `tag:` and `line:`, live results in a `query` block of a note, find and replace, and an outline
- **Tags:** a tree of nested tags. Rename one, and every note follows
- **At home in a vault:** daily notes, templates and attachments use the folders and date formats set in Obsidian
- **Appearance:** light and dark themes with warm, cool or black pages, any accent color, the fonts you like, adjustable window opacity and blur
- **Writing:** type `/` for a menu of blocks and `:tada` for an emoji, paste web pages as Markdown, plus several cursors, folding, autosave and templates
- **Tasks:** one page with the tasks of all notes, by date or by note, with due dates (`@friday`) and tasks that come back (`@every 2 weeks`), in the notation of the Tasks plugin for Obsidian
- **Export:** a note as one web page with everything inside, as PDF, or copied with its formatting for mails and documents
- **Quick capture:** a small window for a key of your desktop, and commands for the terminal, that write into today's note
- **Sync:** the same notes on several computers and phones, through a server of your own, with or without a window
- **Days:** daily notes with a calendar that shows previews, and arrows from one day to the next

## Install

Everything is on [the page of the latest release](https://github.com/justwitchcraft/Flint/releases/latest):

| System | File |
|:--|:--|
| Windows 10 and 11 | `windows-x64-setup.exe`, or `arm64` for ARM processors. The `.zip` files need no installation |
| Android 8 and newer | `android.apk`, see [below](#on-android) |
| macOS 11 and newer | `macos-universal.dmg`, for Apple and Intel processors |
| Debian and Ubuntu | `.deb` |
| Other Linux | `linux-x86_64.tar.gz` or `linux-aarch64.tar.gz`. Unpack it and run `./install.sh` |

Flint is not signed with a paid certificate, so there is a warning at the first start. On Windows, choose *More info* and *Run anyway*. On a Mac, open Flint once, and then choose *Open Anyway* in *System Settings › Privacy & Security*.

To build it yourself, you need Rust and a C compiler. On Linux, `./install.sh` in this repository does that, installs to `~/.local/bin` and adds Flint to your app launcher. Elsewhere, `cargo build --release` makes the program.

```sh
flint "/path/to/notes"
```

Flint remembers the folder, so next time run `flint` alone. `flint README.md` opens a single note: in its vault if it belongs to one, and otherwise without making a vault of the folder it is in.

### On Android

Open the `.apk` file on the phone. Android asks whether the app you opened it with may install others, because Flint does not come from a store. Updates are installed in the same way and keep everything.

Then tap *Connect to my server* and type in the address and the key of [your server](#notes-on-several-devices). You can also start with an empty folder, or open one that is on the phone, such as a vault of Obsidian. For the last one, Android wants you to allow access to all files. Flint looks only into the folder that you choose.

The app has notes and folders, writing with the formatting shown, links and suggestions for them, search, tasks, today's note, pictures and older versions. Text can be shared to it from other apps, and a long press on its icon begins a note. Changes are sent when you leave the app and then about once an hour. Tables, formulas, diagrams and `query` blocks are shown as they are written, and PDF files are not shown.

### From the terminal

These work without opening a window, and one that is open shows the change at once:

```sh
flint add "Buy soil"               # a line in today's note
flint task "Call Ann @friday"      # a task with a due date
git log -1 --format=%B | flint add # whatever is piped in
flint today                        # opens today's note
```

A new daily note begins with its template, as in the app.

On Windows, the installer offers to set up the command `flint`. On a Mac, this does it:

```sh
sudo ln -s /Applications/Flint.app/Contents/MacOS/flint /usr/local/bin/flint
```

`flint capture` asks for a line or a task in a small window and is gone again after Enter. Bind it to a key of your desktop, and there is a place for a thought wherever you are. On niri, for example:

```kdl
Mod+N { spawn-sh "~/.local/bin/flint capture"; }
```

## Notes on several devices

One computer is the server, and the others keep a folder the same as the one there. In the settings (Ctrl+,) under *Sync*, let one be the server, and type the address and the key it shows into the other. Or in the terminal, where the server needs no screen:

```sh
flint serve ~/notes                    # on the server, shows its address and key
flint connect 192.168.1.20 ~/notes     # on another computer, asks for the key
flint sync                             # sends and receives now
```

[Notes on several devices](docs/Sync.md) explains how to start the server along with the computer, what happens when two devices change the same note, and how everything is protected.

## Spelling

Flint uses the Hunspell dictionaries of your system, all languages at once. If there are none yet, install the packages for yours: `hunspell-pl` and `hunspell-en_us` on Arch Linux, for example. The two files of a dictionary (`.aff` and `.dic`) can also be put into the folder `dictionaries` beside [the settings](#your-files), which is the way to do it on Windows and macOS.

## Shortcuts

All of them can be changed in the settings (Ctrl+,). On a Mac, use Cmd instead of Ctrl and Option instead of Alt. A few are different there, because Option writes letters: Cmd+J sets a due date, Cmd+Option+C copies with formatting, Cmd+Option+F replaces, and Cmd+[ and Cmd+] go back and forward.

| Keys | Action |
|:--|:--|
| Ctrl+P | All commands |
| Ctrl+O | Go to a note, heading, tag or command, or create a note |
| Ctrl+Shift+O | Go to a heading |
| Ctrl+N | New note |
| Ctrl+Shift+N | Move the selection or section to a new note |
| Ctrl+E | Switch between reading and writing |
| Ctrl+Shift+E | Show the Markdown source |
| Ctrl+\, Ctrl+Shift+\ | Open the note to the side, go to the next pane |
| Ctrl+T, Ctrl+W, Ctrl+Shift+T | New tab, close it, bring it back |
| Ctrl+G | Graph |
| Ctrl+F, Ctrl+H | Find, find and replace in the note |
| Ctrl+Shift+F | Search in all notes |
| Ctrl+Shift+D | Today's note |
| Ctrl+Shift+A | The tasks of all notes, and a place to add one |
| Ctrl+L | Create or check a task |
| Alt+D | Set the due date of a task |
| Ctrl+; | Add a property |
| Ctrl+1 to Ctrl+6 | Headings |
| Ctrl+B, Ctrl+I, Ctrl+K | Bold, italic, link |
| Ctrl+D | Select the next occurrence |
| Alt+Up, Alt+Down | Move lines |
| Alt+C | Copy with formatting, for other programs |
| Ctrl+Shift+V | Paste without formatting |
| Ctrl+=, Ctrl+- | Make everything larger or smaller |
| Ctrl+Shift+B | Bookmark the note |
| F2 | Rename |
| F7 | Correct the next misspelled word |
| Alt+Left, Alt+Right | Back, forward |

Click a link to follow it. Ctrl+click opens it in a new tab.

## Your files

- Changes by other programs appear at once, so Flint can be used next to Obsidian or a sync client.
- Saves are atomic. If another program changed the same note while you were writing, both changes are joined. Where both changed the same words, that version is kept as a separate note.
- Deleted notes move to `.trash` inside the folder and can be put back. Deleting, moving and renaming can be undone.
- Older versions of notes are kept outside of the folder, as plain Markdown files. Turn this off in the settings if you do not want copies there. Deleting a note for good removes its versions too.
- Flint never writes to `.obsidian`. Its own files are in these places:

  | | Settings | Older versions, and what was open |
  |:--|:--|:--|
  | Linux | `~/.config/flint` | `~/.local/state/flint` |
  | macOS | `~/Library/Application Support/flint` | `state` in the same folder |
  | Windows | `%APPDATA%\flint` | `%LOCALAPPDATA%\flint` |

- Opening a note never loads anything from the internet. Remote images appear as links. Flint only connects to a server that you have set up yourself.

## Not supported

Background blur does not exist on Windows. On Linux it depends on the desktop: it works where `ext-background-effect` or the KDE blur protocol is available, such as niri 26.04 and Plasma.

On a Mac, a double click on a note in the Finder cannot open it in Flint yet. Open its folder in Flint instead.

There are no plugins, canvas or bases, and there is no app for the iPhone. See [the comparison](docs/How%20Obsidian%20works/Obsidian%20and%20Flint%20compared.md).

## Development

```sh
cargo test
FLINT_SHOTS=/tmp cargo test every_view   # writes screenshots
FLINT_SHOTS=docs/images cargo test readme -- --ignored   # those above
cargo clippy --all-targets -- -D warnings
```

`android/build.sh` builds the app for phones. It needs a JDK, and the Android SDK with its NDK.

Every push is checked on Linux, macOS, Windows and for Android. To publish a release, set the version in `Cargo.toml` and `CHANGELOG.md` and push a tag such as `v0.1.0`: GitHub builds all files with the scripts in `packaging/`, tries them, and puts them on the page of the release.

The website is `docs/index.html`, one file without scripts or styles from other places. GitHub Pages serves the folder `docs/` as it is on `main`.

| File | Role |
|:--|:--|
| `src/vault.rs` | Index and file operations |
| `src/md.rs` | Links, tags, headings, tasks and properties |
| `src/buffer.rs` | Text with undo and several cursors |
| `src/edit/` | The editor: blocks, inline formatting, layout, commands and input |
| `src/images.rs` | Pictures, read in the background |
| `src/pdf.rs` | Pages of PDF files, their text and their links |
| `src/theme.rs`, `src/fonts.rs` | Colors, and the fonts that can be chosen |
| `src/render.rs` | What clicks on links ask for |
| `src/math.rs` | Typeset formulas |
| `src/diagram.rs`, `src/svg.rs` | Mermaid diagrams, and drawings in SVG |
| `src/tasks.rs`, `src/repeat.rs` | Tasks of all notes, their dates, and how often they come back |
| `src/search.rs` | Search in all notes, its query language and snippets |
| `src/export.rs`, `src/share.rs` | Notes for other programs: web pages, PDF and formatted text |
| `src/html.rs`, `src/clip.rs` | Formatted text from other programs, and the clipboard |
| `src/system.rs` | Opening files with other applications |
| `src/names.rs`, `src/moves.rs` | Where links lead, and changes to files that can be undone |
| `src/obsidian.rs`, `src/date.rs` | Folders and date formats set in Obsidian |
| `src/find.rs` | Matching text, loosely or by regular expression |
| `src/merge.rs` | Joining what was written into a note in two places |
| `src/sync/` | Keeping a folder the same on several devices: the server, the devices, and what they say to each other |
| `src/spell.rs` | Dictionaries, and corrections for misspelled words |
| `src/graph/` | What is in the graph, how it finds its shape, and drawing it |
| `src/workspace.rs` | Open notes, tabs, panes and saving |
| `src/app.rs`, `src/ui/` | Commands and interface |
| `android/core/` | What the phone app does, with the files above that need no window |
| `android/java/` | The screens of the phone app |

Flint is an independent project and is not affiliated with Obsidian. It bundles the Inter and Lora typefaces and, for formulas, those of KaTeX, all under the SIL Open Font License ([Inter](assets/fonts/Inter-OFL.txt), [Lora](assets/fonts/Lora-OFL.txt), [KaTeX](assets/fonts/KaTeX-OFL.txt)). Emoji are drawn with [Twemoji](https://github.com/twitter/twemoji), © Twitter, Inc and other contributors, licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), in the [font made by Mozilla](https://github.com/mozilla/twemoji-colr) ([license](assets/fonts/Twemoji-LICENSE.md)). PDF files are drawn by [hayro](https://github.com/LaurenzV/hayro), which brings the standard fonts of [PDFium](assets/fonts/PDFium-LICENSE.txt), © 2014 PDFium Authors, and [character maps](assets/fonts/Adobe-cmaps-LICENSE.txt), © 1990-2023 Adobe, both under BSD licenses.
