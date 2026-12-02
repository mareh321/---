use super::{compute_pages, page_labels};
use crate::editing::{
    decode_base64, ImageSpec, PageSettings, TextAlignment, TextFormat, TextScript,
};
use crate::rich_text::ParagraphList;
use crate::sheet::Sheet;
use std::{collections::HashMap, fmt::Write, ops::RangeInclusive};

pub fn render_rtf_report(
    title: &str,
    sheet: &Sheet,
    images: &HashMap<usize, ImageSpec>,
    settings: &PageSettings,
    precision: Option<usize>,
    range: Option<RangeInclusive<usize>>,
) -> String {
    let pages = compute_pages(sheet, settings.pagination_height());
    let paper = settings.paper.unwrap_or_default();
    let (width, height) = paper.dimensions_mm();
    let (content_width, content_height) = paper.content_points();
    let twips = |mm: f32| (mm * 1440. / 25.4).round() as u32;
    let mut rtf = String::from(r"{\rtf1\ansi\ansicpg1252\deff0\uc1");
    let _ = write!(rtf, r"{{\fonttbl");
    for (index, font) in crate::editing::TextFont::OPTIONS.iter().enumerate() {
        let _ = write!(rtf, r"{{\f{index}\fnil {};}}", font.name());
    }
    let _ = writeln!(
        rtf,
        r"}}\paperw{}\paperh{}\margl{}\margr{}\margt{}\margb{}{}",
        twips(width),
        twips(height),
        twips(paper.left),
        twips(paper.right),
        twips(paper.top),
        twips(paper.bottom),
        if paper.landscape { r"\landscape" } else { "" },
    );
    let total = pages.len();
    for (position, page) in pages
        .iter()
        .filter(|page| range.as_ref().is_none_or(|r| r.contains(&page.number)))
        .enumerate()
    {
        if position > 0 {
            rtf.push_str("\\page\n");
        }
        let labels = page_labels(settings, title, page.number, total);
        paragraph(&mut rtf, &labels.header, r"\b\fs26");
        for &index in &page.region_indices {
            let region = &sheet.regions[index];
            if let Some(image) = images.get(&index) {
                if !picture(&mut rtf, image, content_width, content_height) {
                    paragraph(&mut rtf, &format!("Изображение · {}", image.name), r"\i");
                }
            } else if region.visual.graphical {
                let caption = if region.visual.plot_calculation_disabled {
                    "Вычисление графика отключено"
                } else {
                    "График доступен в отчёте HTML или PDF"
                };
                paragraph(
                    &mut rtf,
                    &format!("#{} · {caption}", region.source_id),
                    r"\i",
                );
            } else if let Some(rich) = sheet.rendered_rich_text(index, precision) {
                for part in rich.paragraphs() {
                    let alignment = match part.format.alignment {
                        TextAlignment::Left => r"\ql",
                        TextAlignment::Center => r"\qc",
                        TextAlignment::Right => r"\qr",
                    };
                    let _ = write!(rtf, r"{{\pard{alignment}\sa100 ");
                    match part.format.list {
                        ParagraphList::None => {}
                        ParagraphList::Bulleted => rtf.push_str(r"\bullet\tab "),
                        ParagraphList::Numbered => {
                            let _ = write!(rtf, r"{}.\tab ", part.number);
                        }
                    }
                    for run in part.runs {
                        styled_run(&mut rtf, run.text, run.format);
                    }
                    rtf.push_str("\\par}\n");
                }
            } else if let Some(text) = &region.text {
                let format = region
                    .visual
                    .text_format
                    .unwrap_or_else(|| TextFormat::for_heading(region.visual.heading));
                rtf.push_str(r"{\pard\sa100 ");
                styled_run(&mut rtf, text, format);
                rtf.push_str("\\par}\n");
            } else {
                let formula = if region.visual.formula.is_empty() {
                    &region.label
                } else {
                    &region.visual.formula
                };
                let text = match sheet.display_with_precision(index, precision) {
                    Ok(_) if region.visual.function => formula.clone(),
                    Ok(value) if formula.ends_with('→') => format!("{formula} {value}"),
                    Ok(value) => format!("{formula} = {value}"),
                    Err(error) => format!("{formula} · {error}"),
                };
                paragraph(&mut rtf, &text, "");
            }
        }
        for label in [&labels.footer, &labels.number] {
            if !label.is_empty() {
                paragraph(&mut rtf, label, r"\i\fs18");
            }
        }
    }
    rtf.push('}');
    rtf
}

fn paragraph(rtf: &mut String, text: &str, controls: &str) {
    let _ = write!(rtf, r"{{\pard\sa100{controls} ");
    escape(rtf, text);
    rtf.push_str("\\par}\n");
}

fn styled_run(rtf: &mut String, text: &str, format: TextFormat) {
    let font = crate::editing::TextFont::OPTIONS
        .iter()
        .position(|&font| font == format.font)
        .unwrap_or(0);
    let _ = write!(rtf, r"{{\f{font}\fs{}", u32::from(format.size) * 2);
    for (enabled, control) in [
        (format.bold, r"\b"),
        (format.italic, r"\i"),
        (format.underline, r"\ul"),
        (matches!(format.script, TextScript::Superscript), r"\super"),
        (matches!(format.script, TextScript::Subscript), r"\sub"),
    ] {
        if enabled {
            rtf.push_str(control);
        }
    }
    rtf.push(' ');
    escape(rtf, text);
    rtf.push('}');
}

fn escape(rtf: &mut String, text: &str) {
    for character in text.encode_utf16() {
        match character {
            9 => rtf.push_str(r"\tab "),
            10 => rtf.push_str(r"\line "),
            13 => {}
            92 | 123 | 125 => {
                rtf.push('\\');
                rtf.push(char::from(character as u8));
            }
            32..=126 => rtf.push(char::from(character as u8)),
            _ => {
                let _ = write!(rtf, r"\u{}?", character as i16);
            }
        }
    }
}

fn picture(rtf: &mut String, image: &ImageSpec, content_width: f32, content_height: f32) -> bool {
    use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder};
    let Some(mut bytes) = decode_base64(&image.data_base64) else {
        return false;
    };
    let (kind, width, height) = match image.mime.as_str() {
        "image/png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => {
            (r"\pngblip", image.width.max(1), image.height.max(1))
        }
        "image/jpeg" => {
            let Some((width, height)) = crate::raster::jpeg_dimensions(&bytes) else {
                return false;
            };
            (r"\jpegblip", width, height)
        }
        "image/bmp" => {
            let Some((width, height, rgba)) = crate::raster::decode_bmp_rgba(&bytes) else {
                return false;
            };
            let (width, height) = (width as u32, height as u32);
            bytes.clear();
            if PngEncoder::new(&mut bytes)
                .write_image(&rgba, width, height, ExtendedColorType::Rgba8)
                .is_err()
            {
                return false;
            }
            (r"\pngblip", width, height)
        }
        _ => return false,
    };
    let scale = 0.75_f32
        .min(content_width / width as f32)
        .min(content_height * 0.75 / height as f32);
    let _ = write!(
        rtf,
        r"{{\pard{{\pict{kind}\picw{width}\pich{height}\picwgoal{}\pichgoal{} ",
        (width as f32 * scale * 20.).round().max(1.) as u32,
        (height as f32 * scale * 20.).round().max(1.) as u32
    );
    for row in bytes.chunks(48) {
        for byte in row {
            let _ = write!(rtf, "{byte:02x}");
        }
        rtf.push('\n');
    }
    rtf.push_str("}\\par}\n");
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editing::encode_base64;

    #[test]
    fn raster_compat_bmp_embeds_real_png_pixels_in_rtf() {
        let mut bmp = vec![0_u8; 62];
        bmp[..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&62_u32.to_le_bytes());
        bmp[10..14].copy_from_slice(&54_u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40_u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&1_i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&2_i32.to_le_bytes());
        bmp[26..28].copy_from_slice(&1_u16.to_le_bytes());
        bmp[28..30].copy_from_slice(&32_u16.to_le_bytes());
        bmp[54..].copy_from_slice(&[200, 30, 20, 255, 10, 20, 240, 128]);

        let mut image = ImageSpec {
            name: "Scheme".into(),
            mime: "image/bmp".into(),
            width: 320,
            height: 220,
            data_base64: encode_base64(&bmp),
        };
        let mut rtf = String::new();
        assert!(picture(&mut rtf, &image, 400., 600.));
        let (_, payload) = rtf
            .split_once(r"\pngblip\picw1\pich2\picwgoal15\pichgoal30 ")
            .unwrap();
        let hex: String = payload.split_once('}').unwrap().0.lines().collect();
        let png: Vec<_> = (0..hex.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).unwrap())
            .collect();
        let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .unwrap()
            .into_rgba8();
        assert_eq!(decoded.dimensions(), (1, 2));
        assert_eq!(decoded.into_raw(), vec![240, 20, 10, 128, 20, 30, 200, 255]);
        image.data_base64 = encode_base64(&bmp[..58]);
        assert!(!picture(&mut String::new(), &image, 400., 600.));
    }
}
