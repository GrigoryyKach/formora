//! Pictures: reading with EXIF orientation, the editor's list of edits, writing every supported format.
//!
//! Edits are always applied to the original in full resolution; the WebView only ever sees a reduced preview.

use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{DynamicImage, ExtendedColorType, GenericImageView, ImageDecoder, ImageEncoder, ImageReader, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub struct Quality {
    pub jpg: u8,
    pub webp: u8,
}

impl Default for Quality {
    fn default() -> Self {
        Self { jpg: 90, webp: 85 }
    }
}

/// Extensions the `image` crate reads here. Others (heic, avif) go through ffmpeg.
pub fn natively_readable(path: &Path) -> bool {
    matches!(crate::formats::canon_ext(path).as_str(), "png" | "jpg" | "webp" | "bmp" | "gif" | "tiff" | "ico")
}

/// Decodes a picture and applies its EXIF orientation. GIFs give their first frame.
pub fn load_oriented(path: &Path) -> Result<DynamicImage, String> {
    let reader = ImageReader::open(path).map_err(|e| e.to_string())?.with_guessed_format().map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    Ok(img)
}

fn flatten_on_white(img: &DynamicImage) -> image::RgbImage {
    let rgba = img.to_rgba8();
    let mut out = image::RgbImage::new(rgba.width(), rgba.height());
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = p[3] as u32;
        let blend = |c: u8| (((c as u32) * a + 255 * (255 - a) + 127) / 255) as u8;
        out.put_pixel(x, y, image::Rgb([blend(p[0]), blend(p[1]), blend(p[2])]));
    }
    out
}

/// Minimal one-page PDF: the picture, JPEG-compressed, filling a page of its own size (1 px = 0.75 pt).
pub fn pdf_from_jpeg(jpeg: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (pw, ph) = (w as f64 * 0.75, h as f64 * 0.75);
    let content = format!("q\n{pw:.2} 0 0 {ph:.2} 0 0 cm\n/Im0 Do\nQ\n");
    let mut out: Vec<u8> = Vec::new();
    let mut offsets: Vec<usize> = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut obj = |out: &mut Vec<u8>, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offsets.len()).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    obj(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
    obj(&mut out, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    obj(&mut out, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>").as_bytes());
    let mut c = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
    c.extend_from_slice(content.as_bytes());
    c.extend_from_slice(b"endstream");
    obj(&mut out, &c);
    let mut im = format!("<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n", jpeg.len()).into_bytes();
    im.extend_from_slice(jpeg);
    im.extend_from_slice(b"\nendstream");
    obj(&mut out, &im);
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    out
}

fn encode_jpeg(img: &DynamicImage, quality: u8) -> Result<Vec<u8>, String> {
    let rgb = flatten_on_white(img);
    let mut buf = Vec::new();
    JpegEncoder::new_with_quality(&mut buf, quality.clamp(1, 100)).write_image(rgb.as_raw(), rgb.width(), rgb.height(), ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
    Ok(buf)
}

fn ico_frames(img: &DynamicImage) -> Result<Vec<u8>, String> {
    let side = img.width().max(img.height());
    // Pad to a square so the icon is not stretched.
    let mut sq = RgbaImage::from_pixel(side, side, Rgba([0, 0, 0, 0]));
    imageops::overlay(&mut sq, &img.to_rgba8(), ((side - img.width()) / 2) as i64, ((side - img.height()) / 2) as i64);
    let mut sizes: Vec<u32> = [16u32, 24, 32, 48, 64, 128, 256].into_iter().filter(|s| *s <= side.min(256)).collect();
    if sizes.is_empty() {
        sizes.push(16);
    }
    let mut frames = Vec::new();
    for s in sizes {
        let r = imageops::resize(&sq, s, s, FilterType::Lanczos3);
        frames.push(IcoFrame::as_png(r.as_raw(), s, s, ExtendedColorType::Rgba8).map_err(|e| e.to_string())?);
    }
    let mut buf = Vec::new();
    IcoEncoder::new(&mut buf).encode_images(&frames).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// Encodes `img` in `fmt` (png, jpg, webp, bmp, tiff, ico, pdf). `avif` is not handled here.
pub fn encode(img: &DynamicImage, fmt: &str, q: Quality) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    match fmt {
        "png" => {
            let rgba = img.to_rgba8();
            let opaque = rgba.pixels().all(|p| p[3] == 255);
            let enc = image::codecs::png::PngEncoder::new_with_quality(&mut buf, image::codecs::png::CompressionType::Default, image::codecs::png::FilterType::Adaptive);
            if opaque {
                let rgb = img.to_rgb8();
                enc.write_image(rgb.as_raw(), rgb.width(), rgb.height(), ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
            } else {
                enc.write_image(rgba.as_raw(), rgba.width(), rgba.height(), ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
            }
        }
        "jpg" | "jpeg" => return encode_jpeg(img, q.jpg),
        "webp" => {
            let rgba = img.to_rgba8();
            let mem = webp::Encoder::from_rgba(rgba.as_raw(), rgba.width(), rgba.height()).encode(q.webp as f32);
            return Ok(mem.to_vec());
        }
        "bmp" => {
            let rgb = flatten_on_white(img);
            image::codecs::bmp::BmpEncoder::new(&mut buf).write_image(rgb.as_raw(), rgb.width(), rgb.height(), ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
        }
        "tiff" | "tif" => {
            let rgba = img.to_rgba8();
            let mut cur = Cursor::new(Vec::new());
            image::codecs::tiff::TiffEncoder::new(&mut cur).write_image(rgba.as_raw(), rgba.width(), rgba.height(), ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
            return Ok(cur.into_inner());
        }
        "ico" => return ico_frames(img),
        "pdf" => {
            let jpeg = encode_jpeg(img, 90)?;
            return Ok(pdf_from_jpeg(&jpeg, img.width(), img.height()));
        }
        other => return Err(format!("unsupported picture format: {other}")),
    }
    Ok(buf)
}

// ───────────────────────────── edits ─────────────────────────────

/// The editor's list of edits for a picture.
///
/// Order of application: flips, quarter turns, straightening, crop, resize. The crop rectangle is
/// relative (0..1) to the picture after the first three steps, so the preview in the WebView and the full-resolution
/// result agree whatever the size of the original.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct PhotoSpec {
    pub flip_h: bool,
    pub flip_v: bool,
    /// Clockwise quarter turns: 0, 1, 2, 3.
    pub turns: u32,
    /// Straightening in degrees, clockwise, -45..45.
    pub angle: f32,
    /// x, y, w, h as fractions of the transformed picture.
    pub crop: Option<[f64; 4]>,
    /// Final size in pixels.
    pub resize: Option<[u32; 2]>,
    /// Final size as a percentage of the cropped picture (batch "Resize"); used when `resize` is absent.
    pub scale_pct: Option<f32>,
    /// jpg, png, webp, bmp, tiff, ico, pdf, avif.
    pub format: String,
    pub quality: Option<u8>,
}

/// Rotates by `deg` (clockwise) around the centre. The canvas keeps its size, new corners are transparent.
pub fn straighten(img: &DynamicImage, deg: f32) -> DynamicImage {
    if deg.abs() < 0.005 {
        return img.clone();
    }
    let src = img.to_rgba8();
    let (w, h) = src.dimensions();
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let (sin, cos) = deg.to_radians().sin_cos();
    let mut out = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            // Inverse mapping: where in the source does this output pixel come from.
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let sx = dx * cos + dy * sin + cx - 0.5;
            let sy = -dx * sin + dy * cos + cy - 0.5;
            if sx < -0.5 || sy < -0.5 || sx > w as f32 - 0.5 || sy > h as f32 - 0.5 {
                continue;
            }
            let (x0, y0) = (sx.floor().max(0.0), sy.floor().max(0.0));
            let (fx, fy) = (sx - x0, sy - y0);
            let (x0, y0) = (x0 as u32, y0 as u32);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (p00, p10, p01, p11) = (src.get_pixel(x0, y0), src.get_pixel(x1, y0), src.get_pixel(x0, y1), src.get_pixel(x1, y1));
            let mut px = [0u8; 4];
            for c in 0..4 {
                let top = p00[c] as f32 * (1.0 - fx) + p10[c] as f32 * fx;
                let bot = p01[c] as f32 * (1.0 - fx) + p11[c] as f32 * fx;
                px[c] = (top * (1.0 - fy) + bot * fy).round() as u8;
            }
            out.put_pixel(x, y, Rgba(px));
        }
    }
    DynamicImage::ImageRgba8(out)
}

/// The picture after flips, turns and straightening: the frame the crop rectangle refers to.
pub fn transformed(img: &DynamicImage, spec: &PhotoSpec) -> DynamicImage {
    let mut im = img.clone();
    if spec.flip_h {
        im = im.fliph();
    }
    if spec.flip_v {
        im = im.flipv();
    }
    im = match spec.turns % 4 {
        1 => im.rotate90(),
        2 => im.rotate180(),
        3 => im.rotate270(),
        _ => im,
    };
    straighten(&im, spec.angle.clamp(-45.0, 45.0))
}

/// Pixel rectangle (x, y, w, h) of a relative crop on a picture of `w` x `h`, always inside it and at least 1 px.
pub fn crop_rect(crop: [f64; 4], w: u32, h: u32) -> (u32, u32, u32, u32) {
    let x0 = (crop[0].clamp(0.0, 1.0) * w as f64).round() as u32;
    let y0 = (crop[1].clamp(0.0, 1.0) * h as f64).round() as u32;
    let x1 = ((crop[0] + crop[2]).clamp(0.0, 1.0) * w as f64).round() as u32;
    let y1 = ((crop[1] + crop[3]).clamp(0.0, 1.0) * h as f64).round() as u32;
    let x0 = x0.min(w.saturating_sub(1));
    let y0 = y0.min(h.saturating_sub(1));
    (x0, y0, x1.saturating_sub(x0).clamp(1, w - x0), y1.saturating_sub(y0).clamp(1, h - y0))
}

/// Applies the whole list of edits to the oriented original.
pub fn apply_edits(img: &DynamicImage, spec: &PhotoSpec) -> DynamicImage {
    let mut im = transformed(img, spec);
    if let Some(c) = spec.crop {
        let (x, y, w, h) = crop_rect(c, im.width(), im.height());
        im = im.crop_imm(x, y, w, h);
    }
    let resize = spec.resize.or_else(|| {
        spec.scale_pct.filter(|p| *p > 0.0 && (*p - 100.0).abs() > 0.01).map(|p| {
            let k = p as f64 / 100.0;
            [((im.width() as f64 * k).round() as u32).max(1), ((im.height() as f64 * k).round() as u32).max(1)]
        })
    });
    if let Some([w, h]) = resize {
        let (w, h) = (w.clamp(1, 16384), h.clamp(1, 16384));
        if (w, h) != im.dimensions() {
            im = im.resize_exact(w, h, FilterType::Lanczos3);
        }
    }
    im
}

/// A preview no larger than `max_side`, as JPEG (or PNG when it has transparency). Returns the bytes and the preview size.
pub fn preview(img: &DynamicImage, max_side: u32) -> Result<(Vec<u8>, u32, u32), String> {
    let small = if img.width().max(img.height()) > max_side { img.resize(max_side, max_side, FilterType::Triangle) } else { img.clone() };
    let has_alpha = small.color().has_alpha() && small.to_rgba8().pixels().any(|p| p[3] < 255);
    let bytes = if has_alpha { encode(&small, "png", Quality::default())? } else { encode_jpeg(&small, 88)? };
    Ok((bytes, small.width(), small.height()))
}

// ───────────────────────────── conversion ─────────────────────────────

/// Converts a picture file to `fmt` bytes (everything except avif).
pub fn convert_bytes(src: &Path, fmt: &str, q: Quality) -> Result<Vec<u8>, String> {
    let img = load_oriented(src)?;
    encode(&img, fmt, q)
}
