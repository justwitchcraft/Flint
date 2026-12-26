//! Formulas written in TeX: typesets them and turns them into pictures.

use eframe::egui::{
    Color32, ColorImage, Context, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2,
    emath::GuiRounding, pos2, vec2,
};
use katex_native::katex::{KatexContext, Settings};
use katex_native::{FONTS, Font, Item, Layout, PathCommand};
use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, mpsc};
use std::thread;
use tiny_skia::{FillRule, Mask, Paint, Path, PathBuilder, PathSegment, Pixmap, Stroke, Transform};
use ttf_parser::{Face, OutlineBuilder};

/// How much larger than the text around it a formula is set. The letters of its fonts are small.
pub const SCALE: f32 = 1.2;
/// Room for a formula and its number, as a multiple of the size of the text.
const GAP: f32 = 1.5;
/// Longer ones are shown as they are written.
const LONGEST: usize = 10_000;
/// Formulas can be nested as deep as they are long, which takes a lot of stack.
const STACK: usize = 512 << 20;
/// The largest picture in pixels, in each direction.
const LARGEST: f32 = 8000.0;

/// Letters that the fonts for formulas lack, and the ones they are made of.
const LETTERS: [(char, char); 10] = [
    ('ą', 'a'),
    ('ę', 'e'),
    ('į', 'i'),
    ('ų', 'u'),
    ('Ą', 'A'),
    ('Ę', 'E'),
    ('Į', 'I'),
    ('Ų', 'U'),
    ('ł', 'l'),
    ('Ł', 'L'),
];

/// Puts the letters above in a color of their own, by which they are found again when the
/// formula is drawn. Until then they are as wide as the plain letter.
fn mark_letters(tex: &str) -> String {
    let mut out = String::with_capacity(tex.len());
    for c in tex.chars() {
        match LETTERS.iter().position(|l| l.0 == c) {
            Some(i) => {
                out.push_str(&format!("{{\\textcolor{{#0101{i:02x}}}{{{}}}}}", LETTERS[i].1));
            }
            None => out.push(c),
        }
    }
    out
}

/// The letter that a color stands for.
fn marked_letter(color: &Option<katex_native::Color>) -> Option<char> {
    let c = color.as_ref().filter(|c| (c.r, c.g) == (1, 1))?;
    LETTERS.get(c.b as usize).map(|l| l.0)
}

/// A formula and the width of the letters in it that none of its fonts has.
#[derive(Debug)]
struct Set {
    layout: Layout,
    odd: HashMap<char, f32>,
}

fn set(context: &KatexContext, tex: &str, display: bool) -> Result<Set, String> {
    let lay = |tex: &str| katex_native::layout(context, tex, display);
    let layout =
        lay(&mark_letters(tex)).or_else(|_| lay(tex)).map_err(|e| message(&e.to_string()))?;
    let mut odd = HashMap::new();
    for item in layout.items.iter().chain(layout.tag.iter().flat_map(|t| &t.items)) {
        let Item::Text { text, .. } = item else { continue };
        for c in text.chars().filter(|c| !c.is_ascii()) {
            let known = katex_native::katex::get_character_metrics(
                context,
                c,
                "Main-Regular",
                katex_native::katex::symbols::Mode::Text,
            );
            odd.insert(c, known.ok().flatten().map_or(0.6, |m| m.width as f32));
        }
    }
    Ok(Set { layout, odd })
}

type Faces = HashMap<Font, Option<Face<'static>>>;
type Typeset = Result<Arc<Set>, String>;
type Job = Box<dyn FnOnce(&KatexContext) + Send>;

/// Does one thing after another in a thread that has enough stack.
static WORKER: LazyLock<Mutex<Option<mpsc::Sender<Job>>>> = LazyLock::new(|| {
    let (ask, asked) = mpsc::channel::<Job>();
    let work = move || {
        let context = KatexContext::default();
        asked.into_iter().for_each(|job| job(&context));
    };
    let thread = thread::Builder::new().name("math".into()).stack_size(STACK).spawn(work);
    Mutex::new(thread.ok().map(|_| ask))
});

/// Does something with a formula that may need a lot of stack or go wrong altogether.
fn safely<T: Send + 'static>(
    tex: &str,
    f: impl FnOnce(&KatexContext, &str) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    if tex.len() > LONGEST {
        return Err("This formula is too long".to_owned());
    }
    let (tell, told) = mpsc::channel();
    let tex = tex.to_owned();
    let job = move |context: &KatexContext| {
        let done = catch_unwind(AssertUnwindSafe(|| f(context, &tex)));
        let _ = tell.send(done.unwrap_or_else(|_| Err("This cannot be typeset".to_owned())));
    };
    let worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let ask = |w: mpsc::Sender<Job>| {
        w.send(Box::new(job)).ok()?;
        told.recv().ok()
    };
    worker.and_then(ask).unwrap_or_else(|| Err("Formulas do not work here".to_owned()))
}

fn typeset(tex: &str, display: bool) -> Typeset {
    safely(tex, move |context, tex| set(context, tex, display).map(Arc::new))
}

/// Whether a formula can be shown.
pub fn parses(tex: &str) -> bool {
    typeset(tex, false).is_ok()
}

/// What is wrong with a formula, without the technical part of the message.
fn message(e: &str) -> String {
    let e = e.rsplit("parse error: ").next().unwrap_or(e);
    let e = e.split(" at position ").next().unwrap_or(e).trim_end_matches([':', '.']).trim();
    let mut c = e.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// A typeset formula, ready to be drawn.
#[derive(Clone)]
pub struct Formula {
    pub texture: TextureHandle,
    /// Everything here is in points. The picture is a bit larger than the formula itself.
    pub size: Vec2,
    pub margin: Vec2,
    /// Distance from the top of the formula to the line on which its letters stand.
    pub up: f32,
    pub down: f32,
    pub width: f32,
    /// The number at the right edge of the page.
    pub tag: Option<Box<Formula>>,
}

impl Formula {
    /// A picture of something else that is placed like a formula.
    pub fn picture(texture: TextureHandle, size: Vec2) -> Self {
        let (up, width) = (size.y, size.x);
        Self { texture, size, margin: Vec2::ZERO, up, down: 0.0, width, tag: None }
    }

    pub fn height(&self) -> f32 {
        self.up + self.down
    }

    /// Paints it with its letters standing at `at`.
    pub fn paint(&self, painter: &Painter, at: Pos2, tint: Color32) {
        let corner = at - self.margin - vec2(0.0, self.up);
        let corner = corner.round_to_pixels(painter.pixels_per_point());
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let rect = Rect::from_min_size(corner, self.size);
        painter.image(self.texture.id(), rect, whole, tint);
    }
}

/// How a formula should look.
#[derive(Clone, Copy)]
pub struct Style {
    /// Formulas on their own have larger symbols than those in a sentence.
    pub display: bool,
    /// Size of the text around it.
    pub size: f32,
    pub color: Color32,
    /// Wider ones are made smaller.
    pub room: f32,
}

#[derive(Default)]
struct Kept {
    typeset: HashMap<(String, bool), Typeset>,
    drawn: HashMap<(String, u32, Color32), Option<Formula>>,
    faces: Faces,
}

/// Everything that was typeset lately.
#[derive(Default)]
pub struct Formulas(RefCell<Kept>);

impl Formulas {
    /// A formula in TeX, or what is wrong with it.
    pub fn get(&self, ctx: &Context, tex: &str, style: Style) -> Result<Formula, String> {
        let mut kept = self.0.borrow_mut();
        let Kept { typeset: all, drawn, faces } = &mut *kept;
        if all.len() > 3000 {
            all.clear();
        }
        let key = (tex.to_owned(), style.display);
        let set = all.entry(key).or_insert_with(|| typeset(tex, style.display)).clone()?;
        let layout = &set.layout;
        let full = style.size * SCALE;
        let number = layout.tag.as_ref().map_or(0.0, |t| t.width as f32 + GAP);
        let fit = style.room / ((layout.width as f32 + number) * full).max(1.0);
        let scale = ctx.pixels_per_point();
        let em = full * fit.clamp(0.3, 1.0) * scale;
        if drawn.len() > 1500 {
            // Pictures that are on the screen stay alive.
            drawn.clear();
        }
        let key = (format!("{}{tex}", style.display as u8), em.to_bits(), style.color);
        let formula = drawn.entry(key).or_insert_with(|| {
            let mut formula = draw(ctx, faces, layout, &set.odd, em, style.color)?;
            let tag = layout.tag.as_ref();
            let tag = tag.and_then(|t| draw(ctx, faces, t, &set.odd, em, style.color));
            formula.tag = tag.map(Box::new);
            Some(formula)
        });
        formula.clone().ok_or_else(|| "This formula is too large".to_owned())
    }
}

/// The face for a font. Letters that it lacks come from one of the others.
fn face(faces: &mut Faces, font: Font) -> Option<&Face<'static>> {
    let find = |font: Font| FONTS.iter().find(|f| f.font == font);
    let load = || {
        let upright = Font { italic: false, ..font };
        let plain = Font { bold: false, ..upright };
        let file = find(font).or_else(|| find(upright)).or_else(|| find(plain))?;
        Face::parse(file.data, 0).ok()
    };
    faces.entry(font).or_insert_with(load).as_ref()
}

/// Collects the outline of a letter.
struct Pen {
    path: PathBuilder,
    x: f32,
    y: f32,
    scale: Vec2,
}

impl Pen {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.scale.x, self.y - y * self.scale.y)
    }
}

impl OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.line_to(x, y);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        let ((a, b), (x, y)) = (self.at(a, b), self.at(x, y));
        self.path.quad_to(a, b, x, y);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        let ((a, b), (c, d), (x, y)) = (self.at(a, b), self.at(c, d), self.at(x, y));
        self.path.cubic_to(a, b, c, d, x, y);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

/// Adds what makes an `ę` of an `e`: a hook below the letter, or a stroke through it.
fn complete(
    path: PathBuilder,
    letter: char,
    (x, y): (f32, f32),
    advance: f32,
    size: f32,
    bold: bool,
) -> PathBuilder {
    let mut path = path;
    if let 'ł' | 'Ł' = letter {
        let middle = x + if letter == 'ł' { advance / 2.0 } else { size * 0.19 };
        let (wide, thick) = (size * 0.13, size * if bold { 0.1 } else { 0.06 });
        let (low, high) = (y - size * 0.29, y - size * 0.4);
        path.move_to(middle - wide, low);
        path.line_to(middle + wide, high - thick);
        path.line_to(middle + wide, high);
        path.line_to(middle - wide, low + thick);
        path.close();
        return path;
    }
    let inter = crate::theme::inter();
    let Some(hook) = inter.glyph_index('\u{2db}') else { return path };
    let Some(area) = inter.glyph_bounding_box(hook) else { return path };
    let unit = size / inter.units_per_em() as f32 * 0.85;
    // It hangs from the right leg of a letter, or from the middle of a round one.
    let end = x + advance * if matches!(letter, 'ę' | 'į' | 'Į' | 'Ų') { 0.84 } else { 0.99 };
    let mut pen = Pen { path, x: end - f32::from(area.x_max) * unit, y, scale: vec2(unit, unit) };
    inter.outline_glyph(hook, &mut pen);
    pen.path
}

/// A piece of a formula.
enum Shape {
    Fill(Path),
    /// A line, given by its corner and its size.
    Bar([f32; 4]),
    /// Only what is within the box can be seen.
    Within(Path, [f32; 4]),
    Stroke(Path, f32),
}

/// What a formula consists of, at `em` units for the size of its letters. The first letter stands
/// at `start`. Pieces without a color have that of the text.
fn shapes(
    faces: &mut Faces,
    layout: &Layout,
    odd: &HashMap<char, f32>,
    em: f32,
    start: (f32, f32),
) -> Vec<(Shape, Option<katex_native::Color>)> {
    let mut out = Vec::new();
    let place = |x: f64, y: f64| (start.0 + x as f32 * em, start.1 + y as f32 * em);
    for item in &layout.items {
        match item {
            Item::Text { x, y, text, font, size, color } => {
                let (mut x, y) = place(*x, *y);
                let size = *size as f32 * em;
                let letter = marked_letter(color);
                let mut path = PathBuilder::new();
                for c in text.chars() {
                    let own = face(faces, *font).and_then(|f| Some((f, f.glyph_index(c)?)));
                    // The font of the text has letters that the fonts for formulas lack.
                    let inter = crate::theme::inter();
                    let other = || inter.glyph_index(c).map(|g| (inter, g));
                    let width = if own.is_some() { None } else { odd.get(&c) };
                    let Some((f, glyph)) = own.or_else(other) else {
                        x += width.unwrap_or(&0.6) * size;
                        continue;
                    };
                    let mut unit = size / f.units_per_em() as f32;
                    let mut advance = f.glyph_hor_advance(glyph).unwrap_or(0) as f32 * unit;
                    if let Some(width) = width {
                        unit *= (width * size / advance.max(1.0)).min(0.9);
                        advance = width * size;
                    }
                    let mut pen = Pen { path, x, y, scale: vec2(unit, unit) };
                    f.outline_glyph(glyph, &mut pen);
                    path = pen.path;
                    if let Some(letter) = letter {
                        path = complete(path, letter, (x, y), advance, size, font.bold);
                    }
                    x += advance;
                }
                let color = if letter.is_some() { &None } else { color };
                out.extend(path.finish().map(|p| (Shape::Fill(p), *color)));
            }
            Item::Rect { x, y, width, height, color } => {
                let (x, y) = place(*x, *y);
                let bar = [x, y, *width as f32 * em, *height as f32 * em];
                out.push((Shape::Bar(bar), *color));
            }
            Item::Path { commands, clip, color } => {
                let mut path = PathBuilder::new();
                for c in commands {
                    match *c {
                        PathCommand::MoveTo(x, y) => {
                            let (x, y) = place(x, y);
                            path.move_to(x, y);
                        }
                        PathCommand::LineTo(x, y) => {
                            let (x, y) = place(x, y);
                            path.line_to(x, y);
                        }
                        PathCommand::CubicTo(a, b, c, d, x, y) => {
                            let ((a, b), (c, d), (x, y)) = (place(a, b), place(c, d), place(x, y));
                            path.cubic_to(a, b, c, d, x, y);
                        }
                        PathCommand::Close => path.close(),
                    }
                }
                let (x, y) = place(clip.x, clip.y);
                let area = [x, y, clip.width as f32 * em, clip.height as f32 * em];
                out.extend(path.finish().map(|p| (Shape::Within(p, area), *color)));
            }
            Item::Line { from, to, thickness, color } => {
                let ((a, b), (c, d)) = (place(from.0, from.1), place(to.0, to.1));
                let mut path = PathBuilder::new();
                path.move_to(a, b);
                path.line_to(c, d);
                let width = *thickness as f32 * em;
                out.extend(path.finish().map(|p| (Shape::Stroke(p, width), *color)));
            }
            _ => {}
        }
    }
    out
}

/// Draws a formula at `em` pixels for the size of its letters.
fn draw(
    ctx: &Context,
    faces: &mut Faces,
    layout: &Layout,
    odd: &HashMap<char, f32>,
    em: f32,
    color: Color32,
) -> Option<Formula> {
    // Slanted letters and accents reach out of the space they are given.
    let margin = (em * 0.15).ceil() + 1.0;
    let (up, down) = ((layout.height as f32 * em).ceil(), (layout.depth as f32 * em).ceil());
    let width = layout.width as f32 * em;
    let (w, h) = (width.ceil() + 2.0 * margin, (up + down).max(1.0) + 2.0 * margin);
    if !(w <= LARGEST && h <= LARGEST) {
        return None;
    }
    let mut map = Pixmap::new(w as u32, h as u32)?;
    let whole = Transform::identity();
    let paint = |own: &Option<katex_native::Color>| {
        let mut paint = Paint::default();
        let [r, g, b, a] = color.to_srgba_unmultiplied();
        match own {
            Some(c) => paint.set_color_rgba8(c.r, c.g, c.b, c.a),
            None => paint.set_color_rgba8(r, g, b, a),
        }
        paint
    };
    for (shape, color) in shapes(faces, layout, odd, em, (margin, margin + up)) {
        match shape {
            Shape::Fill(path) => {
                map.fill_path(&path, &paint(&color), FillRule::Winding, whole, None);
            }
            Shape::Bar([x, y, w, h]) => {
                let ((x, w), (y, h)) = (sharp(x, w), sharp(y, h));
                if let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w, h) {
                    map.fill_rect(rect, &paint(&color), whole, None);
                }
            }
            Shape::Within(path, [x, y, w, h]) => {
                if let Some(area) = tiny_skia::Rect::from_xywh(x, y, w, h) {
                    let mut mask = Mask::new(map.width(), map.height())?;
                    mask.fill_path(&PathBuilder::from_rect(area), FillRule::Winding, true, whole);
                    map.fill_path(&path, &paint(&color), FillRule::Winding, whole, Some(&mask));
                }
            }
            Shape::Stroke(path, width) => {
                let stroke = Stroke { width: width.max(1.0), ..Default::default() };
                map.stroke_path(&path, &paint(&color), &stroke, whole, None);
            }
        }
    }
    let light = u32::from(color.r()) + u32::from(color.g()) + u32::from(color.b()) > 384;
    if light {
        // Thin light letters fade away on a dark page. Text is made stronger in the same way.
        for p in map.data_mut().as_chunks_mut::<4>().0 {
            let a = f32::from(p[3]) / 255.0;
            if a > 0.0 && a < 1.0 {
                p.iter_mut().for_each(|x| *x = (f32::from(*x) * (2.0 - a)).round() as u8);
            }
        }
    }
    let size = [map.width() as usize, map.height() as usize];
    let image = ColorImage::from_rgba_premultiplied(size, map.data());
    let scale = ctx.pixels_per_point();
    Some(Formula {
        texture: ctx.load_texture("formula", image, TextureOptions::LINEAR),
        size: vec2(size[0] as f32, size[1] as f32) / scale,
        margin: Vec2::splat(margin) / scale,
        up: up / scale,
        down: down / scale,
        width: width / scale,
        tag: None,
    })
}

/// A formula for a web page.
pub struct Written {
    /// Drawings in SVG that are as large as the text around them asks for.
    pub svg: String,
    pub number: Option<String>,
    /// For programs that read a page aloud, and for copying.
    pub mathml: String,
}

/// Turns a formula into something that looks the same in every browser.
pub fn write(tex: &str, display: bool) -> Result<Written, String> {
    let set = typeset(tex, display)?;
    let mut faces = Faces::new();
    let mut svg = |layout: &Layout| to_svg(&mut faces, layout, &set.odd);
    let number = set.layout.tag.as_ref().map(|t| svg(t));
    let svg = svg(&set.layout);
    let mathml = safely(tex, move |context, tex| {
        let output = katex_native::katex::OutputFormat::Mathml;
        let settings = Settings::builder().display_mode(display).output(output).build();
        let html = katex_native::katex::render_to_string(context, tex, &settings);
        let html = html.map_err(|e| message(&e.to_string()))?;
        // Only the formula itself is wanted, not what is around it.
        let part = html.find("<math").zip(html.rfind("</math>"));
        part.map(|(a, b)| html[a..b + 7].to_owned()).ok_or_else(|| "It has no words".to_owned())
    });
    Ok(Written { svg, number, mathml: mathml.unwrap_or_default() })
}

fn to_svg(faces: &mut Faces, layout: &Layout, odd: &HashMap<char, f32>) -> String {
    // Enough units to write everything down with one digit after the point.
    const EM: f32 = 100.0;
    let (up, down, wide) = (layout.height as f32, layout.depth as f32, layout.width as f32);
    let size = |x: f32| short(x * SCALE, 3);
    let mut out = format!(
        "<svg width=\"{}em\" height=\"{}em\" viewBox=\"0 {} {} {}\" style=\"vertical-align:{}em\" \
         fill=\"currentColor\" aria-hidden=\"true\">",
        size(wide),
        size(up + down),
        short(-up * EM, 1),
        short(wide * EM, 1),
        short((up + down) * EM, 1),
        size(-down),
    );
    for (shape, color) in shapes(faces, layout, odd, EM, (0.0, 0.0)) {
        let color = color.map(|c| {
            let clear = short(f32::from(c.a) / 255.0, 2);
            let clear = if c.a < 255 { format!("\" opacity=\"{clear}") } else { String::new() };
            format!("#{:02x}{:02x}{:02x}{clear}", c.r, c.g, c.b)
        });
        let fill = color.as_ref().map_or(String::new(), |c| format!(" fill=\"{c}\""));
        out.push_str(&match shape {
            Shape::Fill(path) => format!("<path{fill} d=\"{}\"/>", outline(&path)),
            Shape::Bar(at) => {
                let [x, y, w, h] = at.map(|v| short(v, 1));
                format!("<rect{fill} x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\"/>")
            }
            Shape::Within(path, at) => {
                // A drawing in a drawing hides what is outside of it.
                let [x, y, w, h] = at.map(|v| short(v, 1));
                format!(
                    "<svg{fill} x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" \
                     viewBox=\"{x} {y} {w} {h}\"><path d=\"{}\"/></svg>",
                    outline(&path)
                )
            }
            Shape::Stroke(path, width) => format!(
                "<path fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" d=\"{}\"/>",
                color.as_deref().unwrap_or("currentColor"),
                short(width, 1),
                outline(&path)
            ),
        });
    }
    out.push_str("</svg>");
    out
}

/// A number without digits that nobody needs.
pub fn short(x: f32, digits: i32) -> f32 {
    let unit = 10f32.powi(digits);
    // Adding zero turns -0 into 0.
    (x * unit).round() / unit + 0.0
}

/// A path as it is written in SVG.
fn outline(path: &Path) -> String {
    let mut out = String::new();
    for s in path.segments() {
        let (letter, points) = match s {
            PathSegment::MoveTo(p) => ('M', vec![p]),
            PathSegment::LineTo(p) => ('L', vec![p]),
            PathSegment::QuadTo(a, p) => ('Q', vec![a, p]),
            PathSegment::CubicTo(a, b, p) => ('C', vec![a, b, p]),
            PathSegment::Close => ('Z', Vec::new()),
        };
        out.push(letter);
        for (i, p) in points.iter().enumerate() {
            let gap = if i > 0 { " " } else { "" };
            out.push_str(&format!("{gap}{} {}", short(p.x, 1), short(p.y, 1)));
        }
    }
    out
}

/// The outline of a letter or an icon as a path in SVG, for letters of the given size that stand
/// at the bottom of a line.
pub fn glyph(face: &Face, letter: char, size: f32) -> Option<String> {
    let unit = size / f32::from(face.units_per_em());
    let y = size + f32::from(face.descender()) * unit;
    let mut pen = Pen { path: PathBuilder::new(), x: 0.0, y, scale: vec2(unit, unit) };
    face.outline_glyph(face.glyph_index(letter)?, &mut pen)?;
    Some(outline(&pen.path.finish()?))
}

/// Moves the edges of thin lines onto pixels, so that they do not blur.
fn sharp(at: f32, size: f32) -> (f32, f32) {
    if size >= 3.0 {
        return (at, size);
    }
    let new = size.round().max(1.0);
    ((at + (size - new) / 2.0).round(), new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_are_typeset() {
        for tex in [
            "x^2",
            r"\frac{a}{b}",
            r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}",
            r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}",
            r"\begin{aligned} a &= b \\ &= c \end{aligned}",
            r"\text{prędkość światła}",
        ] {
            let layout = typeset(tex, true).unwrap_or_else(|e| panic!("{tex}: {e}"));
            let layout = &layout.layout;
            assert!(layout.width > 0.0 && !layout.items.is_empty(), "{tex}");
        }
        assert!(typeset(r"x \tag{1}", true).unwrap().layout.tag.is_some());
        // These are as wide as the letters they are made of.
        let width = |tex: &str| typeset(tex, false).unwrap().layout.width;
        let (a, b) = (width(r"\text{łąkę} x_{\text{Ł}}"), width(r"\text{lake} x_{\text{L}}"));
        assert!((a - b).abs() < 0.01, "{a} {b}");
        for (tex, want) in [
            (r"\frac{a", "Unexpected end of input in a macro argument"),
            (r"\nonsense", "Undefined control sequence"),
        ] {
            let e = typeset(tex, false).unwrap_err();
            assert!(e.contains(want), "{tex}: {e}");
        }
    }

    #[test]
    fn formulas_become_drawings() {
        let w = write(r"\frac{\textcolor{red}{a}}{\sqrt{b}} \tag{7}", true).unwrap();
        for part in ["<path fill=\"#ff0000\" d=\"M", "<rect", "viewBox", "style=\"vertical-align:-"]
        {
            assert!(w.svg.contains(part), "{part}: {}", w.svg);
        }
        assert!(w.number.is_some_and(|n| n.contains("<path d=")));
        assert!(w.mathml.starts_with("<math") && w.mathml.contains("<mfrac>"), "{}", w.mathml);
        assert!(w.mathml.contains("application/x-tex") && w.mathml.ends_with("</math>"));
        // It is a drawing that can be read.
        let svg = w.svg.replacen("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", 1);
        assert!(crate::svg::size(&svg).is_some());
        assert!(write(r"\nonsense", false).is_err());
        assert_eq!([1.0, 0.25, -0.04].map(|x| short(x, 1).to_string()), ["1", "0.3", "0"]);
    }

    #[test]
    fn deep_nesting_is_no_danger() {
        let n = LONGEST;
        for (a, b, c) in [
            ("{", "x", "}"),
            (r"\sqrt{", "x", "}"),
            (r"\sqrt", " x", ""),
            ("x^{", "x", "}"),
            (r"\left(", "x", r"\right)"),
            (r"\frac1{", "x", "}"),
            (r"\text{", "x", "}"),
            (r"\begin{matrix}", "x", r"\end{matrix}"),
        ] {
            let times = (n - b.len()) / (a.len() + c.len());
            let tex = format!("{}{b}{}", a.repeat(times), c.repeat(times));
            let _ = typeset(&tex, true);
            let _ = typeset(&a.repeat(n / a.len()), false);
        }
        assert!(typeset(&"x".repeat(n + 1), true).is_err());
        assert!(typeset("x", true).is_ok());
    }
}
