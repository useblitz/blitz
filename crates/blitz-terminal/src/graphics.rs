//! Decoders for inline terminal graphics protocols: Kitty pixel conversion, Sixel, and iTerm2
//! inline images (OSC 1337).

use base64::Engine as _;
use blitz_core::ImageData;
use ghostty_vt::kitty::graphics::{Compression, ImageFormat};
use std::io::{Cursor, Read as _};

/// Maximum pixel dimension (width or height) of a stored image.
pub(crate) const MAX_IMAGE_DIM: u32 = 4096;

/// Maximum RGBA8 buffer size of a stored image (16 MiB).
pub(crate) const MAX_IMAGE_BYTES: usize = 16 << 20;

/// Maximum encoded payload accepted for a single Sixel or OSC 1337 image.
pub(crate) const MAX_ENCODED_BYTES: usize = 24 << 20;

/// The cell height OpenConsole assumes when it works out where a Sixel image ends.
const CONHOST_CELL: u32 = 20;

/// Where OpenConsole, which reads Sixel itself before passing it on, takes an image to be. On
/// Windows Blitz places it the same way, so that both agree where later output goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Conhost {
    /// Vertical stretch, from the image's pixel aspect ratio.
    aspect: u32,
    /// Rows from the image's first to the one the cursor is left on.
    pub cursor: u32,
    /// Rows the image reaches, which the screen scrolls to fit.
    pub rows: u32,
}

impl Conhost {
    /// The layout of an image `height` pixels tall, whose last band of sixels starts `band`
    /// pixels down, given the DCS parameters and the raster attributes.
    fn new(params: &[u8], raster: Option<(u32, u32)>, height: u32, band: u32) -> Self {
        // The first DCS parameter names a DEC aspect ratio; raster attributes replace it.
        let named = match params.split(|byte| *byte == b';').next() {
            Some(b"2") => 5,
            Some(b"3" | b"4") => 3,
            Some(b"7" | b"8" | b"9") => 1,
            _ => 2,
        };
        let aspect = match raster {
            Some((pan, pad)) if pan > 0 && pad > 0 => pan.div_ceil(pad).min(10),
            _ => named,
        };
        Self {
            aspect,
            cursor: band.saturating_mul(aspect) / CONHOST_CELL,
            rows: height.saturating_mul(aspect).div_ceil(CONHOST_CELL),
        }
    }
}

/// A decoded Sixel or iTerm2 image and how it asked to be shown.
pub(crate) struct DecodedGraphic {
    pub data: ImageData,
    /// The image's own size, before any reduction to fit the storage limits.
    natural: (u32, u32),
    width: Size,
    height: Size,
    preserve_aspect: bool,
    /// Whether the cursor ends up after the image.
    pub move_cursor: bool,
    /// Set for a Sixel image that OpenConsole also reads.
    pub conhost: Option<Conhost>,
}

impl DecodedGraphic {
    /// The size to draw at, in terminal pixels, for a cell of `cell` pixels in a grid of `grid`
    /// cells. Never wider than the grid.
    pub fn draw_size(&self, cell: (u16, u16), grid: (u16, u16)) -> (u32, u32) {
        let (natural_w, natural_h) = (self.natural.0 as f32, self.natural.1 as f32);
        let max_w = f32::from(cell.0) * f32::from(grid.0);
        let requested_w = self.width.pixels(cell.0, max_w);
        let requested_h = self
            .height
            .pixels(cell.1, f32::from(cell.1) * f32::from(grid.1));
        let (mut w, mut h) = match (requested_w, requested_h) {
            (Some(w), Some(h)) if self.preserve_aspect => {
                let scale = (w / natural_w).min(h / natural_h);
                (natural_w * scale, natural_h * scale)
            }
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, natural_h * w / natural_w),
            (None, Some(h)) => (natural_w * h / natural_h, h),
            (None, None) => (natural_w, natural_h),
        };
        if let Some(conhost) = self.conhost {
            // Cells shorter than OpenConsole's would leave the image covering later output.
            let scale = (f32::from(cell.1) / CONHOST_CELL as f32).min(1.);
            w *= scale;
            h *= conhost.aspect as f32 * scale;
        }
        if w > max_w {
            h *= max_w / w;
            w = max_w;
        }
        (w.round().max(1.) as u32, h.round().max(1.) as u32)
    }
}

/// An iTerm2 `width` or `height` argument.
#[derive(Clone, Copy)]
enum Size {
    Auto,
    Cells(u32),
    Pixels(u32),
    Percent(u32),
}

impl Size {
    fn parse(value: &str) -> Self {
        let value = value.trim();
        let number = |text: &str| text.parse::<u32>().ok().filter(|n| *n > 0);
        let parsed = if let Some(pixels) = value.strip_suffix("px") {
            number(pixels).map(Self::Pixels)
        } else if let Some(percent) = value.strip_suffix('%') {
            number(percent).map(Self::Percent)
        } else {
            number(value).map(Self::Cells)
        };
        parsed.unwrap_or(Self::Auto)
    }

    fn pixels(self, cell: u16, session: f32) -> Option<f32> {
        match self {
            Self::Auto => None,
            Self::Cells(n) => Some(n.min(10_000) as f32 * f32::from(cell)),
            Self::Pixels(n) => Some(n.min(100_000) as f32),
            Self::Percent(n) => Some(session * n.min(100) as f32 / 100.),
        }
    }
}

/// Decodes a PNG, JPEG, GIF or WebP file, reducing one too large to store. Returns the pixels
/// and the file's own size.
fn decode_image(bytes: &[u8]) -> Option<(ImageData, (u32, u32))> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4 * MAX_IMAGE_DIM);
    limits.max_image_height = Some(4 * MAX_IMAGE_DIM);
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    let mut image = reader.decode().ok()?;
    let natural = (image.width(), image.height());
    let pixels = u64::from(natural.0) * u64::from(natural.1);
    if natural.0 > MAX_IMAGE_DIM
        || natural.1 > MAX_IMAGE_DIM
        || pixels > (MAX_IMAGE_BYTES / 4) as u64
    {
        let scale = (f64::from(MAX_IMAGE_DIM) / f64::from(natural.0.max(natural.1)))
            .min(((MAX_IMAGE_BYTES / 4) as f64 / pixels as f64).sqrt());
        let reduced = |side: u32| ((f64::from(side) * scale) as u32).max(1);
        image = image.resize_exact(
            reduced(natural.0),
            reduced(natural.1),
            image::imageops::FilterType::Triangle,
        );
    }
    let rgba = image.into_rgba8();
    let (width, height) = rgba.dimensions();
    let data = ImageData {
        width,
        height,
        rgba: rgba.into_raw(),
    };
    Some((data, natural))
}
/// Converts a Kitty graphics image payload into RGBA8 pixels.
pub(crate) fn decode_kitty_image(
    width: u32,
    height: u32,
    format: ImageFormat,
    compression: Compression,
    data: &[u8],
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || width > MAX_IMAGE_DIM || height > MAX_IMAGE_DIM {
        return None;
    }
    let decompressed;
    let raw = match compression {
        Compression::None => data,
        Compression::ZlibDeflate => {
            let mut decoder = flate2::read::ZlibDecoder::new(data);
            let mut out = Vec::new();
            decoder
                .by_ref()
                .take((MAX_IMAGE_BYTES + 1) as u64)
                .read_to_end(&mut out)
                .ok()?;
            if out.len() > MAX_IMAGE_BYTES {
                return None;
            }
            decompressed = out;
            &decompressed
        }
        _ => return None,
    };
    let rgba = match format {
        ImageFormat::Rgba => raw.to_vec(),
        ImageFormat::Rgb => rgb_to_rgba(raw),
        ImageFormat::GrayAlpha => gray_alpha_to_rgba(raw),
        ImageFormat::Gray => gray_to_rgba(raw),
        ImageFormat::Png => {
            let (image, natural) = decode_image(raw)?;
            if natural != (width, height) {
                return None;
            }
            image.rgba
        }
        _ => return None,
    };
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    (rgba.len() == expected && rgba.len() <= MAX_IMAGE_BYTES).then_some(rgba)
}

fn rgb_to_rgba(rgb: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity((rgb.len() / 3) * 4);
    for chunk in rgb.as_chunks::<3>().0 {
        out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
    }
    out
}

fn gray_alpha_to_rgba(ga: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity((ga.len() / 2) * 4);
    for chunk in ga.as_chunks::<2>().0 {
        out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
    }
    out
}

fn gray_to_rgba(g: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(g.len() * 4);
    for &v in g {
        out.extend_from_slice(&[v, v, v, 255]);
    }
    out
}

/// Parses an iTerm2 inline image payload (the body after `OSC 1337 ; File=`). Only `inline=1`
/// shows an image; anything else is a file transfer.
pub(crate) fn parse_iterm2_image(body: &[u8]) -> Option<DecodedGraphic> {
    if body.len() > MAX_ENCODED_BYTES {
        return None;
    }
    let colon = body.iter().position(|&b| b == b':')?;
    let header = std::str::from_utf8(&body[..colon]).ok()?;
    let mut inline = false;
    let mut width = Size::Auto;
    let mut height = Size::Auto;
    let mut preserve_aspect = true;
    let mut move_cursor = true;
    for pair in header.split(';') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        match key {
            "inline" => inline = value == "1",
            "width" => width = Size::parse(value),
            "height" => height = Size::parse(value),
            "preserveAspectRatio" => preserve_aspect = value != "0",
            "doNotMoveCursor" => move_cursor = value != "1",
            _ => {}
        }
    }
    if !inline {
        return None;
    }
    let payload: Vec<u8> = body[colon + 1..]
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let file = base64::engine::general_purpose::STANDARD
        .decode(&payload)
        .ok()?;
    let (data, natural) = decode_image(&file)?;
    Some(DecodedGraphic {
        data,
        natural,
        width,
        height,
        preserve_aspect,
        move_cursor,
        conhost: None,
    })
}
/// Decodes a Sixel DCS body (everything between `q` and `ST`).
///
/// Supports color registers (`#Pc;2;r;g;b` RGB percentages and `#Pc;1;h;l;s` HSL),
/// raster attributes (`"pan;pad;ph;pv`), repeat introducer (`!Pn<ch>`), carriage return (`$`),
/// graphics newline (`-`), and 6-pixel-tall sixel data characters (`?`–`~`).
pub(crate) fn decode_sixel(params: &[u8], data: &[u8]) -> Option<DecodedGraphic> {
    if data.len() > MAX_ENCODED_BYTES {
        return None;
    }
    // Default 16-color palette matching standard VT340/xterm defaults.
    let mut palette: [[u8; 4]; 256] = [[0, 0, 0, 255]; 256];
    let defaults: [(usize, [u8; 3]); 16] = [
        (0, [0, 0, 0]),
        (1, [51, 51, 204]),
        (2, [204, 34, 34]),
        (3, [51, 204, 51]),
        (4, [204, 51, 204]),
        (5, [51, 204, 204]),
        (6, [204, 204, 51]),
        (7, [136, 136, 136]),
        (8, [68, 68, 68]),
        (9, [85, 85, 255]),
        (10, [255, 85, 85]),
        (11, [85, 255, 85]),
        (12, [255, 85, 255]),
        (13, [85, 255, 255]),
        (14, [255, 255, 85]),
        (15, [255, 255, 255]),
    ];
    for (idx, [r, g, b]) in defaults {
        palette[idx] = [r, g, b, 255];
    }

    let mut width: usize = 0;
    let mut height: usize = 0;
    let mut max_x: usize = 0;
    let mut max_y: usize = 0;
    let mut canvas: Vec<u8> = Vec::new();
    let mut x: usize = 0;
    let mut y: usize = 0;
    let mut color_idx: usize = 0;
    let mut raster = None;
    let mut i: usize = 0;

    let parse_params = |idx: &mut usize| -> Vec<u32> {
        let mut params = Vec::new();
        let mut cur: Option<u32> = None;
        while *idx < data.len() {
            match data[*idx] {
                b'0'..=b'9' => {
                    let d = u32::from(data[*idx] - b'0');
                    cur = Some(cur.unwrap_or(0).saturating_mul(10).saturating_add(d));
                    *idx += 1;
                }
                b';' => {
                    params.push(cur.unwrap_or(0));
                    cur = None;
                    *idx += 1;
                }
                _ => break,
            }
        }
        if let Some(v) = cur {
            params.push(v);
        }
        params
    };

    let ensure_size = |canvas: &mut Vec<u8>, w: &mut usize, h: &mut usize, nw: usize, nh: usize| {
        if nw > MAX_IMAGE_DIM as usize || nh > MAX_IMAGE_DIM as usize {
            return false;
        }
        if nw <= *w && nh <= *h {
            return true;
        }
        let target_w = (*w).max(nw);
        let target_h = (*h).max(nh);
        let needed = match target_w
            .checked_mul(target_h)
            .and_then(|n| n.checked_mul(4))
        {
            Some(n) if n <= MAX_IMAGE_BYTES => n,
            _ => return false,
        };
        if target_w == *w {
            canvas.resize(needed, 0);
        } else {
            let mut grown = vec![0u8; needed];
            for row in 0..*h {
                let src = row * *w * 4;
                let dst = row * target_w * 4;
                let len = *w * 4;
                grown[dst..dst + len].copy_from_slice(&canvas[src..src + len]);
            }
            *canvas = grown;
        }
        *w = target_w;
        *h = target_h;
        true
    };

    while i < data.len() {
        match data[i] {
            b'"' => {
                i += 1;
                let params = parse_params(&mut i);
                if let [pan, pad, ..] = params[..] {
                    raster = Some((pan, pad));
                }
                if params.len() >= 4 {
                    let ph = params[2] as usize;
                    let pv = params[3] as usize;
                    if ph > 0 && pv > 0 {
                        if !ensure_size(&mut canvas, &mut width, &mut height, ph, pv) {
                            return None;
                        }
                        max_x = max_x.max(ph);
                        max_y = max_y.max(pv);
                    }
                }
            }
            b'#' => {
                i += 1;
                let params = parse_params(&mut i);
                if let Some(&pc) = params.first() {
                    let idx = (pc as usize).min(255);
                    color_idx = idx;
                    if params.len() >= 5 {
                        match params[1] {
                            2 => {
                                let r = (params[2].min(100) * 255 / 100) as u8;
                                let g = (params[3].min(100) * 255 / 100) as u8;
                                let b = (params[4].min(100) * 255 / 100) as u8;
                                palette[idx] = [r, g, b, 255];
                            }
                            1 => {
                                let [r, g, b] = hsl_to_rgb(params[2], params[3], params[4]);
                                palette[idx] = [r, g, b, 255];
                            }
                            _ => {}
                        }
                    }
                }
            }
            b'!' => {
                i += 1;
                let params = parse_params(&mut i);
                let repeat = params.first().copied().unwrap_or(1).max(1) as usize;
                if i < data.len() && (0x3f..=0x7e).contains(&data[i]) {
                    let bits = data[i] - 0x3f;
                    i += 1;
                    let end_x = x.saturating_add(repeat);
                    if bits != 0 {
                        let end_y = y.saturating_add(6);
                        if !ensure_size(&mut canvas, &mut width, &mut height, end_x, end_y) {
                            return None;
                        }
                        let color = palette[color_idx];
                        for bit in 0..6 {
                            if bits & (1 << bit) != 0 {
                                let py = y + bit;
                                let row_off = py * width * 4;
                                for px in x..end_x {
                                    let off = row_off + px * 4;
                                    canvas[off..off + 4].copy_from_slice(&color);
                                }
                                max_y = max_y.max(py + 1);
                            }
                        }
                        max_x = max_x.max(end_x);
                    }
                    x = end_x;
                }
            }
            b'$' => {
                x = 0;
                i += 1;
            }
            b'-' => {
                x = 0;
                y = y.saturating_add(6);
                i += 1;
            }
            b @ 0x3f..=0x7e => {
                let bits = b - 0x3f;
                i += 1;
                if bits != 0 {
                    let end_y = y.saturating_add(6);
                    if !ensure_size(
                        &mut canvas,
                        &mut width,
                        &mut height,
                        x.saturating_add(1),
                        end_y,
                    ) {
                        return None;
                    }
                    let color = palette[color_idx];
                    for bit in 0..6 {
                        if bits & (1 << bit) != 0 {
                            let py = y + bit;
                            let off = (py * width + x) * 4;
                            canvas[off..off + 4].copy_from_slice(&color);
                            max_y = max_y.max(py + 1);
                        }
                    }
                    max_x = max_x.max(x + 1);
                }
                x = x.saturating_add(1);
            }
            _ => {
                i += 1;
            }
        }
    }

    if max_x == 0 || max_y == 0 {
        return None;
    }
    let out_w = max_x;
    let out_h = max_y;
    let rgba = if out_w == width && out_h == height {
        canvas
    } else {
        let mut cropped = vec![0u8; out_w * out_h * 4];
        for row in 0..out_h {
            let src = row * width * 4;
            let dst = row * out_w * 4;
            let len = out_w * 4;
            cropped[dst..dst + len].copy_from_slice(&canvas[src..src + len]);
        }
        cropped
    };
    let data = ImageData {
        width: out_w as u32,
        height: out_h as u32,
        rgba,
    };
    Some(DecodedGraphic {
        natural: (data.width, data.height),
        data,
        width: Size::Auto,
        height: Size::Auto,
        preserve_aspect: true,
        move_cursor: true,
        conhost: cfg!(windows).then(|| {
            let band = u32::try_from(y).unwrap_or(u32::MAX);
            Conhost::new(params, raster, out_h as u32, band)
        }),
    })
}

fn hsl_to_rgb(h_deg: u32, l_pct: u32, s_pct: u32) -> [u8; 3] {
    let h = ((h_deg + 120) % 360) as f32 / 60.0;
    let l = l_pct.min(100) as f32 / 100.0;
    let s = s_pct.min(100) as f32 / 100.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_minimal_sixel_image_and_repeat() {
        // 1x1 red pixel via color register #1 (100%, 0%, 0%) and sixel '@' (bit 0).
        let sixel = b"#1;2;100;0;0!3@";
        let img = decode_sixel(b"", sixel).expect("valid sixel").data;
        assert_eq!((img.width, img.height), (3, 1));
        assert_eq!(img.rgba, [255, 0, 0, 255].repeat(3));
    }

    fn inline(format: image::ImageFormat, width: u32, height: u32, args: &str) -> Vec<u8> {
        let mut file = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(width, height, image::Rgb([0, 0, 255]))
            .write_to(&mut file, format)
            .expect("encode");
        let encoded = base64::engine::general_purpose::STANDARD.encode(file.into_inner());
        format!("{args}:{encoded}").into_bytes()
    }

    #[test]
    fn decodes_the_inline_image_formats_programs_send() {
        use image::ImageFormat as F;
        // yazi sends JPEG for opaque images and PNG for transparent ones.
        for format in [F::Png, F::Jpeg, F::Gif, F::WebP] {
            let graphic = parse_iterm2_image(&inline(format, 4, 2, "inline=1"))
                .unwrap_or_else(|| panic!("{format:?}"));
            assert_eq!((graphic.data.width, graphic.data.height), (4, 2));
            assert_eq!(graphic.data.rgba.len(), 32);
        }
        // Without inline=1 it is a file download, not an image to show.
        assert!(parse_iterm2_image(&inline(F::Png, 1, 1, "inline=0")).is_none());
    }

    #[test]
    fn sizes_images_from_their_arguments() {
        let size = |args: &str| {
            let body = inline(image::ImageFormat::Png, 40, 20, &format!("inline=1;{args}"));
            let graphic = parse_iterm2_image(&body).expect("image");
            graphic.draw_size((10, 20), (80, 24))
        };
        assert_eq!(size(""), (40, 20));
        assert_eq!(size("width=232px;height=145px"), (232, 116));
        assert_eq!(
            size("width=232px;height=145px;preserveAspectRatio=0"),
            (232, 145)
        );
        assert_eq!(size("width=8"), (80, 40));
        assert_eq!(size("height=3"), (120, 60));
        assert_eq!(size("width=50%"), (400, 200));
        // Never wider than the grid.
        assert_eq!(size("width=200"), (800, 400));
    }

    #[test]
    fn reduces_an_image_too_large_to_store() {
        let body = inline(image::ImageFormat::Png, 6000, 100, "inline=1");
        let graphic = parse_iterm2_image(&body).expect("image");
        assert_eq!(graphic.data.width, MAX_IMAGE_DIM);
        assert_eq!(graphic.draw_size((10, 20), (1000, 24)), (6000, 100));
    }

    #[test]
    fn places_sixel_as_openconsole_counts_rows() {
        let square = Some((1, 1));
        // Parameters, raster attributes, height and last band, then the cursor row OpenConsole
        // 1.25 reported and the rows the image reaches.
        for (params, raster, height, band, cursor, rows) in [
            (&b""[..], square, 6, 0, 0, 1),
            (b"", square, 42, 36, 1, 3),
            (b"", square, 120, 114, 5, 6),
            // A final line break moves the cursor past the last band.
            (b"", square, 42, 42, 2, 3),
            (b"", square, 60, 60, 3, 3),
            // Without raster attributes the first parameter sets the pixels' shape, 2:1 if
            // it is left out.
            (b"", None, 60, 54, 5, 6),
            (b"9;1", None, 60, 54, 2, 3),
        ] {
            let layout = Conhost::new(params, raster, height, band);
            assert_eq!(
                (layout.cursor, layout.rows),
                (cursor, rows),
                "{height} {band}"
            );
        }
    }
}
