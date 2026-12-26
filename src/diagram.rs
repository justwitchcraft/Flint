//! Diagrams in the language of Mermaid, which are drawn in the background.

use crate::common::mix;
use crate::math::Formula;
use crate::svg::{self, Drawing};
use crate::theme::{Palette, contrast};
use eframe::egui::{Color32, ColorImage, Context, Rect, TextureOptions, Vec2, pos2, vec2};
use mermaid_svg::Theme;
use regex::{Captures, Regex};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// Longer ones are shown as they are written.
const LONGEST: usize = 50_000;
/// Diagrams can be nested as deep as they are long, which takes a lot of stack.
pub const STACK: usize = 256 << 20;
/// Drawing one of them must not go on for ever.
const PATIENCE: Duration = Duration::from_secs(5);
/// How many pictures are kept.
const KEPT: usize = 60;

/// What a diagram looks like: its text, and the colors and the size of the letters.
type Key = (String, u64);

/// How a diagram should look.
#[derive(Clone, Copy)]
pub struct Style<'a> {
    pub palette: &'a Palette,
    /// Size of the text around it.
    pub size: f32,
    /// Wider ones are made smaller.
    pub room: f32,
}

impl Style<'_> {
    fn key(&self, source: &str) -> Key {
        let p = self.palette;
        (source.to_owned(), mix((p.dark, p.tone, p.accent.to_array(), self.size.to_bits())))
    }
}

#[derive(Clone)]
pub enum Diagram {
    /// It is being drawn.
    Soon,
    Ready(Formula),
    /// What is wrong with it.
    Wrong(String),
}

struct Job {
    key: Key,
    palette: Palette,
    /// Size of the letters.
    size: f32,
    room: f32,
    /// Pixels in a point.
    pixels: f32,
}

/// The size of a whole diagram, the scale of its picture, the picture, and the drawing itself.
type Drawn = Result<(Vec2, f32, ColorImage, Arc<str>), String>;

struct Worker {
    ask: mpsc::Sender<Job>,
    answers: mpsc::Receiver<(Key, Drawn)>,
    /// What it is doing, and since when.
    busy: Arc<Mutex<Option<(Key, Instant)>>>,
}

impl Worker {
    fn new(ctx: &Context) -> Option<Self> {
        let (ask, asked) = mpsc::channel::<Job>();
        let (answer, answers) = mpsc::channel();
        let busy = Arc::new(Mutex::new(None));
        let (now, ctx) = (busy.clone(), ctx.clone());
        let set = move |job| *now.lock().unwrap_or_else(PoisonError::into_inner) = job;
        let work = move || {
            // What was asked for last is what is on the screen.
            let mut jobs: Vec<Job> = Vec::new();
            loop {
                jobs.extend(asked.try_iter());
                let Some(job) = jobs.pop().or_else(|| asked.recv().ok()) else { return };
                set(Some((job.key.clone(), Instant::now())));
                let drawn = catch_unwind(AssertUnwindSafe(|| draw(&job)));
                let drawn = drawn.unwrap_or_else(|_| Err("This cannot be drawn".to_owned()));
                set(None);
                if answer.send((job.key, drawn)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        };
        thread::Builder::new().name("diagrams".into()).stack_size(STACK).spawn(work).ok()?;
        Some(Self { ask, answers, busy })
    }
}

/// The same with a picture that can be shown.
type Ready = Result<(Vec2, f32, Formula, Arc<str>), String>;

struct Entry {
    done: Option<Ready>,
    /// The scale that was asked for last.
    asked: f32,
    used: u64,
}

#[derive(Default)]
struct Kept {
    worker: Option<Worker>,
    all: HashMap<Key, Entry>,
    clock: u64,
    /// Counts the pictures that were finished.
    drawn: u64,
}

/// Everything that was drawn lately.
#[derive(Default)]
pub struct Diagrams(RefCell<Kept>);

impl Diagrams {
    /// Takes over what was finished in the meantime. The number changes when there is something
    /// new to show.
    pub fn news(&self, ctx: &Context) -> u64 {
        let mut kept = self.0.borrow_mut();
        kept.listen(ctx, Duration::ZERO);
        kept.drawn
    }

    /// The drawing itself and its size. `None` until there is one.
    pub fn whole(&self, ctx: &Context, source: &str, style: Style) -> Option<(Arc<str>, Vec2)> {
        let find = || {
            let kept = self.0.borrow();
            let done = kept.all.get(&style.key(source))?.done.as_ref()?;
            done.as_ref().ok().map(|d| (d.3.clone(), d.0))
        };
        find().or_else(|| {
            self.get(ctx, source, style);
            find()
        })
    }

    pub fn get(&self, ctx: &Context, source: &str, style: Style) -> Diagram {
        if source.len() > LONGEST {
            return Diagram::Wrong("This diagram is too long".to_owned());
        }
        let kept = &mut *self.0.borrow_mut();
        kept.clock += 1;
        let p = style.palette;
        let key = style.key(source);
        let entry =
            kept.all.entry(key.clone()).or_insert(Entry { done: None, asked: f32::NAN, used: 0 });
        entry.used = kept.clock;
        let pixels = ctx.pixels_per_point();
        let fit = |size: Vec2| (style.room / size.x).min(1.0);
        // The scale is only known once there is something to measure.
        let wanted = match &entry.done {
            None => 0.0,
            Some(Ok((size, scale, ..))) => {
                let wanted = fit(*size) * pixels;
                if (wanted / scale - 1.0).abs() < 0.01 { entry.asked } else { wanted }
            }
            Some(Err(_)) => entry.asked,
        };
        if entry.asked != wanted {
            entry.asked = wanted;
            let Style { room, size, .. } = style;
            let job = Job { key: key.clone(), palette: *p, size, room, pixels };
            if kept.worker.is_none() {
                kept.worker = Worker::new(ctx);
            }
            if let Some(w) = &kept.worker {
                let _ = w.ask.send(job);
            }
            // Most of them are finished before anybody could see that they are not.
            let wait = if cfg!(test) { PATIENCE } else { Duration::from_millis(12) };
            kept.listen(ctx, wait);
            kept.tidy_up();
        }
        match kept.all.get(&key).and_then(|e| e.done.as_ref()) {
            None => Diagram::Soon,
            Some(Err(e)) => Diagram::Wrong(e.clone()),
            Some(Ok((size, _, picture, _))) => {
                let size = *size * fit(*size);
                Diagram::Ready(Formula { size, up: size.y, width: size.x, ..picture.clone() })
            }
        }
    }
}

impl Kept {
    /// Takes what the worker has finished, and waits a moment for the first of it.
    fn listen(&mut self, ctx: &Context, wait: Duration) {
        let Some(worker) = &self.worker else { return };
        let first = if wait.is_zero() { None } else { worker.answers.recv_timeout(wait).ok() };
        for (key, drawn) in first.into_iter().chain(worker.answers.try_iter()) {
            let Some(entry) = self.all.get_mut(&key) else { continue };
            let done = drawn.map(|(size, scale, picture, svg)| {
                let texture = ctx.load_texture("diagram", picture, TextureOptions::LINEAR);
                (size, scale, Formula::picture(texture, size), svg)
            });
            entry.done = Some(done);
            self.drawn += 1;
        }
        let busy = worker.busy.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let Some((key, since)) = busy else { return };
        if since.elapsed() < PATIENCE {
            return ctx.request_repaint_after(PATIENCE);
        }
        // The thread cannot be stopped, but another one can do the rest.
        self.worker = None;
        self.all.retain(|_, e| e.done.is_some());
        let done = Some(Err("This diagram takes too long to draw".to_owned()));
        self.all.insert(key, Entry { done, asked: 0.0, used: self.clock });
        self.drawn += 1;
    }

    fn tidy_up(&mut self) {
        if self.all.len() > KEPT {
            let mut used: Vec<u64> = self.all.values().map(|e| e.used).collect();
            used.sort_unstable();
            let old = used[used.len() - KEPT / 2];
            self.all.retain(|_, e| e.used >= old);
        }
    }
}

fn draw(job: &Job) -> Drawn {
    let svg = to_svg(&job.key.0, &job.palette, job.size)?;
    let drawing = Drawing::new(&svg, true)?;
    let fit = (job.room / drawing.size.x).min(1.0);
    let scale = drawing.scale(fit * job.pixels);
    let picture = drawing.paint(scale).ok_or("This diagram is too large")?;
    Ok((drawing.size, scale, picture, svg.into()))
}

/// Draws a diagram, or tells what is wrong with it. This may take long and needs a lot of stack.
pub fn to_svg(source: &str, p: &Palette, size: f32) -> Result<String, String> {
    let wrong = |e: String| message(&e);
    let (_, about) = mermaid_svg::parse_with_meta(source).map_err(|e| wrong(e.to_string()))?;
    let svg =
        mermaid_svg::render_with(source, &theme(p, size)).map_err(|e| wrong(e.to_string()))?;
    let own = about.theme.is_some() || !about.theme_variables.is_empty();
    if !own {
        return Ok(readable(&recolor(svg, p), source));
    }
    // Colors of its own were made for a background of their own.
    let mut theme = about.theme.as_deref().and_then(Theme::by_name).unwrap_or_default();
    theme.apply_theme_variables(&about.theme_variables);
    let paper = format!("><rect width=\"100%\" height=\"100%\" rx=\"8\" fill=\"{}\"/>", theme.bg);
    Ok(readable(&svg.replacen('>', &paper, 1), source))
}

/// The value of an attribute of the first tag in a text.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let tag = &tag[..tag.find('>')?];
    let from = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[from..].split('"').next()
}

/// Replaces the colors that are the same in all themes.
fn recolor(mut svg: String, p: &Palette) -> String {
    let on = |c: Color32, t: f32| hex(p.page.lerp_to_gamma(c, t));
    let page = hex(p.page);
    // The ends of lines are filled with white.
    if let Some(end) = svg.find("</defs>") {
        let ends = svg[..end].replace("fill=\"#fff\"", &format!("fill=\"{page}\""));
        svg.replace_range(..end, &ends);
    }
    let mut all = vec![
        ("fill", "#fff5ad", on(p.amber, 0.16)),
        ("fill", "#FFF5AD", on(p.amber, 0.16)),
        ("stroke", "#aaaa33", on(p.amber, 0.5)),
    ];
    match attr(&svg, "aria-roledescription") {
        Some("er") => all.push(("fill", "#fff", page)),
        Some("gitGraph") => all.extend([("fill", "#fff", page.clone()), ("stroke", "#fff", page)]),
        Some("gantt") => all.extend([
            // Tasks: planned, going on, done and critical.
            ("fill", "#8a90dd", on(p.accent, 0.35)),
            ("fill", "#bfc7ff", on(p.accent, 0.6)),
            ("fill", "#d3d3d3", on(p.muted, 0.25)),
            ("fill", "red", on(p.red, 0.45)),
            ("stroke", "#534fbc", on(p.accent, 0.7)),
            ("stroke", "#808080", on(p.muted, 0.5)),
            ("stroke", "#ff8888", hex(p.red)),
            // Sections, with one color for every other.
            ("fill", "#6666ff", hex(p.accent)),
            ("fill", "#fff400", hex(p.accent)),
            ("fill", "#ffffff", page),
            ("stroke", "#d3d3d3", hex(p.line)),
            ("stroke", "#999", hex(p.faint)),
            // The text of tasks.
            ("fill", "#fff", hex(p.text)),
            ("fill", "#333", hex(p.text)),
            ("stroke", "#000080", hex(p.accent)),
            ("fill", "#000080", hex(p.accent)),
        ]),
        _ => {}
    }
    for (what, old, new) in all {
        svg = svg.replace(&format!(" {what}=\"{old}\""), &format!(" {what}=\"{new}\""));
    }
    svg
}

/// The area of a shape, if its tag tells it plainly.
fn area(tag: &str) -> Option<Rect> {
    let number = |name: &str| attr(tag, name)?.parse::<f32>().ok();
    let round = |x: f32, y: f32| {
        let middle = pos2(number("cx")?, number("cy")?);
        Some(Rect::from_center_size(middle, vec2(2.0 * x, 2.0 * y)))
    };
    let numbers = |text: &str| -> Vec<f32> {
        text.split([',', ' ']).filter_map(|n| n.parse().ok()).collect()
    };
    let around = |all: &[f32]| {
        let points: Vec<_> = all.as_chunks::<2>().0.iter().map(|p| pos2(p[0], p[1])).collect();
        (points.len() > 2).then(|| Rect::from_points(&points))
    };
    match tag.get(1..5)? {
        "rect" => {
            let size = vec2(number("width")?, number("height")?);
            Some(Rect::from_min_size(pos2(number("x")?, number("y")?), size))
        }
        "circ" => round(number("r")?, number("r")?),
        "elli" => round(number("rx")?, number("ry")?),
        "poly" => around(&numbers(attr(tag, "points")?)),
        "path" => {
            let mut points = Vec::new();
            let d = attr(tag, "d")?;
            for part in d.split_inclusive(|c: char| c.is_ascii_alphabetic()) {
                // Each part ends with the letter of the next one.
                let letter = d[..part.as_ptr() as usize - d.as_ptr() as usize].chars().last();
                let part = numbers(part.trim_end_matches(|c: char| c.is_ascii_alphabetic()));
                match letter {
                    None | Some('Z' | 'z') => {}
                    Some('M' | 'L' | 'C' | 'Q' | 'S' | 'T') => points.extend(part),
                    Some('A') => {
                        points.extend(part.as_chunks::<7>().0.iter().flat_map(|a| [a[5], a[6]]))
                    }
                    // Others are relative to where the line is.
                    Some(_) => return None,
                }
            }
            around(&points)
        }
        _ => None,
    }
}

/// Gives another color to text that cannot be read on a shape whose color is from the source,
/// which happens when only the shape was given one.
fn readable(svg: &str, source: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new("<(rect|polygon|path|circle|ellipse|text) [^>]*>").expect("a valid pattern")
    });
    let mut shapes: Vec<(Rect, Option<Color32>)> = Vec::new();
    let change = |c: &Captures| {
        let tag = &c[0];
        let fill = attr(tag, "fill").unwrap_or("none");
        if &c[1] != "text" {
            if fill != "none"
                && let Some(area) = area(tag)
            {
                let own = if source.contains(fill) { svg::color(fill) } else { None };
                shapes.push((area, own));
            }
            return tag.to_owned();
        }
        let number = |name: &str| attr(tag, name)?.parse::<f32>().ok();
        let at = number("x").zip(number("y"));
        let on = at.and_then(|(x, y)| shapes.iter().rev().find(|s| s.0.contains(pos2(x, y))));
        let (Some((_, Some(back))), Some(own)) = (on, svg::color(fill)) else {
            return tag.to_owned();
        };
        if contrast(own, *back) >= 3.0 {
            return tag.to_owned();
        }
        let (dark, light) = (Color32::from_gray(0x22), Color32::from_gray(0xf4));
        let better = if contrast(dark, *back) > contrast(light, *back) { dark } else { light };
        tag.replacen(&format!(" fill=\"{fill}\""), &format!(" fill=\"{}\"", hex(better)), 1)
    };
    TAG.replace_all(svg, change).into_owned()
}

/// What is wrong with a diagram, as a sentence.
fn message(e: &str) -> String {
    let e = e.trim_start_matches("parse error: ").trim_start_matches("parse error at ");
    let mut c = e.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

fn hex(c: Color32) -> Cow<'static, str> {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b()).into()
}

/// The colors of Flint for all kinds of diagrams.
fn theme(p: &Palette, size: f32) -> Theme {
    let on = |c: Color32, t: f32| hex(p.page.lerp_to_gamma(c, t));
    // Soft enough for text in the color of the page's text.
    let all = [p.accent, p.blue, p.green, p.amber, p.red, p.muted];
    let soft: Vec<_> = [0.34, 0.2].iter().flat_map(|t| all.iter().map(|c| on(*c, *t))).collect();
    let strong: Vec<_> = [0.75, 0.45].iter().flat_map(|t| all.iter().map(|c| on(*c, *t))).collect();
    let (node, edge) = (on(p.accent, 0.13), on(p.accent, 0.7));
    Theme {
        fg: hex(p.text),
        fg_muted: hex(p.muted),
        bg: hex(p.page),
        actor_fill: node.clone(),
        actor_stroke: edge.clone(),
        lifeline: hex(p.line),
        arrow_stroke: hex(p.muted),
        note_fill: on(p.amber, 0.16),
        note_stroke: on(p.amber, 0.5),
        activation_fill: on(p.accent, 0.25),
        activation_stroke: edge.clone(),
        frame_label_fill: hex(p.inset),
        flow_node_fill: node,
        flow_node_stroke: edge,
        flow_edge_stroke: hex(p.muted),
        flow_label_bg: hex(p.page),
        flow_cluster_fill: on(p.text, 0.035),
        flow_cluster_stroke: hex(p.line),
        cscale_palette: soft.clone().into(),
        pie_palette: soft.into(),
        git_palette: strong.clone().into(),
        xychart_palette: strong.into(),
        pie_stroke: Some(hex(p.page)),
        today_line_color: Some(hex(p.red)),
        quadrant_default_fills: [0.16, 0.1, 0.05, 0.1].map(|t| on(p.accent, t)),
        font_family: "Inter".into(),
        font_size: f64::from(size),
        responsive: false,
        ..Theme::default_theme()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Palette {
        Palette::new(true, crate::theme::ACCENTS[0].1, 1.0, Default::default())
    }

    #[test]
    fn diagrams_are_drawn_once_and_fit() {
        let (ctx, all, p) = (Context::default(), Diagrams::default(), palette());
        let style = |room| Style { palette: &p, size: 14.0, room };
        let source = "flowchart LR\n A[One] --> B[Two] --> C[Three]";
        let ready = |room| match all.get(&ctx, source, style(room)) {
            Diagram::Ready(f) => f,
            Diagram::Wrong(e) => panic!("{e}"),
            Diagram::Soon => panic!("not drawn"),
        };
        let large = ready(2000.0);
        assert!(large.width > 200.0 && large.up > 20.0);
        let before = all.news(&ctx);
        assert_eq!(ready(2000.0).texture.id(), large.texture.id());
        assert_eq!(all.news(&ctx), before);
        let small = ready(100.0);
        assert_eq!(small.width, 100.0);
        assert_ne!(small.texture.id(), large.texture.id());
        let ratio = |f: &Formula| f.width / f.up;
        assert!((ratio(&small) - ratio(&large)).abs() < 0.05);
    }

    #[test]
    fn mistakes_say_where_they_are() {
        let (ctx, all, p) = (Context::default(), Diagrams::default(), palette());
        let wrong = |source: &str| {
            let style = Style { palette: &p, size: 14.0, room: 500.0 };
            match all.get(&ctx, source, style) {
                Diagram::Wrong(e) => e,
                _ => panic!("{source} can be drawn"),
            }
        };
        assert_eq!(wrong("pie\n \"a\" : b").split(':').next(), Some("Line 2"));
        assert_eq!(wrong("poem\n a"), "Unknown diagram type: poem");
        assert_eq!(wrong(&"a".repeat(LONGEST + 1)), "This diagram is too long");
    }

    #[test]
    fn text_can_be_read_on_any_color() {
        let dark = palette();
        let fill = |svg: &str, text: &str| {
            let end = svg.find(&format!(">{text}</text>")).unwrap();
            let tag = &svg[svg[..end].rfind('<').unwrap()..=end];
            svg::color(attr(tag, "fill").unwrap()).unwrap()
        };
        let source = "flowchart LR\n A[Pink] --> B[Plain]\n A -->|word| C{Night}\n B --> D[(Lime)]\n \
                      style A fill:#f9f\n style C fill:navy,color:#123\n style D fill:lime";
        let svg = to_svg(source, &dark, 14.0).unwrap();
        assert!(contrast(fill(&svg, "Pink"), svg::color("#f9f").unwrap()) > 4.5);
        assert!(contrast(fill(&svg, "Night"), svg::color("navy").unwrap()) > 4.5);
        assert!(contrast(fill(&svg, "Lime"), svg::color("lime").unwrap()) > 4.5);
        assert_eq!([fill(&svg, "Plain"), fill(&svg, "word")], [dark.text; 2]);
        // Notes are not yellow in the dark.
        let note =
            to_svg("stateDiagram-v2\n A --> B\n note right of A: Hint", &dark, 14.0).unwrap();
        assert!(!note.to_lowercase().contains("#fff5ad"));
        // Themes that were chosen in the source keep their colors, with a background.
        let own = "%%{init: {'theme': 'forest'}}%%\nflowchart LR\n A --> B";
        let svg = to_svg(own, &dark, 14.0).unwrap();
        assert!(svg.contains("height=\"100%\" rx=\"8\" fill=\"#F0F8F0\""));
        assert_eq!(fill(&svg, "A"), svg::color("#1E3A1E").unwrap());
    }

    #[test]
    fn shapes_tell_where_they_are() {
        let area = |tag: &str| area(tag).map(|r| [r.left(), r.top(), r.right(), r.bottom()]);
        assert_eq!(area(r#"<rect x="1" y="2" width="3" height="4"/>"#), Some([1.0, 2.0, 4.0, 6.0]));
        assert_eq!(area(r#"<circle cx="5" cy="5" r="2"/>"#), Some([3.0, 3.0, 7.0, 7.0]));
        assert_eq!(area(r#"<polygon points="0,5 5,0 9,5"/>"#), Some([0.0, 0.0, 9.0, 5.0]));
        let path = r#"<path d="M1 2L9,2A3 3 0 0 1 9 8C5 8 5 9 1 8Z"/>"#;
        assert_eq!(area(path), Some([1.0, 2.0, 9.0, 9.0]));
        assert_eq!(area(r#"<path d="M1 2l3 4h5"/>"#), None);
        assert_eq!(area(r#"<text x="1" y="2"/>"#), None);
    }

    #[test]
    fn only_the_latest_pictures_are_kept() {
        let (ctx, all, p) = (Context::default(), Diagrams::default(), palette());
        let style = Style { palette: &p, size: 14.0, room: 500.0 };
        for i in 0..KEPT + 5 {
            all.get(&ctx, &format!("flowchart LR\n A --> B{i}"), style);
        }
        assert!(all.0.borrow().all.len() < KEPT);
        assert!(all.0.borrow().all.keys().any(|k| k.0.ends_with(&format!("B{}", KEPT + 4))));
    }
}
