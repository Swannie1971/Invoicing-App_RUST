//! A small drawing surface that behaves like the parts of PDFKit the original app uses:
//! top-left coordinates on US Letter pages, the two Helvetica fonts, text with PDFKit's
//! wrapping and alignment, rectangles, lines, rounded rectangles, see-through fills, rotation
//! and images. The PDF operators are written the same way PDFKit writes them, so the
//! generators can be ported line by line and the pages come out the same.

use std::collections::BTreeSet;

use pdf_writer::{Filter, Finish, Name, Pdf, Rect, Ref};
use unicode_linebreak::{BreakOpportunity, linebreaks};

use super::afm::{Font, Metrics, encode};

pub const PAGE_WIDTH: f64 = 612.0;
pub const PAGE_HEIGHT: f64 = 792.0;
/// PDFKit's default page margin (the invoice and statement use it; the price check uses 40).
pub const MARGIN: f64 = 50.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Right,
    Center,
}

/// Options for `text`, as in PDFKit.
#[derive(Clone, Copy, Debug)]
pub struct TextOptions {
    pub width: Option<f64>,
    pub align: Align,
    /// `lineBreak: false`: no default width (the text only wraps if a width is given).
    pub line_break: bool,
}

impl Default for TextOptions {
    fn default() -> Self {
        Self { width: None, align: Align::Left, line_break: true }
    }
}

impl TextOptions {
    pub fn width(width: f64) -> Self {
        Self { width: Some(width), ..Default::default() }
    }
    pub fn right(width: f64) -> Self {
        Self { width: Some(width), align: Align::Right, ..Default::default() }
    }
    pub fn center(width: f64) -> Self {
        Self { width: Some(width), align: Align::Center, ..Default::default() }
    }
    pub fn no_break(mut self) -> Self {
        self.line_break = false;
        self
    }
}

pub type ImageId = usize;

enum ImageData {
    /// JPEG file bytes, embedded as they are.
    Jpeg { data: Vec<u8>, gray: bool },
    /// Decoded pixels (RGB) and an optional alpha channel.
    Pixels { rgb: Vec<u8>, alpha: Option<Vec<u8>> },
}

struct Image {
    width: u32,
    height: u32,
    data: ImageData,
}

#[derive(Default)]
struct Page {
    content: String,
    fonts: BTreeSet<u8>,
    images: BTreeSet<ImageId>,
    opacities: BTreeSet<usize>,
}

pub struct Document {
    pages: Vec<Page>,
    current: usize,
    pub x: f64,
    pub y: f64,
    font: Font,
    font_size: f64,
    images: Vec<Image>,
    /// Fill opacities in use (one ExtGState each).
    opacities: Vec<f64>,
    /// Full-page background drawn on every page, behind everything.
    background: Option<ImageId>,
    /// The page margin: where new pages start and where text wraps and breaks pages.
    margin: f64,
    /// The bottom margin, which a footer can set to 0 to write below it.
    pub bottom_margin: f64,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

/// PDFKit's `PDFObject.number`: rounded to 6 decimals.
fn num(n: f64) -> String {
    let r = (n * 1e6).round() / 1e6;
    let r = if r == 0.0 { 0.0 } else { r };
    format!("{r}")
}

fn font_key(font: Font) -> u8 {
    match font {
        Font::Helvetica => 1,
        Font::HelveticaBold => 2,
    }
}

/// `#2c3e50` -> PDF colour components.
fn rgb(hex: &str) -> (f64, f64, f64) {
    let h = hex.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0) as f64 / 255.0;
    if h.len() == 3 {
        let q = |i: usize| u8::from_str_radix(&h[i..i + 1].repeat(2), 16).unwrap_or(0) as f64 / 255.0;
        return (q(0), q(1), q(2));
    }
    (p(0), p(2), p(4))
}

/// A piece of text between two places a line may break, as PDFKit's LineBreaker gives them.
struct Word<'a> {
    text: &'a str,
    /// A line must end after it (a newline).
    required: bool,
}

fn words(text: &str) -> Vec<Word<'_>> {
    let mut out = Vec::new();
    let mut last = 0;
    for (pos, kind) in linebreaks(text) {
        if pos == last {
            continue;
        }
        // The end of the text is not a "required" break in PDFKit.
        let required = kind == BreakOpportunity::Mandatory && pos < text.len();
        out.push(Word { text: &text[last..pos], required });
        last = pos;
    }
    out
}

impl Document {
    pub fn new() -> Self {
        Self::with_margin(MARGIN)
    }

    /// PDFKit `new PDFDocument({ margin })`.
    pub fn with_margin(margin: f64) -> Self {
        let mut doc = Self {
            pages: Vec::new(),
            current: 0,
            x: margin,
            y: margin,
            font: Font::Helvetica,
            font_size: 12.0,
            images: Vec::new(),
            opacities: Vec::new(),
            background: None,
            margin,
            bottom_margin: margin,
        };
        doc.add_page();
        doc
    }

    fn add(&mut self, op: &str) {
        let page = &mut self.pages[self.current];
        page.content.push_str(op);
        page.content.push('\n');
    }

    // --- pages

    /// A new page, made current. Like PDFKit, the page is flipped so y runs down from the top,
    /// and the background (if any) is drawn first.
    pub fn add_page(&mut self) {
        self.pages.push(Page::default());
        self.current = self.pages.len() - 1;
        self.add(&format!("1 0 0 -1 0 {} cm", num(PAGE_HEIGHT)));
        self.x = self.margin;
        self.y = self.margin;
        self.draw_background();
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn switch_to_page(&mut self, index: usize) {
        self.current = index.min(self.pages.len() - 1);
    }

    /// Sets the full-page background and draws it on the current page; later pages get it too.
    pub fn set_background(&mut self, image: ImageId) {
        self.background = Some(image);
        self.draw_background();
    }

    pub fn has_background(&self) -> bool {
        self.background.is_some()
    }

    fn draw_background(&mut self) {
        if let Some(image) = self.background {
            let (x, y) = (self.x, self.y);
            self.save();
            self.image(image, 0.0, 0.0, PAGE_WIDTH, PAGE_HEIGHT);
            self.restore();
            self.x = x;
            self.y = y;
        }
    }

    // --- graphics state

    pub fn save(&mut self) -> &mut Self {
        self.add("q");
        self
    }

    pub fn restore(&mut self) -> &mut Self {
        self.add("Q");
        self
    }

    pub fn transform(&mut self, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) -> &mut Self {
        self.add(&format!("{} {} {} {} {} {} cm", num(a), num(b), num(c), num(d), num(e), num(f)));
        self
    }

    /// PDFKit `rotate(angle, { origin: [x, y] })`, angle in degrees.
    pub fn rotate(&mut self, angle: f64, origin: (f64, f64)) -> &mut Self {
        let rad = angle * std::f64::consts::PI / 180.0;
        let (cos, sin) = (rad.cos(), rad.sin());
        let (x, y) = origin;
        let x1 = x * cos - y * sin;
        let y1 = x * sin + y * cos;
        self.transform(cos, sin, -sin, cos, x - x1, y - y1)
    }

    pub fn fill_color(&mut self, hex: &str) -> &mut Self {
        let (r, g, b) = rgb(hex);
        // Written as PDFKit writes it: colour space, then the components in full precision.
        self.add("/DeviceRGB cs");
        self.add(&format!("{r} {g} {b} scn"));
        self
    }

    pub fn stroke_color(&mut self, hex: &str) -> &mut Self {
        let (r, g, b) = rgb(hex);
        self.add("/DeviceRGB CS");
        self.add(&format!("{r} {g} {b} SCN"));
        self
    }

    pub fn line_width(&mut self, w: f64) -> &mut Self {
        self.add(&format!("{} w", num(w)));
        self
    }

    pub fn fill_opacity(&mut self, opacity: f64) -> &mut Self {
        let index = match self.opacities.iter().position(|o| *o == opacity) {
            Some(i) => i,
            None => {
                self.opacities.push(opacity);
                self.opacities.len() - 1
            }
        };
        self.pages[self.current].opacities.insert(index);
        self.add(&format!("/Gs{} gs", index + 1));
        self
    }

    // --- paths

    pub fn move_to(&mut self, x: f64, y: f64) -> &mut Self {
        self.add(&format!("{} {} m", num(x), num(y)));
        self
    }

    pub fn line_to(&mut self, x: f64, y: f64) -> &mut Self {
        self.add(&format!("{} {} l", num(x), num(y)));
        self
    }

    fn curve_to(&mut self, c: [f64; 6]) -> &mut Self {
        self.add(&format!("{} {} {} {} {} {} c", num(c[0]), num(c[1]), num(c[2]), num(c[3]), num(c[4]), num(c[5])));
        self
    }

    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64) -> &mut Self {
        self.add(&format!("{} {} {} {} re", num(x), num(y), num(w), num(h)));
        self
    }

    /// PDFKit `roundedRect`.
    pub fn rounded_rect(&mut self, x: f64, y: f64, w: f64, h: f64, r: f64) -> &mut Self {
        const KAPPA: f64 = 4.0 * ((std::f64::consts::SQRT_2 - 1.0) / 3.0);
        let r = r.min(0.5 * w).min(0.5 * h);
        let c = r * (1.0 - KAPPA);
        self.move_to(x + r, y);
        self.line_to(x + w - r, y);
        self.curve_to([x + w - c, y, x + w, y + c, x + w, y + r]);
        self.line_to(x + w, y + h - r);
        self.curve_to([x + w, y + h - c, x + w - c, y + h, x + w - r, y + h]);
        self.line_to(x + r, y + h);
        self.curve_to([x + c, y + h, x, y + h - c, x, y + h - r]);
        self.line_to(x, y + r);
        self.curve_to([x, y + c, x + c, y, x + r, y]);
        self.add("h");
        self
    }

    /// Fills the current path, in `color` if given (PDFKit `fill(color)`).
    pub fn fill(&mut self, color: &str) -> &mut Self {
        self.fill_color(color);
        self.add("f");
        self
    }

    pub fn stroke(&mut self) -> &mut Self {
        self.add("S");
        self
    }

    /// A shaded box. With a background image it's see-through (opacity 0.55), so it doesn't
    /// cut a solid stripe across the letterhead (`shade` in pdf-assets.js).
    pub fn shade(&mut self, x: f64, y: f64, w: f64, h: f64, color: &str) {
        self.save();
        if self.has_background() {
            self.fill_opacity(0.55);
        }
        self.rect(x, y, w, h).fill(color);
        self.restore();
    }

    // --- images

    /// Reads a PNG or JPEG. Errors when it isn't a picture that can be read.
    pub fn open_image(&mut self, bytes: &[u8]) -> Result<ImageId, String> {
        let format = image::guess_format(bytes).map_err(|e| e.to_string())?;
        let decoded = image::load_from_memory_with_format(bytes, format).map_err(|e| e.to_string())?;
        let (width, height) = (decoded.width(), decoded.height());
        let data = if format == image::ImageFormat::Jpeg {
            let gray = matches!(decoded.color(), image::ColorType::L8 | image::ColorType::L16);
            ImageData::Jpeg { data: bytes.to_vec(), gray }
        } else {
            let rgba = decoded.to_rgba8();
            let mut rgb = Vec::with_capacity((width * height * 3) as usize);
            let mut alpha = Vec::with_capacity((width * height) as usize);
            for p in rgba.pixels() {
                rgb.extend_from_slice(&p.0[..3]);
                alpha.push(p.0[3]);
            }
            let alpha = alpha.iter().any(|a| *a != 255).then_some(alpha);
            ImageData::Pixels { rgb, alpha }
        };
        self.images.push(Image { width, height, data });
        Ok(self.images.len() - 1)
    }

    pub fn image_size(&self, image: ImageId) -> (f64, f64) {
        let i = &self.images[image];
        (i.width as f64, i.height as f64)
    }

    /// Draws an image with its top-left corner at (x, y), w x h points.
    pub fn image(&mut self, image: ImageId, x: f64, y: f64, w: f64, h: f64) -> &mut Self {
        self.pages[self.current].images.insert(image);
        self.save();
        self.transform(w, 0.0, 0.0, -h, x, y + h);
        self.add(&format!("/Im{} Do", image + 1));
        self.restore();
        self
    }

    /// PDFKit `image(src, x, y, { width })`: the height follows the picture's shape.
    pub fn image_width(&mut self, image: ImageId, x: f64, y: f64, width: f64) -> &mut Self {
        let (iw, ih) = self.image_size(image);
        self.image(image, x, y, width, ih * width / iw)
    }

    /// PDFKit `image(src, x, y, { fit: [bw, bh], align: 'center', valign: 'center' })`.
    pub fn image_fit_centred(&mut self, image: ImageId, x: f64, y: f64, bw: f64, bh: f64) -> &mut Self {
        let (iw, ih) = self.image_size(image);
        let (bp, ip) = (bw / bh, iw / ih);
        let (w, h) = if ip > bp { (bw, bw / ip) } else { (bh * ip, bh) };
        self.image(image, x + bw / 2.0 - w / 2.0, y + bh / 2.0 - h / 2.0, w, h)
    }

    // --- text

    pub fn font(&mut self, font: Font) -> &mut Self {
        self.font = font;
        self
    }

    pub fn font_size(&mut self, size: f64) -> &mut Self {
        self.font_size = size;
        self
    }

    pub fn current_font(&self) -> Font {
        self.font
    }

    pub fn current_font_size(&self) -> f64 {
        self.font_size
    }

    fn metrics(&self) -> &'static Metrics {
        self.font.metrics()
    }

    pub fn width_of_string(&self, text: &str) -> f64 {
        self.metrics().width_of(text, self.font_size)
    }

    pub fn current_line_height(&self, include_gap: bool) -> f64 {
        self.metrics().line_height(self.font_size, include_gap)
    }

    /// PDFKit `text(text, x, y, options)`: wraps to `width` (by default the rest of the
    /// line up to the right margin), and moves `y` down past the text. Runs onto a new page
    /// when it reaches the bottom margin.
    pub fn text(&mut self, text: &str, x: f64, y: f64, options: TextOptions) -> &mut Self {
        self.x = x;
        self.y = y;
        let mut width = options.width;
        if options.line_break {
            width = Some(width.unwrap_or(PAGE_WIDTH - self.x - self.margin).max(0.0));
        }
        match width {
            Some(w) if w != 0.0 => {
                let lines = self.wrap(text, w, f64::INFINITY);
                self.draw_lines(lines, w, options.align);
            }
            _ => {
                for line in text.split('\n') {
                    self.fragment(line, self.x, self.y, None, options.align);
                    self.x += self.width_of_string(line);
                }
            }
        }
        self
    }

    /// PDFKit `heightOfString(text, { width })`: how tall the text would be, without drawing.
    pub fn height_of_string(&self, text: &str, width: f64) -> f64 {
        self.wrap(text, width, f64::INFINITY).len() as f64 * self.current_line_height(true)
    }

    /// PDFKit's LineWrapper: the lines `text` wraps into at `line_width`, each with the
    /// width of its words (for centring). `_max_lines` is unused (kept for symmetry).
    fn wrap(&self, text: &str, line_width: f64, _max_lines: f64) -> Vec<(String, f64)> {
        let word_width = |w: &str| self.width_of_string(w);
        let mut lines: Vec<(String, f64)> = Vec::new();
        let mut buffer = String::new();
        let mut text_width = 0.0;
        let mut wc = 0;
        let mut space_left = line_width;
        let mut last_required = true; // start of text acts like after a required break

        // The callback in LineWrapper.wrap, for one (piece of a) word.
        let emit = |word: &str, w: f64, required: bool, last_required: bool,
                        buffer: &mut String, text_width: &mut f64, wc: &mut usize, space_left: &mut f64,
                        lines: &mut Vec<(String, f64)>| {
            if last_required {
                *space_left = line_width;
            }
            let fits = w <= *space_left;
            if fits {
                buffer.push_str(word);
                *text_width += w;
                *wc += 1;
            }
            if required || !fits {
                if required && w > *space_left {
                    lines.push((std::mem::take(buffer), *text_width));
                    *buffer = word.to_string();
                    *text_width = w;
                    *wc = 1;
                }
                lines.push((std::mem::take(buffer), *text_width));
                if required {
                    *space_left = line_width;
                    *text_width = 0.0;
                    *wc = 0;
                } else {
                    *space_left = line_width - w;
                    *buffer = word.to_string();
                    *text_width = w;
                    *wc = 1;
                }
            } else {
                *space_left -= w;
            }
        };

        for word in words(text) {
            let mut w = word_width(word.text);
            if w > line_width {
                // Longer than a whole line: chop it into pieces that fit.
                let chars: Vec<char> = word.text.chars().collect();
                let mut rest: &[char] = &chars;
                let mut first = true;
                while !rest.is_empty() {
                    let piece_width = |n: usize| word_width(&rest[..n].iter().collect::<String>());
                    let mut l;
                    let mut might_grow;
                    if w > space_left {
                        l = (space_left / (w / rest.len() as f64)).ceil().max(0.0) as usize;
                        l = l.min(rest.len());
                        w = piece_width(l);
                        might_grow = w <= space_left && l < rest.len();
                    } else {
                        l = rest.len();
                        might_grow = false;
                    }
                    let mut must_shrink = w > space_left && l > 0;
                    while must_shrink || might_grow {
                        if must_shrink {
                            l -= 1;
                            w = piece_width(l);
                            must_shrink = w > space_left && l > 0;
                        } else {
                            l += 1;
                            w = piece_width(l);
                            must_shrink = w > space_left && l > 0;
                            might_grow = w <= space_left && l < rest.len();
                        }
                    }
                    if l == 0 && space_left == line_width {
                        l = 1;
                    }
                    let piece: String = rest[..l].iter().collect();
                    let required = word.required || l < rest.len();
                    emit(&piece, w, required, if first { last_required } else { false },
                        &mut buffer, &mut text_width, &mut wc, &mut space_left, &mut lines);
                    first = false;
                    rest = &rest[l..];
                    w = word_width(&rest.iter().collect::<String>());
                }
            } else {
                emit(word.text, w, word.required, last_required,
                    &mut buffer, &mut text_width, &mut wc, &mut space_left, &mut lines);
            }
            last_required = word.required;
        }
        if wc > 0 {
            lines.push((buffer, text_width));
        }
        lines
    }

    fn draw_lines(&mut self, lines: Vec<(String, f64)>, width: f64, align: Align) {
        let start_x = self.x;
        let max_y = PAGE_HEIGHT - self.bottom_margin;
        let lh = self.current_line_height(true);
        if self.y > max_y || self.y + lh > max_y {
            self.next_page();
        }
        let count = lines.len();
        for (i, (line, line_text_width)) in lines.into_iter().enumerate() {
            self.fragment(&line, self.x, self.y, Some((width, line_text_width)), align);
            self.y += lh;
            if i + 1 < count && self.y + lh > max_y {
                self.next_page();
            }
        }
        self.x = start_x;
    }

    /// Text running past the bottom margin continues at the top of a new page.
    fn next_page(&mut self) {
        let x = self.x;
        self.add_page();
        self.x = x;
    }

    /// PDFKit `_fragment`: draws one line at (x, y), y being the top of the line.
    fn fragment(&mut self, text: &str, x: f64, y: f64, line: Option<(f64, f64)>, align: Align) {
        let text = text.replace('\n', "");
        if text.is_empty() {
            return;
        }
        let mut x = x;
        if let Some((line_width, text_width)) = line {
            match align {
                Align::Right => x += line_width - self.width_of_string(text.trim_end()),
                Align::Center => x += line_width / 2.0 - text_width / 2.0,
                Align::Left => {}
            }
        }
        let m = self.metrics();
        let dy = m.ascender / 1000.0 * self.font_size;
        let codes = encode(&text);
        let advances = m.advances(&codes);

        // Runs of glyphs, split where kerning moves the next glyph.
        let mut runs = Vec::new();
        let mut start = 0;
        for i in 0..codes.len() {
            let kern = advances[i] - m.width_of_code(codes[i]);
            if kern != 0.0 || i + 1 == codes.len() {
                let hex: String = codes[start..=i].iter().map(|c| format!("{c:02x}")).collect();
                runs.push(format!("<{hex}> {}", num(-kern)));
                start = i + 1;
            }
        }

        let key = font_key(self.font);
        self.pages[self.current].fonts.insert(key);
        self.save();
        self.transform(1.0, 0.0, 0.0, -1.0, 0.0, PAGE_HEIGHT);
        let y = PAGE_HEIGHT - y - dy;
        self.add("BT");
        self.add(&format!("1 0 0 1 {} {} Tm", num(x), num(y)));
        self.add(&format!("/F{key} {} Tf", num(self.font_size)));
        self.add(&format!("[{}] TJ", runs.join(" ")));
        self.add("ET");
        self.restore();
    }

    // --- output

    pub fn finish(self) -> Vec<u8> {
        let mut alloc = Ref::new(1);
        let mut next = || alloc.bump();
        let catalog_id = next();
        let pages_id = next();
        let font_ids = [next(), next()];
        let image_ids: Vec<(Ref, Option<Ref>)> = self
            .images
            .iter()
            .map(|i| (next(), matches!(&i.data, ImageData::Pixels { alpha: Some(_), .. }).then(|| next())))
            .collect();
        let gs_ids: Vec<Ref> = self.opacities.iter().map(|_| next()).collect();
        let page_ids: Vec<(Ref, Ref)> = self.pages.iter().map(|_| (next(), next())).collect();

        let mut pdf = Pdf::new();
        pdf.catalog(catalog_id).pages(pages_id);
        pdf.pages(pages_id).kids(page_ids.iter().map(|(p, _)| *p)).count(page_ids.len() as i32);

        for (font, id) in [Font::Helvetica, Font::HelveticaBold].into_iter().zip(font_ids) {
            pdf.type1_font(id).base_font(Name(font.base_name().as_bytes())).encoding_predefined(Name(b"WinAnsiEncoding"));
        }

        for (image, (id, mask_id)) in self.images.iter().zip(&image_ids) {
            match &image.data {
                ImageData::Jpeg { data, gray } => {
                    let mut x = pdf.image_xobject(*id, data);
                    x.width(image.width as i32).height(image.height as i32).bits_per_component(8);
                    x.filter(Filter::DctDecode);
                    if *gray { x.color_space().device_gray(); } else { x.color_space().device_rgb(); }
                }
                ImageData::Pixels { rgb, alpha } => {
                    let packed = miniz_oxide::deflate::compress_to_vec_zlib(rgb, 6);
                    let mut x = pdf.image_xobject(*id, &packed);
                    x.width(image.width as i32).height(image.height as i32).bits_per_component(8);
                    x.filter(Filter::FlateDecode);
                    x.color_space().device_rgb();
                    if let Some(mask) = mask_id {
                        x.s_mask(*mask);
                    }
                    x.finish();
                    if let (Some(alpha), Some(mask)) = (alpha, mask_id) {
                        let packed = miniz_oxide::deflate::compress_to_vec_zlib(alpha, 6);
                        let mut m = pdf.image_xobject(*mask, &packed);
                        m.width(image.width as i32).height(image.height as i32).bits_per_component(8);
                        m.filter(Filter::FlateDecode);
                        m.color_space().device_gray();
                    }
                }
            }
        }

        for (opacity, id) in self.opacities.iter().zip(&gs_ids) {
            pdf.ext_graphics(*id).non_stroking_alpha(*opacity as f32);
        }

        for (page, (page_id, content_id)) in self.pages.iter().zip(&page_ids) {
            let packed = miniz_oxide::deflate::compress_to_vec_zlib(page.content.as_bytes(), 6);
            pdf.stream(*content_id, &packed).filter(Filter::FlateDecode);
            let mut p = pdf.page(*page_id);
            p.parent(pages_id).media_box(Rect::new(0.0, 0.0, PAGE_WIDTH as f32, PAGE_HEIGHT as f32)).contents(*content_id);
            let mut resources = p.resources();
            {
                let mut fonts = resources.fonts();
                for key in &page.fonts {
                    fonts.pair(Name(format!("F{key}").as_bytes()), font_ids[*key as usize - 1]);
                }
            }
            {
                let mut xobjects = resources.x_objects();
                for image in &page.images {
                    xobjects.pair(Name(format!("Im{}", image + 1).as_bytes()), image_ids[*image].0);
                }
            }
            {
                let mut states = resources.ext_g_states();
                for gs in &page.opacities {
                    states.pair(Name(format!("Gs{}", gs + 1).as_bytes()), gs_ids[*gs]);
                }
            }
        }
        pdf.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(text: &str) -> Vec<String> {
        words(text).iter().map(|w| format!("{}{}", w.text, if w.required { "!" } else { "" })).collect()
    }

    #[test]
    fn break_points_match_pdfkit() {
        // From PDFKit's LineBreaker (linebreak package) on the same strings.
        assert_eq!(pieces("Cat6/Cat5 cable run"), ["Cat6/", "Cat5 ", "cable ", "run"]);
        assert_eq!(pieces("Wall-mount 4-port PoE (12V)"), ["Wall-", "mount ", "4-", "port ", "PoE ", "(12V)"]);
        assert_eq!(pieces("Price: $1,200.50 each"), ["Price: ", "$1,200.50 ", "each"]);
        assert_eq!(pieces("a-1 x-y 10-20"), ["a-1 ", "x-", "y ", "10-20"]);
        assert_eq!(pieces("Line one\nLine two\n\nEnd"), ["Line ", "one\n!", "Line ", "two\n!", "\n!", "End"]);
        assert_eq!(pieces("1/2 inch"), ["1/2 ", "inch"]);
        assert_eq!(pieces("path/to/file"), ["path/", "to/", "file"]);
    }

    #[test]
    fn wrapping() {
        let mut doc = Document::new();
        doc.font(Font::Helvetica).font_size(9.0);
        let lines = doc.wrap("The quick brown fox jumps over the lazy dog", 60.0, f64::INFINITY);
        let texts: Vec<&str> = lines.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(texts, ["The quick ", "brown fox ", "jumps over ", "the lazy dog"]);
        assert_eq!(doc.height_of_string("a\nb", 100.0), 2.0 * doc.current_line_height(true));
        let long = doc.wrap("Supercalifragilisticexpialidocious", 40.0, f64::INFINITY);
        assert!(long.len() > 1);
        assert!(long.iter().all(|(_, w)| *w <= 40.0));
    }

    #[test]
    fn writes_a_pdf() {
        let mut doc = Document::new();
        doc.font(Font::HelveticaBold).font_size(28.0).fill_color("#2c3e50").text("INVOICE", 350.0, 45.0, TextOptions::right(200.0));
        doc.rect(30.0, 30.0, 552.0, 732.0).stroke_color("#2c3e50").line_width(1.5).stroke();
        let bytes = doc.finish();
        assert!(bytes.starts_with(b"%PDF-"));
    }
}
