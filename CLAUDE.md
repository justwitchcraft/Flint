# Flint: working agreement

Flint is a minimalist, local-first Markdown notes app written in Rust (egui/eframe).
It opens a plain folder of `.md` files, including existing Obsidian vaults.

## Rules for every change

1. **Every change is documented by a commit.** One logical change per commit; never batch unrelated work.
2. **Push to `main` right after committing.** `git push origin main`. No long-lived branches.
3. **Everything is in English**: code, comments, commits, docs, UI strings.
4. Commit messages: imperative subject under 72 characters, then a body saying what changed and why.
5. Add user-visible changes to `CHANGELOG.md` in the same commit.
6. Before committing, run `cargo fmt`, `cargo clippy --all-targets -- -D warnings` and `cargo test`.
7. Never commit personal notes, vault contents, secrets or absolute home paths.

## Design rules

- Files on disk are the source of truth. Never write to `.obsidian/`, and never rewrite a note the user did not edit.
- Flint has its own name, icon, palette and layout. Do not copy another app's artwork, themes or documentation text.
- Keep the UI quiet: few borders, generous spacing, one accent color.
