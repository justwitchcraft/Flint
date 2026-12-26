//! Takes notes to other programs: as web pages, to the printer and through the clipboard.

use crate::app::{App, Offer, Outcome};
use crate::clip;
use crate::edit::blocks::Role;
use crate::edit::{Doc, ops};
use crate::export::{Draft, Export, For};
use crate::system;
use crate::vault::{name, stem};
use eframe::egui::Context;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::{fs, io};

/// The page for the printer. There is only one, which the next one replaces.
const PRINTED: &str = "print.html";

/// Writes a page where the user wants to have it. Returns the name it got.
fn save_page(to: &Path, draft: Draft) -> io::Result<PathBuf> {
    let mut path = to.to_owned();
    let is_page = |e: &OsStr| ["html", "htm"].iter().any(|x| e.eq_ignore_ascii_case(x));
    if !path.extension().is_some_and(is_page) {
        // The dialog only asked about the name without the ending, so nothing may be replaced.
        let name = name(to);
        let names = (1..).map(|n| match n {
            1 => format!("{name}.html"),
            n => format!("{name} {n}.html"),
        });
        path = names.map(|n| to.with_file_name(n)).find(|p| !p.exists()).unwrap_or(path);
    }
    fs::write(&path, draft.finish())?;
    Ok(path)
}

impl App {
    /// Reads a note, or some Markdown that was selected in it, to write it in another form.
    pub fn draft(&self, path: &Path, what: For, part: Option<&str>) -> Option<Draft> {
        let vault = self.vault.as_ref()?;
        let fonts = [self.config.text_font.as_str(), self.config.code_font.as_str()];
        let export = Export { vault, what, accent: self.config.accent, fonts };
        let read;
        let doc = match self.files.get(path) {
            Some(file) => &file.doc,
            None => {
                read = Doc::new(vault.notes.get(path)?.text.clone());
                &read
            }
        };
        let Some(part) = part else { return Some(export.draft(path, doc)) };
        // Links may need addresses that are written further down.
        let lines = doc.model().lines.iter().filter(|l| l.role == Role::Definition);
        let all: String = lines.map(|l| format!("\n{}", &doc.text()[l.range()])).collect();
        let gap = if all.is_empty() { "" } else { "\n" };
        Some(export.draft(path, &Doc::new(format!("{part}{gap}{all}"))))
    }

    /// Hands a note over to something else. This goes on in the background.
    pub fn share(&mut self, path: &Path, what: For, ctx: &Context) {
        let Some(draft) = self.draft(path, what, None) else { return };
        match what {
            For::Page => {
                let name = format!("{}.html", stem(path));
                self.pick(ctx, move |dialog| {
                    let dialog = dialog.set_title("Export as a web page").set_file_name(name);
                    let to = dialog.add_filter("Web page", &["html", "htm"]).save_file();
                    Outcome::Page(to.map(|to| save_page(&to, draft)))
                });
            }
            For::Print => {
                let Some(dir) = self.paths.state.clone() else { return };
                self.later(ctx, move || {
                    let page = dir.join(PRINTED);
                    let made = fs::create_dir_all(&dir);
                    let written = made.and_then(|()| fs::write(&page, draft.finish()));
                    Outcome::Print(written.map(|()| page))
                });
            }
            For::Paste => {
                let text = match self.files.get(path) {
                    Some(file) => Some(file.doc.text().to_owned()),
                    None => self.vault.as_ref().and_then(|v| Some(v.notes.get(path)?.text.clone())),
                };
                let text = text.unwrap_or_default();
                let said = format!("Copied \u{201c}{}\u{201d} with its formatting", stem(path));
                self.later(ctx, move || Outcome::Copy { html: draft.finish(), text, said });
            }
        }
    }

    /// Copies what is selected so that other programs keep the formatting, or else the whole note.
    pub fn copy_formatted(&mut self, ctx: &Context) {
        let Some(path) = self.current().map(Path::to_owned) else { return };
        let Some((tab, file)) = self.front() else { return };
        if tab.view.sels.iter().all(|s| s.is_empty()) {
            return self.share(&path, For::Paste, ctx);
        }
        let text = ops::copy(&file.doc.note(), &tab.view.sels).0;
        let Some(draft) = self.draft(&path, For::Paste, Some(&text)) else { return };
        let said = "Copied with formatting".to_owned();
        self.later(ctx, move || Outcome::Copy { html: draft.finish(), text, said });
    }

    /// Goes on with what was made in the background.
    pub fn shared(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Page(Some(page)) => {
                if let Some(page) = self.check("Could not write the page", page) {
                    self.say(format!("Exported as {}", name(&page)));
                    self.offer(Offer::Open(page));
                }
            }
            Outcome::Print(page) => {
                let opened = page.and_then(|p| system::browse(&p));
                if self.check("Could not print", opened).is_some() {
                    self.say("The browser asks how to print it");
                }
            }
            Outcome::Copy { html, text, said } => {
                let done = clip::put(html, text);
                self.say(if done { said } else { "Could not reach the clipboard".to_owned() });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::vault;

    #[test]
    fn a_page_never_replaces_what_nobody_asked_about() {
        let (dir, vault) = vault("save-page", &[("A.md", "a")]);
        let export = Export { vault: &vault, what: For::Page, accent: [1, 2, 3], fonts: ["", ""] };
        let save = |to: &str| {
            let draft = export.draft(Path::new("A.md"), &Doc::new("a".to_owned()));
            name(&save_page(&dir.0.join(to), draft).unwrap())
        };
        // The dialog has asked about this name.
        assert_eq!([save("a.html"), save("a.html"), save("b.HTM")], ["a.html", "a.html", "b.HTM"]);
        assert_eq!(
            [save("a"), save("v1.2"), save("v1.2")],
            ["a 2.html", "v1.2.html", "v1.2 2.html"]
        );
        assert!(fs::read_to_string(dir.0.join("v1.2 2.html")).unwrap().contains("<p>a</p>"));
    }
}
