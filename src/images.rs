//! Pictures in notes. They are read in the background, and only as large as they are shown.

use crate::diagram::Diagrams;
use crate::math::Formulas;
use crate::pdf::{self, Paper, Papers, Trouble};
use crate::svg::{self, Drawing};
use crate::theme::{Palette, contrast};
use eframe::egui::{
    Color32, ColorImage, Context, Image, Rect, Stroke, StrokeKind, TextureHandle, TextureOptions,
    Ui, Vec2, vec2,
};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::io::{BufReader, Read};
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
use std::time::Duration;

/// Pictures that are out of sight are forgotten when all of them need more memory than this.
const ROOM: usize = 256 << 20;
/// How long a picture takes to appear, unless it was there at once.
const FADE: f64 = 0.12;
/// How many copies of a picture in different sizes are kept.
const SIZES: usize = 3;
/// What is put behind pictures that cannot be read on the page.
const PAPER: [Color32; 2] = [Color32::from_gray(0x22), Color32::from_gray(0xf6)];
/// Drawings can have parts in parts in parts, which takes a lot of stack.
const STACK: usize = 64 << 20;
/// The most pixels of a drawing.
const PIXELS: f32 = 30e6;

/// Everything in notes that is drawn as a picture.
#[derive(Default)]
pub struct Images {
    files: RefCell<Files>,
    pub formulas: Formulas,
    pub diagrams: Diagrams,
}

impl Images {
    /// The size of a picture in pixels, or `None` if it cannot be shown.
    pub fn size(&self, path: &Path) -> Option<Vec2> {
        let mut files = self.files.borrow_mut();
        if let Some(file) = files.all.get(path) {
            return file.size;
        }
        let size = match pdf::split(path) {
            // Large files are not read right here. Their pages may turn out to be different.
            Some((file, n)) => files.papers.size(file, n),
            None => measure(path),
        };
        files.add(path, size, None);
        size
    }

    /// A PDF file, once it was read.
    pub fn paper(&self, ctx: &Context, file: &Path) -> Option<Result<Arc<Paper>, Trouble>> {
        let first = pdf::page(file, 0);
        let known = || self.files.borrow().papers.known(file);
        if known().is_none() {
            // Whoever paints a page reads the file first.
            self.show(ctx, &first, 1.0);
        }
        known().or_else(|| self.size(&first).is_none().then_some(Err(Trouble::Missing)))
    }

    /// Makes a drawing known that is not in a file, under a name that ends like one.
    pub fn add(&self, name: &Path, svg: &Arc<str>, size: Vec2) {
        let mut files = self.files.borrow_mut();
        if !files.all.contains_key(name) {
            files.add(name, Some(size), Some(svg.clone()));
        }
    }

    /// Changes when there is something new to show that needs another amount of space.
    pub fn news(&self, ctx: &Context) -> u64 {
        self.diagrams.news(ctx) + self.files.borrow().changes
    }

    /// A PDF file, if it was read already.
    pub fn known(&self, file: &Path) -> Option<Arc<Paper>> {
        self.files.borrow().papers.known(file)?.ok()
    }

    /// The picture as it is shown with a width in pixels. `None` until it was read.
    pub fn show(&self, ctx: &Context, path: &Path, width: f32) -> Option<Shown> {
        let size = self.size(path)?;
        self.files.borrow_mut().show(ctx, path, size, width)
    }

    /// Paints a picture that is sharp up to a width, or the space for it while it is being read.
    pub fn paint(&self, ui: &Ui, path: &Path, rect: Rect, width: f32, p: &Palette) {
        let found = self.show(ui.ctx(), path, width * ui.pixels_per_point());
        let shown = found.as_ref().map_or(0.0, |f| f.appeared);
        if pdf::split(path).is_some() {
            return self.page(ui, path, rect, width, p, || {});
        }
        if shown < 1.0 {
            ui.painter().rect_filled(rect, 6, p.inset.gamma_multiply(1.0 - shown));
        }
        let Some(found) = found else { return };
        let mut area = rect;
        if let Some(paper) = found.reads.paper(p.dark) {
            ui.painter().rect_filled(rect, 6, paper.gamma_multiply(shown));
            area = rect.scale_from_center(1.0 - 2.0 * (10.0 / rect.size().max_elem()).min(0.04));
        }
        let image = Image::new((found.texture.id(), area.size()));
        let image = image.tint(Color32::WHITE.gamma_multiply(shown));
        image.corner_radius(6).paint_at(ui, area);
    }

    /// Paints a page of a PDF. What `marks` paints is behind the letters, like with a real marker.
    pub fn page(
        &self,
        ui: &Ui,
        page: &Path,
        rect: Rect,
        width: f32,
        p: &Palette,
        marks: impl FnOnce(),
    ) {
        let dark = self.files.borrow().dark;
        // Pure white letters would be too much on dark paper.
        let calm = Color32::from_rgb(p.page.r(), p.page.g(), p.page.b());
        let (paper, light) = if dark { (calm, 0.88) } else { (Color32::WHITE, 1.0) };
        ui.painter().rect_filled(rect, 3, paper);
        marks();
        if let Some(found) = self.show(ui.ctx(), page, width * ui.pixels_per_point()) {
            let image = Image::new((found.texture.id(), rect.size()));
            let image = image.tint(Color32::WHITE.gamma_multiply(found.appeared * light));
            image.corner_radius(3).paint_at(ui, rect);
        }
        let line = Stroke::new(1.0, p.line);
        ui.painter().rect_stroke(rect, 3, line, StrokeKind::Outside);
    }

    /// A picture in its full size, to be used elsewhere, on paper if it should not be seen through.
    pub fn whole(&self, path: &Path, paper: Option<Color32>) -> Option<ColorImage> {
        let size = self.size(path)?;
        let svg = self.files.borrow().all.get(path).and_then(|f| f.svg.clone());
        let papers = self.files.borrow().papers.clone();
        // Drawings are often shown larger than they are.
        let width = if is_sharp(path) { exact(size, size.x * 2.0, 8192.0) } else { u32::MAX };
        let job = Job { path: path.to_owned(), svg, version: 0, width, papers, dark: false };
        let image = job.read()?.image;
        let paper = paper.or(pdf::split(path).map(|_| Color32::WHITE));
        let Some(paper) = paper else { return Some(image) };
        let paper = Color32::from_rgb(paper.r(), paper.g(), paper.b());
        let pixels = image.pixels().iter().map(|c| paper.blend(*c)).collect();
        Some(ColorImage::new(image.resolution(), pixels))
    }

    pub fn clear(&mut self) {
        let mut files = self.files.borrow_mut();
        files.all.clear();
        files.papers = Papers::default();
    }

    /// Whether pages of PDF files have dark paper, for as long as the theme is dark too.
    pub fn darken_pages(&mut self, dark: bool) {
        let files = self.files.get_mut();
        if files.dark == dark {
            return;
        }
        files.dark = dark;
        for (_, page) in files.all.iter_mut().filter(|f| pdf::split(f.0).is_some()) {
            files.count += 1;
            page.version = files.count;
            page.sheets.clear();
        }
    }

    /// Reads a picture again the next time it is shown.
    pub fn forget(&mut self, path: &Path) {
        let mut files = self.files.borrow_mut();
        files.papers.forget(path);
        let before = files.all.len();
        // The pages of a file go with it.
        files.all.retain(|p, _| !p.starts_with(path));
        if files.all.len() != before {
            files.changes += 1;
        }
    }
}

pub struct Shown {
    pub texture: TextureHandle,
    /// How much of it can be seen yet, from 0 to 1.
    pub appeared: f32,
    pub reads: Reads,
}

/// Where a picture can be read that lets the page shine through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reads {
    on_dark: bool,
    on_light: bool,
}

impl Reads {
    const ANYWHERE: Self = Self { on_dark: true, on_light: true };

    fn new(picture: &ColorImage) -> Self {
        let step = (picture.pixels().len() / 40_000).max(1);
        let (mut all, mut clear, mut solid, mut dark, mut light) = (0, 0, 0, 0, 0);
        for c in picture.pixels().iter().step_by(step) {
            all += 1;
            clear += usize::from(c.a() < 30);
            if c.a() > 200 {
                solid += 1;
                dark += usize::from(contrast(*c, PAPER[0]) < 2.2);
                light += usize::from(contrast(*c, PAPER[1]) < 1.6);
            }
        }
        let seen = |lost: usize| clear * 50 < all || lost * 3 < solid;
        Self { on_dark: seen(dark), on_light: seen(light) }
    }

    /// What has to be behind the picture, unless it can be read on the page.
    pub fn paper(self, dark: bool) -> Option<Color32> {
        match dark {
            true if !self.on_dark => Some(PAPER[1]),
            false if !self.on_light => Some(PAPER[0]),
            _ => None,
        }
    }
}

struct File {
    size: Option<Vec2>,
    /// A drawing that is not on the disk.
    svg: Option<Arc<str>>,
    /// Tells the pictures of a file apart that was changed.
    version: u64,
    /// By their width in pixels.
    sheets: HashMap<u32, Sheet>,
}

enum Sheet {
    Asked,
    Ready { texture: TextureHandle, reads: Reads, since: f64, used: u64 },
}

impl Sheet {
    fn used(&self) -> Option<u64> {
        match self {
            Self::Asked => None,
            Self::Ready { used, .. } => Some(*used),
        }
    }
}

#[derive(Default)]
struct Files {
    all: HashMap<PathBuf, File>,
    papers: Papers,
    /// Whether pages of PDF files are dark, with light letters.
    dark: bool,
    readers: Option<Readers>,
    /// How many files there were.
    count: u64,
    /// How often one of them changed its size.
    changes: u64,
}

impl Files {
    fn add(&mut self, path: &Path, size: Option<Vec2>, svg: Option<Arc<str>>) {
        self.count += 1;
        let file = File { size, svg, version: self.count, sheets: HashMap::new() };
        self.all.insert(path.to_owned(), file);
    }

    fn show(&mut self, ctx: &Context, path: &Path, size: Vec2, width: f32) -> Option<Shown> {
        let (now, side) = ctx.input(|i| (i.time, i.max_texture_side));
        let frame = ctx.cumulative_pass_nr();
        self.listen(ctx, Duration::ZERO, now);
        let width = if is_sharp(path) {
            exact(size, width, side as f32)
        } else {
            enough(size, width, side as f32)
        };
        let file = self.all.get_mut(path)?;
        if let Entry::Vacant(place) = file.sheets.entry(width) {
            place.insert(Sheet::Asked);
            let (svg, version, papers) = (file.svg.clone(), file.version, self.papers.clone());
            let job = Job { path: path.to_owned(), svg, version, width, papers, dark: self.dark };
            self.readers.get_or_insert_with(|| Readers::new(ctx)).ask(job);
            // Tests see everything at once.
            let wait = if cfg!(test) { Duration::from_secs(10) } else { Duration::ZERO };
            self.listen(ctx, wait, f64::NEG_INFINITY);
            self.tidy_up(frame, ROOM);
        }
        // Until the right one is there, another one will do.
        let sheets = &mut self.all.get_mut(path)?.sheets;
        let near = sheets.iter().filter(|s| s.1.used().is_some());
        let near = near.map(|s| *s.0).min_by_key(|w| w.abs_diff(width))?;
        let Some(Sheet::Ready { texture, reads, since, used }) = sheets.get_mut(&near) else {
            return None;
        };
        *used = frame;
        let appeared = ((now - *since) / FADE).clamp(0.0, 1.0) as f32;
        if appeared < 1.0 {
            ctx.request_repaint();
        }
        Some(Shown { texture: texture.clone(), appeared, reads: *reads })
    }

    /// Takes over what was read in the meantime, and waits a while for the first of it.
    fn listen(&mut self, ctx: &Context, wait: Duration, now: f64) {
        let Some(readers) = &self.readers else { return };
        let first = if wait.is_zero() { None } else { readers.done.recv_timeout(wait).ok() };
        for (job, picture) in first.into_iter().chain(readers.done.try_iter()) {
            let file = self.all.get_mut(&job.path).filter(|f| f.version == job.version);
            let Some(file) = file else { continue };
            // The beginning of a file may promise something else than the rest of it holds.
            let size = picture.as_ref().map(|p| p.size);
            if size != file.size {
                file.size = size;
                self.changes += 1;
                ctx.request_repaint();
            }
            let Some(picture) = picture else { continue };
            let name = job.path.to_string_lossy();
            let texture = ctx.load_texture(name, picture.image, TextureOptions::LINEAR);
            let ready = file.sheets.iter().filter_map(|(w, s)| Some((s.used()?, *w)));
            let ready: Vec<_> = ready.collect();
            // Only the first one appears slowly. Others are the same in another size.
            let since = if ready.is_empty() { now } else { f64::NEG_INFINITY };
            if ready.len() >= SIZES
                && let Some((_, oldest)) = ready.into_iter().min()
            {
                file.sheets.remove(&oldest);
            }
            let used = ctx.cumulative_pass_nr();
            let sheet = Sheet::Ready { texture, reads: picture.reads, since, used };
            file.sheets.insert(job.width, sheet);
        }
    }

    /// Makes room by forgetting what was not on the screen for the longest time.
    fn tidy_up(&mut self, frame: u64, room: usize) {
        let mut ready = Vec::new();
        for (path, file) in &self.all {
            for (width, sheet) in &file.sheets {
                if let Sheet::Ready { texture, used, .. } = sheet {
                    ready.push((*used, texture.byte_size(), path.clone(), *width));
                }
            }
        }
        let mut all: usize = ready.iter().map(|r| r.1).sum();
        ready.sort_unstable();
        for (used, bytes, path, width) in ready {
            if all <= room || used + 2 >= frame {
                return;
            }
            all -= bytes;
            if let Some(file) = self.all.get_mut(&path) {
                file.sheets.remove(&width);
            }
        }
    }
}

/// The width of a photo that was halved as often as possible and still has enough pixels.
/// Another size of the page then rarely needs another copy.
fn enough(size: Vec2, width: f32, side: f32) -> u32 {
    let fits = (size.x / width.max(1.0)).log2().floor().max(0.0);
    let must = (size.max_elem() / side.max(1.0)).log2().ceil().max(0.0);
    (size.x / fits.max(must).exp2()).ceil().max(1.0) as u32
}

/// The width of a drawing, which can be painted in any size, unless it gets too large.
fn exact(size: Vec2, width: f32, side: f32) -> u32 {
    let most = (side / size.max_elem() * size.x).min((PIXELS * size.x / size.y).sqrt());
    width.min(most).round().max(1.0) as u32
}

pub fn is_drawing(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

/// Whether something can be painted in any size without getting blurry.
pub fn is_sharp(path: &Path) -> bool {
    is_drawing(path) || pdf::split(path).is_some()
}

struct Job {
    path: PathBuf,
    svg: Option<Arc<str>>,
    version: u64,
    width: u32,
    papers: Papers,
    dark: bool,
}

impl Job {
    fn read(&self) -> Option<Picture> {
        match &self.svg {
            // It was made in the colors of the page.
            Some(svg) => {
                let picture = paint(svg, true, self.width)?;
                Some(Picture { reads: Reads::ANYWHERE, ..picture })
            }
            None => read(&self.path, self.width, &self.papers, self.dark),
        }
    }
}

struct Picture {
    image: ColorImage,
    reads: Reads,
    /// The size of the original.
    size: Vec2,
}

#[derive(Default)]
struct Queue {
    jobs: Mutex<(Vec<Job>, bool)>,
    news: Condvar,
}

/// Threads that read pictures, the latest one first.
struct Readers {
    queue: Arc<Queue>,
    done: mpsc::Receiver<(Job, Option<Picture>)>,
}

impl Readers {
    fn new(ctx: &Context) -> Self {
        let queue = Arc::new(Queue::default());
        let (tell, done) = mpsc::channel();
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        for _ in 0..cores.saturating_sub(1).clamp(1, 3) {
            let (queue, tell, ctx) = (queue.clone(), tell.clone(), ctx.clone());
            let work = move || {
                while let Some(job) = queue.next() {
                    let picture = catch_unwind(|| job.read()).ok().flatten();
                    if tell.send((job, picture)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            };
            // Without any threads, pictures just never appear.
            let _ =
                std::thread::Builder::new().name("pictures".into()).stack_size(STACK).spawn(work);
        }
        Self { queue, done }
    }

    fn ask(&self, job: Job) {
        self.queue.jobs.lock().unwrap_or_else(PoisonError::into_inner).0.push(job);
        self.queue.news.notify_one();
    }
}

impl Drop for Readers {
    fn drop(&mut self) {
        self.queue.jobs.lock().unwrap_or_else(PoisonError::into_inner).1 = true;
        self.queue.news.notify_all();
    }
}

impl Queue {
    /// Waits for something to do. `None` means that nobody needs pictures any more.
    fn next(&self) -> Option<Job> {
        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if jobs.1 {
                return None;
            }
            if let Some(job) = jobs.0.pop() {
                return Some(job);
            }
            jobs = self.news.wait(jobs).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Opens a picture, and finds out how the camera was held.
fn open(path: &Path) -> Option<(impl ImageDecoder + use<>, Orientation)> {
    let reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    Some((decoder, turned))
}

fn across(turned: Orientation) -> bool {
    use Orientation::{Rotate90, Rotate90FlipH, Rotate270, Rotate270FlipH};
    matches!(turned, Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH)
}

/// The size of a picture, for which only its beginning has to be read.
pub fn measure(path: &Path) -> Option<Vec2> {
    if let Some((file, n)) = pdf::split(path) {
        return Papers::default().read(file).ok()?.pages.get(n).copied();
    }
    if is_drawing(path) {
        let mut start = String::new();
        // Comments and the like come before the size.
        let file = std::fs::File::open(path).ok()?.take(16 << 10);
        BufReader::new(file).read_to_string(&mut start).ok();
        return svg::size(&start).or(Some(vec2(300.0, 150.0)));
    }
    let (decoder, turned) = open(path)?;
    let (w, h) = decoder.dimensions();
    let size = vec2(w as f32, h as f32);
    Some(if across(turned) { size.yx() } else { size }).filter(|s| s.min_elem() >= 1.0)
}

/// A picture that is not wider than asked for, and stands upright.
pub fn reduced(path: &Path, width: u32) -> Option<ColorImage> {
    read(path, width, &Papers::default(), false).map(|p| p.image)
}

fn paint(svg: &str, trim: bool, width: u32) -> Option<Picture> {
    let drawing = Drawing::new(svg, trim).ok()?;
    let image = drawing.paint(drawing.scale(width as f32 / drawing.size.x))?;
    Some(Picture { reads: Reads::new(&image), image, size: drawing.size })
}

/// A page without the white of its paper. In front of white it looks the same as before. In front
/// of something dark, what was dark has to be light, but colors stay what they are.
fn ink(page: &ColorImage, dark: bool) -> ColorImage {
    let ink = |c: &Color32| {
        let (white, most) = (c.r().min(c.g()).min(c.b()), c.r().max(c.g()).max(c.b()));
        let light = if dark { 255 - most } else { 0 };
        let [r, g, b] = [c.r(), c.g(), c.b()].map(|c| c - white + light);
        Color32::from_rgba_premultiplied(r, g, b, 255 - white)
    };
    ColorImage::new(page.resolution(), page.pixels().iter().map(ink).collect())
}

fn read(path: &Path, width: u32, papers: &Papers, dark: bool) -> Option<Picture> {
    if let Some((file, n)) = pdf::split(path) {
        let paper = papers.read(file).ok()?;
        let (size, image) = (*paper.pages.get(n)?, ink(&paper.paint(n, width)?, dark));
        // Whoever sees a page can also select what is on it.
        paper.write_out(n);
        return Some(Picture { reads: Reads::ANYWHERE, image, size });
    }
    if is_drawing(path) {
        return paint(&std::fs::read_to_string(path).ok()?, false, width);
    }
    let (decoder, turned) = open(path)?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    let (w, h) = (picture.width(), picture.height());
    let size = vec2(w as f32, h as f32);
    let size = if across(turned) { size.yx() } else { size };
    let scale = f64::from(width) / f64::from(size.x);
    if scale < 1.0 {
        let less = |n: u32| (f64::from(n) * scale).round().max(1.0) as u32;
        picture = picture.thumbnail_exact(less(w), less(h));
    }
    picture.apply_orientation(turned);
    let rgba = picture.into_rgba8();
    let pixels = [rgba.width() as usize, rgba.height() as usize];
    let image = ColorImage::from_rgba_unmultiplied(pixels, &rgba);
    Some(Picture { reads: Reads::new(&image), image, size })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder};

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flint-images-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn photos_are_turned_like_the_camera() {
        let dir = folder("turned");
        // The left half is black. After a turn to the right it is at the top.
        let pixels: Vec<u8> = (0..32 * 16).map(|i| if i % 32 < 16 { 0 } else { 255 }).collect();
        // A block of metadata in which only the orientation is set.
        let exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
        let path = dir.join("photo.jpg");
        let mut encoder = JpegEncoder::new(std::fs::File::create(&path).unwrap());
        encoder.set_exif_metadata(exif).unwrap();
        encoder.write_image(&pixels, 32, 16, ExtendedColorType::L8).unwrap();
        assert_eq!(measure(&path), Some(vec2(16.0, 32.0)));
        for width in [16, 8] {
            let Picture { image: picture, size, .. } =
                read(&path, width, &Papers::default(), false).unwrap();
            let [w, h] = picture.resolution();
            assert_eq!(([w, h], size), ([width as usize, width as usize * 2], vec2(16.0, 32.0)));
            assert!(picture[(w / 2, h / 8)].r() < 40 && picture[(w / 2, h - 2)].r() > 200);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pictures_are_only_as_large_as_needed() {
        assert_eq!(enough(vec2(4000.0, 3000.0), 4000.0, 8192.0), 4000);
        assert_eq!(enough(vec2(4000.0, 3000.0), 1999.0, 8192.0), 2000);
        assert_eq!(enough(vec2(4000.0, 3000.0), 700.0, 8192.0), 1000);
        assert_eq!(enough(vec2(16.0, 9000.0), 16.0, 2048.0), 2);
        assert_eq!(enough(vec2(100.0, 100.0), 700.0, 8192.0), 100);
        assert_eq!(exact(vec2(100.0, 100.0), 700.0, 8192.0), 700);
        assert_eq!(exact(vec2(100.0, 200.0), 7000.0, 8192.0), 3873);
        let dir = folder("levels");
        let path = dir.join("a.png");
        image::RgbImage::new(1000, 500).save(&path).unwrap();
        let (ctx, mut images) = (Context::default(), Images::default());
        assert_eq!(images.size(&path), Some(vec2(1000.0, 500.0)));
        let wide = |width: f32| {
            let shown = images.show(&ctx, &path, width).unwrap();
            assert_eq!(shown.appeared, 1.0);
            shown.texture.resolution()[0]
        };
        assert_eq!([wide(200.0), wide(900.0), wide(200.0)], [250, 1000, 250]);
        assert_eq!(images.size(&dir.join("none.png")), None);
        // Half of a file still tells its size, but cannot be shown.
        let whole = std::fs::read(&path).unwrap();
        let half = dir.join("half.png");
        std::fs::write(&half, &whole[..60]).unwrap();
        assert_eq!(images.size(&half), Some(vec2(1000.0, 500.0)));
        let news = images.news(&ctx);
        assert!(images.show(&ctx, &half, 100.0).is_none());
        assert_eq!((images.size(&half), images.news(&ctx)), (None, news + 1));
        // Something else was saved under the same name.
        image::RgbImage::new(30, 40).save(&path).unwrap();
        assert_eq!(images.size(&path), Some(vec2(1000.0, 500.0)));
        images.forget(&path);
        assert_eq!(images.size(&path), Some(vec2(30.0, 40.0)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn drawings_are_sharp_in_every_size() {
        let dir = folder("drawings");
        let path = dir.join("a.SVG");
        let square = r##"<rect x="10" width="10" height="10" fill="#ff0000"/></svg>"##;
        let start = "<?xml version='1.0'?><!-- <svg> --><svg xmlns='http://www.w3.org/2000/svg'";
        std::fs::write(&path, format!("{start} viewBox='0 0 20 10'>{square}")).unwrap();
        let (ctx, mut images) = (Context::default(), Images::default());
        assert_eq!(images.size(&path), Some(vec2(20.0, 10.0)));
        for width in [20, 333, 1000, 40, 50] {
            let shown = images.show(&ctx, &path, width as f32).unwrap();
            assert_eq!(shown.texture.resolution()[0], width);
        }
        assert_eq!(images.files.borrow().all[&path].sheets.len(), SIZES);
        // Its size is only known after it was painted.
        std::fs::write(&path, format!("{start} width='50%'>{square}")).unwrap();
        images.forget(&path);
        let (guess, news) = (images.size(&path), images.news(&ctx));
        assert!(images.show(&ctx, &path, 60.0).is_some());
        assert_ne!(images.size(&path), guess);
        assert_eq!(images.news(&ctx), news + 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pages_look_the_same_without_their_paper() {
        let colors = [0x000000, 0xffffff, 0x808080, 0xc89664, 0xffff00, 0x0a0b0c];
        let color = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
        let page = ColorImage::new([6, 1], colors.map(color).to_vec());
        // On dark paper letters are light, and a color is still the same color.
        let night = ink(&page, true);
        assert_eq!(night.pixels()[..2], [Color32::WHITE, Color32::TRANSPARENT]);
        assert_eq!(night.pixels()[4], Color32::from_rgb(255, 255, 0));
        let ink = ink(&page, false);
        assert_eq!(ink.pixels()[..2], [Color32::BLACK, Color32::TRANSPARENT]);
        for (new, old) in ink.pixels().iter().zip(page.pixels()) {
            let new = Color32::WHITE.blend(*new);
            let far = |f: fn(&Color32) -> u8| f(&new).abs_diff(f(old));
            assert!(far(Color32::r).max(far(Color32::g)).max(far(Color32::b)) <= 1, "{new:?}");
        }
    }

    #[test]
    fn some_pictures_need_paper() {
        let paper = |page: Color32, ink: Color32| {
            let pixels = (0..100).map(|i| if i % 5 == 0 { ink } else { page }).collect();
            let reads = Reads::new(&ColorImage::new([10, 10], pixels));
            [reads.paper(true), reads.paper(false)]
        };
        let (none, black, white) = (Color32::TRANSPARENT, Color32::BLACK, Color32::WHITE);
        assert_eq!(paper(none, black), [Some(PAPER[1]), None]);
        assert_eq!(paper(none, Color32::from_rgb(0, 0, 0x60)), [Some(PAPER[1]), None]);
        assert_eq!(paper(none, white), [None, Some(PAPER[0])]);
        assert_eq!(paper(none, Color32::from_rgb(0xd0, 0x50, 0x50)), [None; 2]);
        assert_eq!(paper(white, black), [None; 2]);
        assert_eq!(paper(black, white), [None; 2]);
    }

    #[test]
    fn what_is_out_of_sight_makes_room() {
        let ctx = Context::default();
        let mut files = Files::default();
        for i in 0..4u32 {
            let picture = ColorImage::filled([16, 16], Color32::BLACK);
            let texture = ctx.load_texture("x", picture, TextureOptions::LINEAR);
            let reads = Reads::ANYWHERE;
            let sheet = Sheet::Ready { texture, reads, since: 0.0, used: u64::from(i) };
            let file = File { size: None, svg: None, version: 0, sheets: [(0, sheet)].into() };
            files.all.insert(PathBuf::from(i.to_string()), file);
        }
        let left = |files: &Files| {
            let some = |i: &u32| !files.all[Path::new(&i.to_string())].sheets.is_empty();
            (0..4u32).filter(some).collect::<Vec<_>>()
        };
        // Each of them needs a kilobyte.
        files.tidy_up(3, 2048);
        assert_eq!(left(&files), [1, 2, 3]);
        files.tidy_up(100, 2048);
        assert_eq!(left(&files), [2, 3]);
    }
}
