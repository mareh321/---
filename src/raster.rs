use image::{ImageFormat, ImageReader, Limits};
use std::io::Cursor;

const MAX_SIDE: u32 = 4096;

fn jpeg_reader(bytes: &[u8]) -> Option<ImageReader<Cursor<&[u8]>>> {
    if !bytes.starts_with(b"\xff\xd8") {
        return None;
    }
    Some(bounded_reader(bytes, ImageFormat::Jpeg))
}

fn bounded_reader(bytes: &[u8], format: ImageFormat) -> ImageReader<Cursor<&[u8]>> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader
}

pub fn image_metadata(bytes: &[u8]) -> Option<(&'static str, u32, u32)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let (width, height) = bounded_reader(bytes, ImageFormat::Png)
            .into_dimensions()
            .ok()?;
        Some(("image/png", width, height))
    } else if bytes.starts_with(b"BM") {
        let bmp = bmp_layout(bytes)?;
        Some(("image/bmp", bmp.width as u32, bmp.height as u32))
    } else {
        let (width, height) = jpeg_dimensions(bytes)?;
        Some(("image/jpeg", width, height))
    }
}

pub fn decode_png_rgba(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let image = bounded_reader(bytes, ImageFormat::Png)
        .decode()
        .ok()?
        .into_rgba8();
    let (width, height) = image.dimensions();
    Some((width as usize, height as usize, image.into_raw()))
}

pub fn fit_image_size((width, height): (u32, u32), bounds: (f32, f32)) -> (f32, f32) {
    let width = width.max(1) as f32;
    let height = height.max(1) as f32;
    let scale = (bounds.0 / width).min(bounds.1 / height).max(0.);
    (width * scale, height * scale)
}

pub fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    jpeg_reader(bytes)?.into_dimensions().ok()
}

pub fn decode_jpeg_rgba(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let image = jpeg_reader(bytes)?.decode().ok()?.into_rgba8();
    let (width, height) = image.dimensions();
    Some((width as usize, height as usize, image.into_raw()))
}

struct BmpLayout {
    offset: usize,
    width: usize,
    height: usize,
    top_down: bool,
    bytes_per_pixel: usize,
    row_stride: usize,
}

fn bmp_layout(bytes: &[u8]) -> Option<BmpLayout> {
    if bytes.len() < 54 || !bytes.starts_with(b"BM") {
        return None;
    }
    let offset = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]) as usize;
    let header_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]) as usize;
    if header_size < 40 || offset < 14_usize.checked_add(header_size)? {
        return None;
    }
    let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
    let h_signed = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
    let bpp = u16::from_le_bytes([bytes[28], bytes[29]]);
    let comp = u32::from_le_bytes([bytes[30], bytes[31], bytes[32], bytes[33]]);
    if w <= 0 || h_signed == 0 || comp != 0 || (bpp != 24 && bpp != 32) {
        return None;
    }
    let width = w as usize;
    let height = h_signed.unsigned_abs() as usize;
    if width > MAX_SIDE as usize || height > MAX_SIDE as usize {
        return None;
    }
    let bytes_per_px = (bpp / 8) as usize;
    let row_stride = (width * bytes_per_px).div_ceil(4) * 4;
    if offset.checked_add(row_stride * height)? > bytes.len() {
        return None;
    }
    Some(BmpLayout {
        offset,
        width,
        height,
        top_down: h_signed < 0,
        bytes_per_pixel: bytes_per_px,
        row_stride,
    })
}

pub fn decode_bmp_rgba(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let BmpLayout {
        offset,
        width,
        height,
        top_down,
        bytes_per_pixel: bytes_per_px,
        row_stride,
    } = bmp_layout(bytes)?;
    let mut rgba = vec![0u8; width * height * 4];
    for y in 0..height {
        let src_y = if top_down { y } else { height - 1 - y };
        let row = &bytes[offset + src_y * row_stride..];
        for x in 0..width {
            let s = x * bytes_per_px;
            let d = (y * width + x) * 4;
            rgba[d] = row[s + 2];
            rgba[d + 1] = row[s + 1];
            rgba[d + 2] = row[s];
            // BI_RGB uses BGR or BGRX. Its unused fourth byte carries no alpha.
            rgba[d + 3] = 255;
        }
    }
    Some((width, height, rgba))
}
