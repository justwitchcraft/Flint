//! Drives the editor without a window.

use super::doc::Doc;
use super::*;
use crate::buffer::Sel;
use crate::images::Images;
use crate::render::{Action, Dest};
use crate::spell::Spelling;
use crate::theme::{self, Palette};
use crate::vault::Vault;
use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Id, Key, Modifiers, PointerButton, Pos2, Ui, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct Pad {
    doc: Doc,
    view: View,
    look: Look,
    vault: Vault,
    images: Images,
    palette: Palette,
    actions: Vec<Action>,
    ready: bool,
    spelling: Option<Spelling>,
    dir: PathBuf,
}

impl Drop for Pad {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn draw(ui: &mut Ui, pad: &mut Pad) {
    if !std::mem::replace(&mut pad.ready, true) {
        theme::install_fonts(ui.ctx(), "", "");
        theme::apply(ui.ctx(), &pad.palette);
        return; // Fonts become available on the next frame.
    }
    ui.painter().rect_filled(ui.max_rect(), 0, pad.palette.page);
    let mut env = Env {
        vault: &pad.vault,
        images: &mut pad.images,
        palette: &pad.palette,
        size: 16.0,
        line_width: 720.0,
        note: Path::new("A.md"),
        look: pad.look,
        revision: 0,
        notes: 0,
        depth: 0,
        ticking: crate::tasks::Ticking {
            today: chrono::NaiveDate::from_ymd_opt(2026, 12, 26).unwrap(),
            dated: false,
        },
        spelling: pad.spelling.as_ref(),
    };
    let out = pad.view.show(ui, &mut pad.doc, &mut env, |ui| _ = ui.label("Title"));
    pad.actions.extend(out.actions);
}

fn pad(name: &str, text: &str, look: Look) -> Harness<'static, Pad> {
    pad_with(name, text, look, true, vec2(900.0, 700.0))
}

fn pad_with(
    name: &str,
    text: &str,
    look: Look,
    dark: bool,
    size: eframe::egui::Vec2,
) -> Harness<'static, Pad> {
    let dir = crate::system::real(&std::env::temp_dir())
        .unwrap()
        .join(format!("flint-pad-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("A.md"), text).unwrap();
    std::fs::write(dir.join("Garden.md"), "# Beds\nTomatoes and **basil**.").unwrap();
    let pixels = image::RgbImage::from_fn(300, 160, |x, y| {
        image::Rgb([90 + (x / 4) as u8, 80 + (y / 2) as u8, 170])
    });
    pixels.save(dir.join("photo.png")).unwrap();
    std::fs::write(dir.join("broken.png"), "This is not a picture").unwrap();
    let doc = Doc::new(text.to_owned());
    let mut view = View::new(Id::unique("pad"), &doc);
    view.fold_marked(&doc);
    let pad = Pad {
        doc,
        view,
        look,
        vault: Vault::open(&dir).unwrap(),
        images: Images::default(),
        palette: Palette::new(dark, theme::ACCENTS[0].1, 1.0, Default::default()),
        actions: Vec::new(),
        ready: false,
        spelling: None,
        dir,
    };
    let mut h =
        Harness::builder().with_size(size).with_step_dt(1.0 / 60.0).build_ui_state(draw, pad);
    h.run_steps(4);
    h
}

fn focus(h: &mut Harness<'static, Pad>, at: usize) {
    let id = h.state().view.id;
    h.ctx.memory_mut(|m| m.request_focus(id));
    let pad = h.state_mut();
    pad.view.sels = vec![Sel::at(at)];
    h.run_steps(2);
}

fn shot(h: &mut Harness<'static, Pad>, name: &str) {
    if let Some(dir) = std::env::var_os("FLINT_SHOTS") {
        h.render().unwrap().save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
    }
}

fn typed(h: &mut Harness<'static, Pad>, s: &str) {
    for c in s.chars() {
        match c {
            '\n' => h.key_press(Key::Enter),
            c => h.event(Event::Text(c.to_string())),
        }
        h.run_steps(1);
    }
}

const TOUR: &str = include_str!("../../tests/tour.md");

#[test]
fn everything_is_drawn() {
    let tall = vec2(900.0, 2300.0);
    let mut h = pad_with("tour", TOUR, Look::Live, true, tall);
    h.run_steps(6);
    shot(&mut h, "live-dark");
    let at = TOUR.find("bold").unwrap();
    focus(&mut h, at);
    shot(&mut h, "live-cursor");
    let mut h = pad_with("tour-light", TOUR, Look::Read, false, tall);
    h.run_steps(6);
    shot(&mut h, "read-light");
    let mut h = pad_with("tour-source", TOUR, Look::Source, true, tall);
    h.run_steps(6);
    shot(&mut h, "source-dark");
}

#[test]
fn typing_builds_a_note() {
    let mut h = pad("type", "", Look::Live);
    focus(&mut h, 0);
    typed(&mut h, "# Plan\n\n- [ ] one\ntwo\n\nafter **bold** text");
    let want = "# Plan\n\n- [ ] one\n- [ ] two\nafter **bold** text";
    assert_eq!(h.state().doc.text(), want);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(2);
    assert_ne!(h.state().doc.text(), want);
}

#[test]
fn checkboxes_can_be_clicked_without_moving_the_cursor() {
    let mut h = pad("check", "- [ ] a\n- [x] b", Look::Read);
    let boxes: Vec<_> = h.get_all_by_role(Role::CheckBox).collect();
    assert_eq!(boxes.len(), 2);
    boxes[0].click();
    h.run_steps(3);
    assert_eq!(h.state().doc.text(), "- [x] a\n- [x] b");
    assert_eq!(h.state().view.sels, [Sel::at(0)]);
}

/// Finds a position of the note on the screen.
fn find(h: &mut Harness<'static, Pad>, at: usize) -> Pos2 {
    h.state_mut().view.probe.0 = at;
    h.run_steps(1);
    h.state().view.probe.1.center()
}

fn button(h: &mut Harness<'static, Pad>, pos: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event(Event::PointerMoved(pos));
    let button = PointerButton::Primary;
    h.event_modifiers(Event::PointerButton { pos, button, pressed, modifiers }, modifiers);
    h.run_steps(1);
}

fn click(h: &mut Harness<'static, Pad>, pos: Pos2, modifiers: Modifiers) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    button(h, pos, true, modifiers);
    button(h, pos, false, modifiers);
    h.run_steps(1);
}

fn wait(h: &mut Harness<'static, Pad>) {
    h.run_steps(40); // Long enough for a click not to count as a double click.
}

#[test]
fn the_mouse_places_and_selects() {
    let text = "alpha beta gamma\n\nsecond line";
    let mut h = pad("mouse", text, Look::Live);
    let at = find(&mut h, 8);
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(h.state().view.sels, [Sel::at(8)]);
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(h.state().view.sels, [Sel::new(6, 10)], "double click");
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(h.state().view.sels, [Sel::new(0, 16)], "triple click");
    wait(&mut h);
    click(&mut h, at, Modifiers::NONE);
    let end = find(&mut h, 25);
    click(&mut h, end, Modifiers::SHIFT);
    assert_eq!(h.state().view.sels, [Sel::new(8, 25)]);
    wait(&mut h);
    click(&mut h, at, Modifiers::NONE);
    click(&mut h, end, Modifiers::ALT);
    assert_eq!(h.state().view.sels, [Sel::at(8), Sel::at(25)]);
    typed(&mut h, "!");
    assert_eq!(h.state().doc.text(), "alpha be!ta gamma\n\nsecond !line");
    // Dragging, also when the pointer ends up below the text.
    wait(&mut h);
    let from = find(&mut h, 6);
    button(&mut h, from, true, Modifiers::NONE);
    h.event(Event::PointerMoved(from + vec2(30.0, 300.0)));
    h.run_steps(2);
    button(&mut h, from + vec2(30.0, 300.0), false, Modifiers::NONE);
    let end = h.state().doc.len();
    assert_eq!(h.state().view.sels, [Sel::new(6, end)]);
}

#[test]
fn selected_text_moves_with_the_mouse() {
    let text = "alpha beta gamma\n\nsecond line";
    let mut h = pad("carry", text, Look::Live);
    let doc = |h: &Harness<'static, Pad>| h.state().doc.text().to_owned();
    let carry = |h: &mut Harness<'static, Pad>, m: Modifiers| {
        wait(h);
        h.state_mut().view.sels = vec![Sel::new(6, 10)];
        let (from, to) = (find(h, 8), find(h, 24));
        button(h, from, true, m);
        h.event(Event::PointerMoved(to));
        h.run_steps(2);
        to
    };
    let to = carry(&mut h, Modifiers::NONE);
    assert_eq!(h.state().view.sels, [Sel::new(6, 10)], "it stays selected on its way");
    button(&mut h, to, false, Modifiers::NONE);
    assert_eq!(doc(&h), "alpha gamma\n\nsecond beta line");
    assert_eq!(h.state().view.sels, [Sel::new(20, 24)]);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(2);
    assert_eq!(doc(&h), text, "it is one step to undo");
    let to = carry(&mut h, Modifiers::COMMAND);
    button(&mut h, to, false, Modifiers::COMMAND);
    assert_eq!(doc(&h), "alpha beta gamma\n\nsecond beta line", "Ctrl copies");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(2);
    // Escape leaves everything where it was.
    let to = carry(&mut h, Modifiers::NONE);
    h.key_press(Key::Escape);
    h.run_steps(1);
    button(&mut h, to, false, Modifiers::NONE);
    assert_eq!(doc(&h), text);
    // A click without a movement places the cursor, and next to the selection a new one begins.
    wait(&mut h);
    let at = find(&mut h, 8);
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(h.state().view.sels, [Sel::at(8)]);
    h.state_mut().view.sels = vec![Sel::new(6, 16)];
    let (from, to) = (find(&mut h, 16) + vec2(80.0, 0.0), find(&mut h, 11));
    wait(&mut h);
    button(&mut h, from, true, Modifiers::NONE);
    h.event(Event::PointerMoved(to));
    h.run_steps(2);
    button(&mut h, to, false, Modifiers::NONE);
    assert_eq!((doc(&h).as_str(), &h.state().view.sels[..]), (text, &[Sel::new(16, 11)][..]));
}

#[test]
fn the_middle_button_inserts_what_is_selected() {
    let mut h = pad("middle", "alpha beta gamma", Look::Live);
    focus(&mut h, 6);
    h.key_press_modifiers(Modifiers::SHIFT | Modifiers::COMMAND, Key::ArrowRight);
    h.run_steps(2);
    let sels = h.state().view.sels.clone();
    assert!(!sels[0].is_empty() && h.state().view.offered == sels, "the keyboard does it as well");
    let pos = find(&mut h, 16);
    h.event(Event::PointerMoved(pos));
    h.event(Event::MiddleClickPaste { pos, text: " beta".into() });
    h.run_steps(2);
    assert_eq!(h.state().doc.text(), "alpha beta gamma beta");
}

#[test]
fn links_open_until_the_cursor_is_in_them() {
    let text = "see [[Garden]] and #tag here";
    let mut h = pad("links", text, Look::Live);
    let link = find(&mut h, 9);
    click(&mut h, link, Modifiers::NONE);
    let garden = Dest::Note { target: "Garden".into(), heading: None };
    let open = |new_tab| Action::Open { dest: garden.clone(), new_tab };
    assert_eq!(h.state().actions, [open(false)]);
    assert_eq!(h.state().view.sels, [Sel::at(0)], "the cursor stays where it was");
    wait(&mut h);
    click(&mut h, link, Modifiers::COMMAND);
    assert_eq!(h.state().actions[1..], [open(true)]);
    // With the cursor in the link its symbols are visible, and clicks are for editing.
    focus(&mut h, 8);
    wait(&mut h);
    let link = find(&mut h, 10);
    click(&mut h, link, Modifiers::NONE);
    assert_eq!((h.state().actions.len(), h.state().view.sels[0]), (2, Sel::at(10)));
    let tag = find(&mut h, 21);
    click(&mut h, tag, Modifiers::NONE);
    assert_eq!((h.state().actions.len(), h.state().view.sels[0]), (2, Sel::at(21)));
    wait(&mut h);
    let tag = find(&mut h, 21);
    click(&mut h, tag, Modifiers::COMMAND);
    assert_eq!(h.state().actions.len(), 3);
}

#[test]
fn sections_fold_and_the_cursor_skips_them() {
    let text = "# One\ninside\nmore\n# Two\nend";
    let mut h = pad("fold", text, Look::Live);
    focus(&mut h, 5);
    let hidden = find(&mut h, 8).y;
    let below = find(&mut h, text.find("Two").unwrap()).y;
    let title = find(&mut h, 3);
    h.event(Event::PointerMoved(title));
    h.run_steps(2);
    h.get_all_by_label("Fold").next().unwrap().click();
    h.run_steps(3);
    assert!(find(&mut h, text.find("Two").unwrap()).y < below - 20.0);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    let two = text.find("# Two").unwrap();
    assert!(h.state().view.sels[0].head > two, "{:?}", h.state().view.sels);
    h.key_press(Key::Home);
    h.run_steps(1);
    h.key_press(Key::ArrowLeft);
    h.run_steps(2);
    assert_eq!(h.state().view.sels, [Sel::at(5)]);
    // Going to a hidden place opens the section again.
    let pad = h.state_mut();
    pad.view.select(&pad.doc, 8..8);
    h.run_steps(30);
    assert!(h.state().view.folds.is_empty());
    assert!((find(&mut h, 8).y - hidden).abs() < 1.0);
}

#[test]
fn tables_are_edited_by_cell() {
    let text = "Top\n\n| a | b |\n| --- | --- |\n| 1 | 2 |";
    let mut h = pad("table", text, Look::Live);
    let at = find(&mut h, text.find('1').unwrap() + 1);
    click(&mut h, at, Modifiers::NONE);
    typed(&mut h, "0|");
    h.key_press(Key::Tab);
    h.run_steps(1);
    typed(&mut h, "x");
    h.key_press(Key::Tab);
    h.run_steps(1);
    typed(&mut h, "new");
    h.key_press(Key::ArrowUp);
    h.run_steps(1);
    let text = h.state().doc.text().to_owned();
    assert_eq!(h.state().view.sels[0].head, text.find("10").unwrap() + 4);
    h.key_press(Key::ArrowUp);
    h.run_steps(1);
    let head = h.state().view.sels[0].head;
    assert!((5..10).contains(&head), "the ruling line is skipped, but got {head}");
    // Out of the table, which is then lined up in the file.
    h.key_press(Key::ArrowUp);
    h.run_steps(2);
    let want = "Top\n\n| a    | b   |\n| ---- | --- |\n| 10\\| | 2x  |\n| new  |     |";
    assert_eq!(h.state().doc.text(), want);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(1);
    assert!(!h.state().doc.text().contains("new"), "one undo takes back both");
}

#[test]
fn moving_right_visits_every_visible_place_once() {
    let mut h = pad("walk", TOUR, Look::Live);
    let start = TOUR.find("# Everything").unwrap() + 2;
    focus(&mut h, start);
    let mut last = start;
    for _ in 0..TOUR.len() {
        h.key_press(Key::ArrowRight);
        h.run_steps(1);
        let now = h.state().view.sels[0].head;
        assert!(now >= last, "went back from {last} to {now}");
        if now == last {
            break;
        }
        last = now;
    }
    assert_eq!(last, TOUR.len());
    for _ in 0..TOUR.len() {
        h.key_press(Key::ArrowLeft);
        h.run_steps(1);
        let now = h.state().view.sels[0].head;
        assert!(now <= last);
        if now == last {
            break;
        }
        last = now;
    }
    assert!(last < start);
}

#[test]
fn the_view_follows_the_cursor_and_nothing_else() {
    let text: String = (0..300).map(|i| format!("Line {i} of **many**\n")).collect();
    let mut h = pad("scroll", &text, Look::Live);
    focus(&mut h, 0);
    let visible = |h: &mut Harness<'static, Pad>| {
        let head = h.state().view.sels[0].head;
        let y = find(h, head).y;
        (10.0..690.0).contains(&y)
    };
    for _ in 0..60 {
        h.key_press(Key::ArrowDown);
        h.run_steps(1);
    }
    assert!(visible(&mut h));
    // Moving within the visible part must not scroll.
    let line = text.find("Line 50").unwrap();
    let before = find(&mut h, line).y;
    for _ in 0..5 {
        h.key_press(Key::ArrowUp);
        h.run_steps(1);
    }
    assert_eq!(find(&mut h, line).y, before);
    h.key_press_modifiers(Modifiers::COMMAND, Key::End);
    h.run_steps(3);
    assert!(visible(&mut h));
    // The wheel scrolls away from the cursor, and typing comes back to it.
    let phase = eframe::egui::TouchPhase::Move;
    for _ in 0..5 {
        h.event(Event::PointerMoved(Pos2::new(400.0, 300.0)));
        h.event(Event::MouseWheel {
            unit: eframe::egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 900.0),
            phase,
            source: eframe::egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        });
        h.run_steps(20);
    }
    assert!(!visible(&mut h));
    typed(&mut h, "x");
    h.run_steps(2);
    assert!(visible(&mut h));
}

#[test]
fn random_input_never_breaks_anything() {
    use crate::buffer::tests::Rng;
    let mut rng = Rng(99);
    let mut h = pad("monkey", TOUR, Look::Live);
    let keys = [
        Key::ArrowUp,
        Key::ArrowDown,
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::Home,
        Key::End,
        Key::PageUp,
        Key::PageDown,
        Key::Enter,
        Key::Backspace,
        Key::Delete,
        Key::Tab,
        Key::Escape,
        Key::Z,
    ];
    let words =
        ["a", " ", "**", "[[", "]]", "|", "`", "#", "- ", "> ", "\u{17c}", "$", "---", "[ ]"];
    let ways = [
        Modifiers::NONE,
        Modifiers::NONE,
        Modifiers::SHIFT,
        Modifiers::COMMAND,
        Modifiers::ALT | Modifiers::COMMAND,
    ];
    for step in 0..2500 {
        let m = ways[rng.below(ways.len())];
        match rng.below(10) {
            0..=4 => h.key_press_modifiers(m, keys[rng.below(keys.len())]),
            5..=7 => h.event(Event::Text(words[rng.below(words.len())].into())),
            8 => {
                let pos = Pos2::new(rng.below(900) as f32, rng.below(700) as f32);
                let m = [Modifiers::NONE, Modifiers::ALT, Modifiers::SHIFT][rng.below(3)];
                button(&mut h, pos, true, m);
                if rng.below(2) == 0 {
                    h.event(Event::PointerMoved(pos + vec2(60.0, 40.0)));
                    h.run_steps(1);
                }
                button(&mut h, pos + vec2(60.0, 40.0), false, m);
            }
            _ => {
                h.event(Event::Copy);
                h.event(Event::Paste("one\n- two\nthree".into()));
            }
        }
        h.run_steps(1);
        if step % 50 == 0 {
            let pad = h.state_mut();
            pad.look = [Look::Live, Look::Live, Look::Source, Look::Read][rng.below(4)];
            let line = rng.below(pad.doc.model().lines.len());
            pad.view.toggle_fold(&pad.doc, line);
            let id = pad.view.id;
            h.ctx.memory_mut(|m| m.request_focus(id));
        }
        let pad = h.state();
        let ok = |s: &Sel| pad.doc.text().is_char_boundary(s.head) && s.end() <= pad.doc.len();
        assert!(pad.view.sels.iter().all(ok), "step {step}");
    }
}

/// Prints how long common actions take in a very long note.
#[test]
#[ignore = "measures time"]
fn large_note_timing() {
    // Every copy is a little different, so nothing can be reused.
    let text: String = (0..100).map(|i| TOUR.replace("a", &format!("a{i}"))).collect();
    let text = text.replace("---\ntit", "text\ntit");
    let lines = text.lines().count();
    let begun = Instant::now();
    let doc = Doc::new(text.clone());
    println!("{lines} lines, {} kB: scan {:?}", text.len() / 1024, begun.elapsed());
    drop(doc);
    let mut h = pad("large", &text, Look::Live);
    let time = |what: &str,
                h: &mut Harness<'static, Pad>,
                f: &mut dyn FnMut(&mut Harness<'static, Pad>, usize)| {
        let mut worst = Duration::ZERO;
        let begun = Instant::now();
        for i in 0..20 {
            let one = Instant::now();
            f(h, i);
            worst = worst.max(one.elapsed());
        }
        println!("{what}: {:?} on average, {worst:?} at worst", begun.elapsed() / 20);
    };
    time("first frames", &mut h, &mut |h, _| h.run_steps(1));
    for _ in 0..400 {
        h.run_steps(1);
    }
    time("idle frame", &mut h, &mut |h, _| h.run_steps(1));
    let middle = text.len() / 2;
    let at = text[..middle].rfind("Pla").unwrap() + 5;
    focus(&mut h, at);
    time("typing", &mut h, &mut |h, _| typed(h, "a"));
    time("new line", &mut h, &mut |h, _| typed(h, "\n"));
    time("moving down", &mut h, &mut |h, _| {
        h.key_press(Key::ArrowDown);
        h.run_steps(1);
    });
    time("jumping", &mut h, &mut |h, i| {
        let at = (i * 7919 * 31) % text.len();
        let pad = h.state_mut();
        let at = text.ceil_char_boundary(at);
        pad.view.select(&pad.doc, at..at);
        h.run_steps(1);
    });
}

const FORMULAS: &str = r"Euler wrote $e^{i\pi} + 1 = 0$, and $x$ is $\frac{a}{b}$ or $\sqrt{x^2 + y^2}$ of it. A sum $\displaystyle\sum_{i=0}^{n} i^2$ needs more room, and so does a matrix $\begin{pmatrix} a & b \\ c & d \end{pmatrix}$ in the middle of a sentence that goes on for a while.

- [ ] item with $\alpha \to \beta$
- **bold** $v = \frac{\Delta s}{\Delta t}$

$$
\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}
$$

Text $\text{prędkość światła} = c$, $\text{ŁĄKA}_{\text{gęś}} = \textbf{łąka}$, $\text{скорость}$ and a mistake $\frac{a$ here.

$$\begin{aligned} (a+b)^2 &= a^2 + 2ab + b^2 \\ &\ge \color{red}{4ab} \end{aligned} \tag{1}$$

| Name | Formula |
|---|---|
| Area | $A = \pi r^2$ |

> [!tip] Inside
> $$
> \hat{f}(\xi) = \int f(x)\, e^{-2\pi i x \xi}\,dx
> $$

$$
\nonsense{x}
$$

End";

#[test]
fn formulas_are_drawn_and_can_be_edited() {
    let mut h = pad_with("math", FORMULAS, Look::Live, true, vec2(900.0, 900.0));
    h.run_steps(4);
    shot(&mut h, "math-dark");
    let mut light = pad_with("math-light", FORMULAS, Look::Read, false, vec2(900.0, 900.0));
    light.run_steps(4);
    shot(&mut light, "math-light");
    // Inside of a formula, its source is there and the result floats next to it.
    let at = FORMULAS.find("frac{a}{b}").unwrap();
    focus(&mut h, at);
    typed(&mut h, "d");
    shot(&mut h, "math-draft");
    let block = FORMULAS.find("e^{-x^2}").unwrap() + 1;
    focus(&mut h, block);
    typed(&mut h, "2");
    shot(&mut h, "math-block");
    typed(&mut h, "{");
    shot(&mut h, "math-mistake");
}

#[test]
fn moving_through_a_formula_block() {
    let text = "a\n\n$$\nx\n$$\n\nb";
    let mut h = pad("math-move", text, Look::Live);
    let walk = |h: &mut Harness<'static, Pad>, from: usize, key: Key, n: usize| -> Vec<usize> {
        focus(h, from);
        (0..n)
            .map(|_| {
                h.key_press(key);
                h.run_steps(2);
                h.state().view.sels[0].head
            })
            .collect()
    };
    assert_eq!(walk(&mut h, 0, Key::ArrowDown, 6), [2, 5, 6, 8, 11, 12]);
    assert_eq!(walk(&mut h, text.len(), Key::ArrowUp, 6), [11, 10, 6, 3, 2, 0]);
    let all: Vec<usize> = (2..13).collect();
    assert_eq!(walk(&mut h, 1, Key::ArrowRight, 11), all);
    let back: Vec<usize> = (0..12).rev().collect();
    assert_eq!(walk(&mut h, 12, Key::ArrowLeft, 12), back);
}

const FLOW: &str = "flowchart LR
    A[Idea] --> B{Worth it?}
    B -->|Yes| C(Write it down)
    B -->|No| D[Forget it]
    C --> E[(Vault)]
    subgraph Later
        E --> F([Read again 🎉])
        F -.-> C
    end";

const TALK: &str = "sequenceDiagram
    participant U as User
    participant F as Flint
    participant D as Disk
    U->>F: types a word
    F-->>U: shows it at once
    Note over F: waits a second
    F->>+D: saves the note
    alt it worked
        D-->>F: ok
    else disk is full
        D-->>-F: error
    end";

/// Diagrams with everything that has a color of its own.
const DIAGRAMS: [(&str, &str); 16] = [
    (
        "own",
        "flowchart LR\n A[Pink] --> B[Dark]:::own --> C{Plain}\n style A fill:#f9f,stroke:#333\n classDef own fill:#222,stroke:#f00,color:#fff",
    ),
    ("paper", "%%{init: {'theme': 'forest'}}%%\nflowchart LR\n A[Forest] --> B[Tree]"),
    ("flow", FLOW),
    ("talk", TALK),
    (
        "class",
        "classDiagram\n class Note {\n  +String title\n  +save() bool\n }\n Vault \"1\" *-- \"many\" Note : holds\n Note <|-- DailyNote",
    ),
    (
        "state",
        "stateDiagram-v2\n [*] --> Clean\n Clean --> Dirty: edit\n Dirty --> Saving: after a second\n Saving --> Clean: written\n Clean --> [*]\n note right of Dirty: not saved yet",
    ),
    (
        "er",
        "erDiagram\n CUSTOMER ||--o{ ORDER : places\n ORDER ||--|{ LINE-ITEM : contains\n CUSTOMER {\n  string name\n  string email\n }",
    ),
    (
        "gantt",
        "gantt\n title Garden\n dateFormat YYYY-MM-DD\n section Beds\n Dig :done, a1, 2026-03-01, 5d\n Compost :active, a2, after a1, 3d\n section Plants\n Sow :crit, 2026-03-10, 2d\n Water :7d",
    ),
    (
        "pie",
        "pie title Pets\n \"Dogs\" : 38\n \"Cats\" : 25\n \"Rats\" : 15\n \"Fish\" : 9\n \"Birds\" : 5",
    ),
    (
        "mind",
        "mindmap\n root((Flint))\n  Writing\n   Live editor\n   Tables\n  Finding\n   Search\n   Graph",
    ),
    (
        "git",
        "gitGraph\n commit\n branch develop\n commit\n checkout main\n commit tag: \"v1\"\n merge develop",
    ),
    (
        "time",
        "timeline\n title Flint\n 2025 : Idea\n 2026 : First version : Live editor\n 2027 : Phones",
    ),
    (
        "quadrant",
        "quadrantChart\n title Reach\n x-axis Low --> High\n y-axis Cheap --> Dear\n quadrant-1 Now\n quadrant-2 Later\n A: [0.3, 0.6]\n B: [0.7, 0.3]",
    ),
    (
        "xy",
        "xychart-beta\n title Sales\n x-axis [jan, feb, mar, apr]\n y-axis Money 0 --> 100\n bar [20, 45, 70, 90]\n line [10, 50, 60, 95]",
    ),
    (
        "journey",
        "journey\n title My day\n section Work\n  Coffee: 5: Me\n  Meeting: 2: Me, Boss\n section Home\n  Read: 5: Me",
    ),
    ("kanban", "kanban\n todo[To do]\n  a[Water the plants]\n done[Done]\n  b[Buy seeds]"),
];

#[test]
fn diagrams_are_drawn_and_can_be_edited() {
    let text = format!(
        "Before\n\n```mermaid\n{FLOW}\n```\n\nBetween\n\n> [!tip] Inside\n> ```mermaid\n> graph LR\n>   A --> B\n> ```\n\nAfter"
    );
    let mut h = pad("diagram", &text, Look::Live);
    h.run_steps(4);
    shot(&mut h, "diagram-dark");
    let mut light = pad_with("diagram-light", &text, Look::Read, false, vec2(900.0, 700.0));
    light.run_steps(4);
    shot(&mut light, "diagram-light");
    // Without a cursor the source takes no space, and with one it is above the picture.
    let height = |h: &Harness<'static, Pad>| h.state().view.text_height();
    let closed = height(&h);
    focus(&mut h, text.find("Idea").unwrap() + 3);
    h.key_press(Key::ArrowRight);
    h.run_steps(2);
    let open = height(&h);
    assert!(open > closed + 200.0, "{open} {closed}");
    typed(&mut h, "s");
    shot(&mut h, "diagram-open");
    assert!((height(&h) - open).abs() < 60.0);
    // A mistake is explained, and the last good picture stays.
    typed(&mut h, "] ((");
    shot(&mut h, "diagram-mistake");
    assert!(height(&h) > open);
    focus(&mut h, 0);
    shot(&mut h, "diagram-wrong");
}

#[test]
fn all_kinds_of_diagrams_can_be_drawn() {
    for dark in [true, false] {
        for (name, source) in DIAGRAMS {
            let text = format!("```mermaid\n{source}\n```\n");
            let mut h =
                pad_with(&format!("kind-{name}"), &text, Look::Read, dark, vec2(900.0, 640.0));
            h.run_steps(2);
            let p = h.state();
            let style = crate::diagram::Style { palette: &p.palette, size: 15.0, room: 720.0 };
            let drawn = p.images.diagrams.get(&h.ctx, source, style);
            if let crate::diagram::Diagram::Wrong(e) = drawn {
                panic!("{name}: {e}");
            }
            shot(&mut h, &format!("kind-{name}-{}", if dark { "dark" } else { "light" }));
        }
    }
}

#[test]
fn moving_through_a_diagram() {
    let text = "a\n\n```mermaid\npie\n \"b\" : 1\n```\n\nc";
    let mut h = pad("diagram-move", text, Look::Live);
    let mut walk = |from: usize, key: Key| -> Vec<usize> {
        focus(&mut h, from);
        (0..7)
            .map(|_| {
                h.key_press(key);
                h.run_steps(2);
                let at = h.state().view.sels[0].head;
                text[..at].matches('\n').count()
            })
            .collect()
    };
    assert_eq!(walk(0, Key::ArrowDown), [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(walk(text.len(), Key::ArrowUp), [6, 5, 4, 3, 2, 1, 0]);
}

#[test]
fn the_edge_of_a_picture_can_be_dragged() {
    let text = "Before\n\n![[photo.png]]\n\nAfter";
    let mut h = pad("pictures-size", text, Look::Live);
    let place = |h: &Harness<'static, Pad>| h.state().doc.text().to_owned();
    // The picture is 300 points wide and starts at 90.
    let y = find(&mut h, 8).y + 60.0;
    let height = h.state().view.text_height();
    let edge = Pos2::new(386.0, y);
    let drag = |h: &mut Harness<'static, Pad>, to: f32, end: bool| {
        button(h, edge, true, Modifiers::NONE);
        h.event(Event::PointerMoved(Pos2::new((386.0 + to) / 2.0, y)));
        h.run_steps(1);
        h.event(Event::PointerMoved(Pos2::new(to, y + 30.0)));
        h.run_steps(2);
        if end {
            button(h, Pos2::new(to, y + 30.0), false, Modifiers::NONE);
            h.run_steps(2);
            wait(h);
        }
    };
    h.event(Event::PointerMoved(edge));
    h.run_steps(2);
    shot(&mut h, "pictures-edge");
    drag(&mut h, 546.0, false);
    shot(&mut h, "pictures-size");
    assert_eq!(place(&h), text, "nothing is written before the end");
    assert!(h.state().view.text_height() > height + 60.0);
    button(&mut h, Pos2::new(546.0, y), false, Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(place(&h), "Before\n\n![[photo.png|460]]\n\nAfter");
    assert!(h.state().actions.is_empty() && h.state().view.sizing.is_none());
    // Close to the size it has by itself, that one is taken.
    wait(&mut h);
    let edge = Pos2::new(546.0, y);
    button(&mut h, edge, true, Modifiers::NONE);
    h.event(Event::PointerMoved(Pos2::new(391.0, y)));
    h.run_steps(2);
    button(&mut h, Pos2::new(391.0, y), false, Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(place(&h), text);
    wait(&mut h);
    // It is one step to take back, and a double click does the same.
    let undo = |h: &mut Harness<'static, Pad>| {
        let pad = h.state_mut();
        pad.view.undo(&mut pad.doc, 0.0, false);
        h.run_steps(2);
    };
    undo(&mut h);
    assert_eq!(place(&h), "Before\n\n![[photo.png|460]]\n\nAfter");
    click(&mut h, edge, Modifiers::NONE);
    click(&mut h, edge, Modifiers::NONE);
    assert_eq!(place(&h), text);
}

#[test]
fn every_picture_can_be_opened() {
    let text = "Words\nand ![[photo.png|60]] more\n![a](photo.png) ![b|40](photo.png)\n\n> - ![[photo.png|50]]";
    let mut h = pad("pictures-open", text, Look::Read);
    shot(&mut h, "pictures-open");
    // The middle of each of them.
    for (i, (x, y)) in
        [(120.0, 126.0), (240.0, 230.0), (418.0, 164.0), (158.0, 356.0)].into_iter().enumerate()
    {
        h.state_mut().actions.clear();
        click(&mut h, Pos2::new(x, y), Modifiers::NONE);
        wait(&mut h);
        let looked = h.state().actions.first();
        let Some(Action::Look { all, at }) = looked else { panic!("{i}: {looked:?}") };
        assert_eq!((all.len(), *at), (4, i));
    }
    // Next to them, a click only moves the cursor.
    h.state_mut().actions.clear();
    click(&mut h, Pos2::new(418.0, 230.0), Modifiers::NONE);
    assert_eq!(h.state().actions, []);
}

#[test]
fn drawings_can_be_read_on_every_page() {
    let house = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 80" fill="none"
        stroke="black" stroke-width="3"><path d="M20 40L60 10L100 40M30 34V70H90V34M52 70V50H68V70"/>
        <text x="60" y="44" font-size="9" stroke="none" fill="black" text-anchor="middle">Home</text>
        </svg>"##;
    let sun = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="80">
        <circle cx="40" cy="40" r="30" fill="#e0a030"/></svg>"##;
    for dark in [true, false] {
        let text = "![[house.svg]]\n\n![[sun.svg]] ![[house.svg|300]]\n";
        let name = format!("drawings-{}", if dark { "dark" } else { "light" });
        let mut h = pad_with(&name, text, Look::Read, dark, vec2(900.0, 400.0));
        std::fs::write(h.state().dir.join("house.svg"), house).unwrap();
        std::fs::write(h.state().dir.join("sun.svg"), sun).unwrap();
        h.state_mut().vault.refresh().unwrap();
        h.state_mut().view = View::new(Id::unique("again"), &h.state().doc);
        h.run_steps(4);
        shot(&mut h, &name);
    }
}

#[test]
fn pictures_take_the_space_they_need() {
    let text = "![[photo.png]]\n\nText with ![[photo.png|80]] in it.\n\n![[broken.png]]\n\nEnd";
    let mut h = pad("pictures", text, Look::Read);
    shot(&mut h, "pictures");
    let height = |h: &Harness<'static, Pad>| h.state().view.text_height();
    let before = height(&h);
    let path = h.state().dir.join("photo.png");
    image::RgbImage::new(300, 60).save(&path).unwrap();
    h.run_steps(2);
    assert_eq!(height(&h), before);
    h.state_mut().images.forget(&path);
    h.run_steps(2);
    // The second one is 80 points wide.
    let less = 100.0 + (160.0 * 80.0 / 300.0_f32).round() - (60.0 * 80.0 / 300.0_f32).round();
    assert_eq!(height(&h), before - less);
}
