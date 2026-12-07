use crate::editing::{
    chart_column_width, stem_base_fraction, ChartLine, ChartMarker, ChartOptions, ChartTraceStyle,
    LegendPlacement, PageSettings,
};
use crate::sheet::Sheet;
use crate::value::Calc;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

mod rtf;
pub use rtf::{render_rtf_report, render_rtf_report_with_charts};

pub type CurveData = Vec<(String, Vec<Option<[f64; 2]>>)>;

pub struct ChartReport<'a> {
    pub curves: &'a Calc<CurveData>,
    pub options: &'a ChartOptions,
    pub is_polar: bool,
    pub title: &'a str,
}

pub struct Plot3dReport<'a> {
    pub grid: &'a Calc<crate::sheet::SurfaceGrid>,
    pub spec: &'a crate::editing::Plot3dSpec,
}

#[derive(Clone, Debug)]
pub struct PageSlice {
    pub number: usize,
    pub top_y: f32,
    pub bottom_y: f32,
    pub region_indices: Vec<usize>,
    pub break_region: Option<usize>,
}

pub fn is_page_break_region(sheet: &Sheet, index: usize) -> bool {
    sheet.regions[index].is_page_break()
}

pub fn printed_page_range(
    first_page: usize,
    count: usize,
    from: usize,
    through: usize,
) -> Calc<std::ops::RangeInclusive<usize>> {
    let last = count
        .checked_sub(1)
        .and_then(|offset| first_page.checked_add(offset))
        .ok_or("нет доступных страниц")?;
    if first_page <= from && from <= through && through <= last {
        Ok((from - first_page + 1)..=(through - first_page + 1))
    } else {
        Err(format!(
            "Укажите диапазон страниц от {first_page} до {last}"
        ))
    }
}

/// Splits visible regions of the sheet into printable pages.
/// Used identically by both the desktop Print Preview and the HTML/PDF exporter.
pub fn compute_pages(sheet: &Sheet, page_height: f32) -> Vec<PageSlice> {
    let page_height = page_height.clamp(300.0, 2400.0);
    let mut visible: Vec<(usize, f32, f32)> = sheet
        .regions
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.imported)
        .map(|(idx, r)| (idx, r.visual.top, r.visual.top + r.visual.height))
        .collect();
    visible.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));

    let mut pages = Vec::new();
    let mut current_top = 0.0f32;
    let mut current_indices = Vec::new();

    for (idx, top, bottom) in visible {
        if is_page_break_region(sheet, idx) {
            let cut = top.max(current_top + 1.0);
            pages.push(PageSlice {
                number: pages.len() + 1,
                top_y: current_top,
                bottom_y: cut,
                region_indices: std::mem::take(&mut current_indices),
                break_region: Some(idx),
            });
            current_top = bottom;
            continue;
        }
        while bottom - current_top > page_height && !current_indices.is_empty() {
            let cut = (current_top + page_height).min(top.max(current_top + 1.0));
            pages.push(PageSlice {
                number: pages.len() + 1,
                top_y: current_top,
                bottom_y: cut,
                region_indices: std::mem::take(&mut current_indices),
                break_region: None,
            });
            current_top = cut;
        }
        current_indices.push(idx);
    }

    if !current_indices.is_empty() || pages.is_empty() {
        let last_bottom = current_indices
            .iter()
            .map(|&idx| sheet.regions[idx].visual.top + sheet.regions[idx].visual.height)
            .fold(current_top + page_height, f32::max);
        pages.push(PageSlice {
            number: pages.len() + 1,
            top_y: current_top,
            bottom_y: last_bottom,
            region_indices: current_indices,
            break_region: None,
        });
    }
    pages
}

pub struct PageLabels {
    pub header: String,
    pub footer: String,
    pub number: String,
}

pub fn page_labels(settings: &PageSettings, title: &str, index: usize, total: usize) -> PageLabels {
    let number = settings.first_page.saturating_add(index.saturating_sub(1));
    let header = settings.header.trim();
    PageLabels {
        header: if header.is_empty() {
            title.to_owned()
        } else {
            page_fields(header, title, number, total)
        },
        footer: page_fields(settings.footer.trim(), title, number, total),
        number: if !settings.show_page_numbers {
            String::new()
        } else if settings.first_page == 1 {
            format!("Стр. {number} из {total}")
        } else {
            format!("Стр. {number}")
        },
    }
}

fn page_fields(template: &str, title: &str, number: usize, total: usize) -> String {
    let mut rendered = String::new();
    let mut tail = template;
    while let Some((before, after)) = tail.split_once('{') {
        rendered.push_str(before);
        if let Some(after) = after.strip_prefix("page}") {
            let _ = write!(rendered, "{number}");
            tail = after;
        } else if let Some(after) = after.strip_prefix("pages}") {
            let _ = write!(rendered, "{total}");
            tail = after;
        } else if let Some(after) = after.strip_prefix("title}") {
            rendered.push_str(title);
            tail = after;
        } else {
            rendered.push('{');
            tail = after;
        }
    }
    rendered.push_str(tail);
    rendered
}

fn report_anchors(
    sheet: &Sheet,
    indices: impl IntoIterator<Item = usize>,
) -> HashMap<&str, Option<usize>> {
    let mut anchors = HashMap::new();
    for idx in indices {
        let id = sheet.regions[idx].source_id.as_str();
        anchors
            .entry(id)
            .and_modify(|index| *index = None)
            .or_insert(Some(idx));
    }
    anchors
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn tick_str(n: f64) -> String {
    if n.abs() >= 10_000. || (n.abs() > 0. && n.abs() < 0.001) {
        format!("{n:.1e}")
    } else {
        let s = format!("{n:.3}");
        s.trim_end_matches('0').trim_end_matches('.').into()
    }
}

fn map_coord(v: f64, log: bool) -> Option<f64> {
    if log {
        (v > 0. && v.is_finite()).then(|| v.log10())
    } else {
        v.is_finite().then_some(v)
    }
}

fn unmap_coord(u: f64, log: bool) -> f64 {
    if log {
        10_f64.powf(u)
    } else {
        u
    }
}

fn write_chart_marker(
    svg: &mut String,
    marker: ChartMarker,
    (x, y): (f64, f64),
    radius: f64,
    color: &str,
) {
    let left = x - radius;
    let right = x + radius;
    let top = y - radius;
    let bottom = y + radius;
    match marker {
        ChartMarker::Circle => {
            let _ = write!(
                svg,
                r#"<circle cx="{x:.1}" cy="{y:.1}" r="{radius:.1}" fill="{color}"/>"#
            );
        }
        ChartMarker::CircleOutline => {
            let _ = write!(
                svg,
                r#"<circle cx="{x:.1}" cy="{y:.1}" r="{radius:.1}" fill="none" stroke="{color}" stroke-width="1.5"/>"#
            );
        }
        ChartMarker::Square => {
            let size = radius * 2.;
            let _ = write!(
                svg,
                r#"<rect x="{left:.1}" y="{top:.1}" width="{size:.1}" height="{size:.1}" fill="{color}"/>"#
            );
        }
        ChartMarker::Diamond => {
            let _ = write!(
                svg,
                r#"<polygon points="{x:.1},{top:.1} {right:.1},{y:.1} {x:.1},{bottom:.1} {left:.1},{y:.1}" fill="{color}"/>"#
            );
        }
        ChartMarker::Triangle => {
            let _ = write!(
                svg,
                r#"<polygon points="{x:.1},{top:.1} {right:.1},{bottom:.1} {left:.1},{bottom:.1}" fill="{color}"/>"#
            );
        }
        ChartMarker::Cross => {
            let _ = write!(
                svg,
                r#"<path d="M{left:.1},{top:.1} L{right:.1},{bottom:.1} M{right:.1},{top:.1} L{left:.1},{bottom:.1}" fill="none" stroke="{color}" stroke-width="1.5"/>"#
            );
        }
        ChartMarker::Auto | ChartMarker::None => {}
    }
}

fn render_chart_svg(chart: &ChartReport<'_>) -> String {
    const COLORS: [&str; 4] = ["#006f69", "#9c411f", "#4a4ea3", "#803974"];
    let w = 640.0f64;
    let h = 300.0f64;
    let Ok(curves) = chart.curves else {
        let err = chart.curves.as_ref().unwrap_err();
        return format!(
            "<div class=\"chart-err\">График ({}): {}</div>",
            escape_html(chart.title),
            escape_html(err)
        );
    };

    let options = chart.options;
    let format = &options.appearance;
    let title = format.title.trim();
    let top_title = if !title.is_empty() && !format.title_below {
        20.
    } else {
        0.
    };
    let bottom_title = if !title.is_empty() && format.title_below {
        20.
    } else {
        0.
    };
    let secondary = options.secondary_axis(chart.is_polar);
    let [log_x, log_y, log_y2] = options.axis_logarithmic(chart.is_polar);
    let left = 62.0;
    let right = w - if secondary.is_some() { 80. } else { 20. };
    let placement = options.show_legend.then_some(format.legend_placement);
    let top = if placement == Some(LegendPlacement::Above) {
        32.
    } else {
        16.
    } + top_title;
    let bottom_legend = if placement == Some(LegendPlacement::Below) {
        20.
    } else {
        0.
    };
    let bottom = if options.x_label.is_empty() {
        h - 32.0
    } else {
        h - 44.0
    } - bottom_title
        - bottom_legend;
    let gw = right - left;
    let gh = bottom - top;

    let Some([x, y, y2]) = options.mapped_bounds(
        curves
            .iter()
            .enumerate()
            .map(|(i, (_, points))| (i, points.as_slice())),
        chart.is_polar,
    ) else {
        return "<div class=\"chart-err\">Нет точек для отображения графика</div>".into();
    };
    let mut bounds = [x, y];
    if (options.equal_scale || chart.is_polar) && !log_x && !log_y {
        let cx = 0.5 * (bounds[0][0] + bounds[0][1]);
        let cy = 0.5 * (bounds[1][0] + bounds[1][1]);
        let sx = gw / (bounds[0][1] - bounds[0][0]);
        let sy = gh / (bounds[1][1] - bounds[1][0]);
        let s = sx.min(sy);
        let hx = gw / (2.0 * s);
        let hy = gh / (2.0 * s);
        bounds[0] = [cx - hx, cx + hx];
        bounds[1] = [cy - hy, cy + hy];
    }

    let [[xmin, xmax], [ymin, ymax]] = bounds;
    let project = |[x, y]: [f64; 2], secondary: bool| -> Option<(f64, f64)> {
        let mx = map_coord(x, log_x)?;
        let (log, [min, max]) = if secondary {
            (log_y2, y2)
        } else {
            (log_y, bounds[1])
        };
        let my = map_coord(y, log)?;
        let px = left + ((mx - xmin) / (xmax - xmin)) * gw;
        let py = bottom - ((my - min) / (max - min)) * gh;
        (px.is_finite() && py.is_finite()).then_some((px, py))
    };

    let mut svg = String::with_capacity(4096);
    let _ = write!(
        svg,
        "<svg class=\"chart-svg\" viewBox=\"0 0 {w} {h}\" xmlns=\"http://www.w3.org/2000/svg\">"
    );
    let _ = write!(
        svg,
        "<rect x=\"0.5\" y=\"0.5\" width=\"{}\" height=\"{}\" rx=\"6\" fill=\"#ffffff\" stroke=\"#dae4e8\"/>",
        w - 1.0,
        h - 1.0
    );
    for axis in 0..2 {
        let count = format.divisions[axis].clamp(1, 20);
        for i in 0..=count {
            let r = f64::from(i) / f64::from(count);
            let (x, y, align, value) = if axis == 0 {
                let x = left + r * gw;
                if format.grid[axis] {
                    let _ = write!(svg, "<line x1=\"{x:.1}\" y1=\"{top:.1}\" x2=\"{x:.1}\" y2=\"{bottom:.1}\" stroke=\"#e5edf0\"/>");
                }
                (
                    x,
                    bottom + 14.,
                    "middle",
                    unmap_coord(xmin + (xmax - xmin) * r, log_x),
                )
            } else {
                let y = bottom - r * gh;
                if format.grid[axis] {
                    let _ = write!(svg, "<line x1=\"{left:.1}\" y1=\"{y:.1}\" x2=\"{right:.1}\" y2=\"{y:.1}\" stroke=\"#e5edf0\"/>");
                }
                (
                    left - 6.,
                    y + 3.5,
                    "end",
                    unmap_coord(ymin + (ymax - ymin) * r, log_y),
                )
            };
            if format.numbers[axis] {
                let _ = write!(svg, "<text x=\"{x:.1}\" y=\"{y:.1}\" text-anchor=\"{align}\" font-size=\"10\" fill=\"#2f4651\">{}</text>", escape_html(&format.tick(value)));
            }
        }
    }
    if let Some(secondary) = secondary {
        svg.push_str("<g class=\"chart-y2\">");
        let axis_visible = format.axes != crate::editing::AxisPlacement::Hidden;
        if axis_visible {
            let _ = write!(svg, "<line x1=\"{right:.1}\" y1=\"{top:.1}\" x2=\"{right:.1}\" y2=\"{bottom:.1}\" stroke=\"#90a2aa\"/>");
        }
        let [min, max] = y2;
        let [r, g, b] = secondary.grid_color;
        let grid_color = format!("#{r:02x}{g:02x}{b:02x}");
        let count = secondary.divisions.clamp(1, 20);
        for i in 0..=count {
            let r = f64::from(i) / f64::from(count);
            let y = bottom - r * gh;
            if secondary.grid {
                let _ = write!(svg, "<line x1=\"{left:.1}\" y1=\"{y:.1}\" x2=\"{right:.1}\" y2=\"{y:.1}\" stroke=\"{grid_color}\" stroke-dasharray=\"4 4\"/>");
            }
            if axis_visible {
                let _ = write!(svg, "<line x1=\"{right:.1}\" y1=\"{y:.1}\" x2=\"{:.1}\" y2=\"{y:.1}\" stroke=\"#90a2aa\"/>", right + 3.);
            }
            if secondary.numbers {
                let value = unmap_coord(min + (max - min) * r, log_y2);
                let _ = write!(
                    svg,
                    "<text x=\"{:.1}\" y=\"{:.1}\" font-size=\"10\" fill=\"#2f4651\">{}</text>",
                    right + 6.,
                    y + 3.5,
                    escape_html(&format.tick(value))
                );
            }
        }
        let [r, g, b] = secondary.marker_color;
        let marker_color = format!("#{r:02x}{g:02x}{b:02x}");
        for (value, fraction) in secondary.visible_markers(y2) {
            let y = bottom - fraction * gh;
            let _ = write!(
                svg,
                "<g class=\"chart-y2-marker\"><line x1=\"{left:.1}\" y1=\"{y:.1}\" x2=\"{right:.1}\" y2=\"{y:.1}\" stroke=\"{marker_color}\"/><text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" font-size=\"10\" fill=\"{marker_color}\">{}</text></g>",
                right - 4., (y - 3.).max(top + 10.), escape_html(&format.tick(value)),
            );
        }
        if !secondary.label.is_empty() {
            let _ = write!(svg, "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" font-size=\"11\" fill=\"#2f4651\">{}</text>",
                w - 6., top - 4., escape_html(&secondary.label));
        }
        svg.push_str("</g>");
    }
    if chart.is_polar {
        if let Some((cx, cy)) = project([0., 0.], false) {
            let _ = write!(
                svg,
                r#"<svg x="{left}" y="{top}" width="{gw}" height="{gh}" viewBox="{left} {top} {gw} {gh}" overflow="hidden">"#
            );
            for radius in options.radial_markers(bounds) {
                if let Some((edge, _)) = project([radius, 0.], false) {
                    let _ = write!(
                        svg,
                        r##"<g class="chart-radius-marker"><circle cx="{cx:.2}" cy="{cy:.2}" r="{:.2}" fill="none" stroke="#b93636"/><text x="{:.2}" y="{:.2}" text-anchor="end" font-size="10" fill="#b93636">{}</text></g>"##,
                        edge - cx,
                        edge.clamp(left + 10., right - 4.),
                        (cy - 3.).clamp(top + 10., bottom),
                        escape_html(&format.tick(radius))
                    );
                }
            }
            svg.push_str("</svg>");
        }
    } else {
        for (value, fraction) in options.marker_positions(0, bounds[0], log_x) {
            let x = left + fraction * gw;
            let _ = write!(
                svg,
                r##"<g class="chart-x-marker"><line x1="{x:.2}" x2="{x:.2}" y1="{top}" y2="{bottom}" stroke="#b93636"/><text x="{x:.2}" y="{:.2}" text-anchor="middle" font-size="10" fill="#b93636">{}</text></g>"##,
                top + 12.,
                escape_html(&format.tick(value))
            );
        }
        for (value, fraction) in options.marker_positions(1, bounds[1], log_y) {
            let y = bottom - fraction * gh;
            let _ = write!(
                svg,
                r##"<g class="chart-y-marker"><line x1="{left}" x2="{right}" y1="{y:.2}" y2="{y:.2}" stroke="#b93636"/><text x="{:.2}" y="{:.2}" font-size="10" fill="#b93636">{}</text></g>"##,
                left + 4.,
                (y - 3.).max(top + 10.),
                escape_html(&format.tick(value))
            );
        }
    }
    if !title.is_empty() {
        let y = if format.title_below { h - 6. } else { 15. };
        let _ = write!(svg, "<text x=\"{}\" y=\"{y}\" text-anchor=\"middle\" font-size=\"13\" fill=\"#2f4651\">{}</text>", w / 2., escape_html(title));
    }
    let [at_x, at_y] = format.axes.positions(bounds, [log_x, log_y]);
    if let Some(x) = at_x {
        let x = left + x * gw;
        let _ = write!(
            svg,
            "<line x1=\"{x:.1}\" y1=\"{top:.1}\" x2=\"{x:.1}\" y2=\"{bottom:.1}\" stroke=\"#90a2aa\"/>"
        );
    }
    if let Some(y) = at_y {
        let y = bottom - y * gh;
        let _ = write!(
            svg,
            "<line x1=\"{left:.1}\" y1=\"{y:.1}\" x2=\"{right:.1}\" y2=\"{y:.1}\" stroke=\"#90a2aa\"/>"
        );
    }
    if !options.x_label.is_empty() {
        let _ = write!(
            svg,
            "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"11\" fill=\"#2f4651\">{}</text>",
            left + gw * 0.5,
            h - 6.0 - bottom_title - bottom_legend,
            escape_html(&options.x_label)
        );
    }
    if !options.y_label.is_empty() {
        let _ = write!(
            svg,
            "<text x=\"8\" y=\"{:.1}\" font-size=\"11\" fill=\"#2f4651\">{}</text>",
            top - 4.0,
            escape_html(&options.y_label)
        );
    }

    let step_x = gw / curves.len().max(1) as f64;
    let corner = placement.and_then(|p| p.corner_box([left, top, right, bottom], curves.len()));
    let mut legend = String::new();
    if let Some(panel) = &corner {
        let _ = write!(legend,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"3\" fill=\"#fff\" fill-opacity=\"0.96\" stroke=\"#e5edf0\"/>",
            panel.x, panel.y, panel.width, panel.height
        );
    }
    let default_style = ChartTraceStyle::default();
    let clip_traces = secondary.is_some()
        || options
            .error_margins
            .iter()
            .any(|margins| !margins.is_empty())
        || format.traces.iter().take(curves.len()).any(|style| {
            matches!(
                style.line,
                ChartLine::Steps | ChartLine::Stems | ChartLine::Columns
            )
        });
    if clip_traces {
        let _ = write!(svg, "<svg x=\"{left:.1}\" y=\"{top:.1}\" width=\"{gw:.1}\" height=\"{gh:.1}\" viewBox=\"{left:.1} {top:.1} {gw:.1} {gh:.1}\" overflow=\"hidden\">");
    }
    for (s_idx, (name, pts)) in curves.iter().enumerate() {
        let style = format.traces.get(s_idx).unwrap_or(&default_style);
        let line = style.line.for_plot(chart.is_polar);
        let uses_y2 = options.trace_uses_y2(s_idx, chart.is_polar);
        let (stem_bounds, stem_log) = if uses_y2 {
            (y2, log_y2)
        } else {
            (bounds[1], log_y)
        };
        let baseline = bottom - gh * stem_base_fraction(stem_bounds, stem_log);
        let column_width = if line == ChartLine::Columns {
            chart_column_width(
                pts.iter()
                    .flatten()
                    .filter_map(|&point| project(point, uses_y2).map(|p| p.0)),
                gw,
            )
        } else {
            0.
        };
        let polar_origin = chart.is_polar.then(|| project([0., 0.], false)).flatten();
        let marker = style.marker_shape(options.markers);
        let diameter = f64::from(style.marker_diameter(4.8));
        let legacy =
            style.marker == ChartMarker::Auto && style.marker_every == 0 && style.marker_size == 0;
        let custom = style
            .color
            .map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"));
        let color = custom.as_deref().unwrap_or(COLORS[s_idx % COLORS.len()]);
        let label = if style.label.trim().is_empty() {
            name
        } else {
            &style.label
        };
        let dash = if style.line == ChartLine::Dashed {
            r#" stroke-dasharray="7 4""#
        } else {
            ""
        };
        let legend_row = if let Some(panel) = &corner {
            Some((
                panel.x + 5.,
                panel.row_y(s_idx, curves.len()),
                panel.width - 10.,
            ))
        } else {
            match placement {
                Some(LegendPlacement::Above) => {
                    Some((left + s_idx as f64 * step_x, 10. + top_title, step_x))
                }
                Some(LegendPlacement::Below) => {
                    Some((left + s_idx as f64 * step_x, h - bottom_title - 17., step_x))
                }
                _ => None,
            }
        };
        if let Some((lx, ly, width)) = legend_row {
            let swatch = ly + 6.;
            if line == ChartLine::Steps {
                let _ = write!(legend, "<path d=\"M{lx:.1},{} h7 v-6 h7\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{}\"/>", swatch + 3., style.line_width(1.8));
            } else if line == ChartLine::Stems {
                let _ = write!(legend, "<path d=\"M{:.1},{} v-7 m6,7 v-7\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{}\"/>", lx + 3., swatch + 4., style.line_width(1.8));
            } else if line == ChartLine::Columns {
                for x in [lx + 1., lx + 7.] {
                    let _ = write!(legend, "<rect x=\"{x:.1}\" y=\"{:.1}\" width=\"4\" height=\"8\" fill=\"{color}\"/>", swatch - 4.);
                }
            } else if line != ChartLine::Points {
                let width = style.line_width(2.);
                let _ = write!(legend,
                    "<line x1=\"{lx:.1}\" y1=\"{swatch}\" x2=\"{:.1}\" y2=\"{swatch}\" stroke=\"{color}\" stroke-width=\"{width}\"{dash}/>",
                    lx + 14.
                );
            }
            if let Some(marker) = marker {
                write_chart_marker(
                    &mut legend,
                    marker,
                    (lx + 7., swatch),
                    diameter.min(12.) / 2.,
                    color,
                );
            }
            let _ = write!(legend,
                "<svg x=\"{:.1}\" y=\"{ly:.1}\" width=\"{:.1}\" height=\"15\" overflow=\"hidden\"><text x=\"0\" y=\"10\" font-size=\"11\" fill=\"{color}\">{}</text></svg>",
                lx + 18.,
                (width - 18.).max(0.),
                escape_html(label)
            );
        }
        let mut run = Vec::new();
        let mut point_index = 0;
        let stride = style.marker_stride(pts.iter().flatten().count() / 60);
        for (index, pt) in pts.iter().enumerate() {
            let Some([x, y]) = *pt else { continue };
            let Some([lo, hi]) = options.y_error_bounds(s_idx, index, y) else {
                continue;
            };
            if project([x, y], uses_y2).is_none() {
                continue;
            }
            if let Some((x_pos, top)) = project([x, hi], uses_y2) {
                let base = project([x, lo], uses_y2).map(|p| p.1);
                let _ = write!(
                    svg,
                    "<path class=\"chart-error-bar\" d=\"M{x_pos:.1},{top:.1} V{:.1}",
                    base.unwrap_or(bottom)
                );
                for end in [Some(top), base].into_iter().flatten() {
                    let _ = write!(svg, " M{:.1},{end:.1} h6", x_pos - 3.);
                }
                let _ = write!(
                    svg,
                    "\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{}\"/>",
                    style.line_width(1.7)
                );
            }
        }
        for pt in pts.iter().copied().chain(std::iter::once(None)) {
            if let Some(val) = pt.and_then(|point| project(point, uses_y2)) {
                run.push(val);
                continue;
            }
            if line == ChartLine::Columns {
                for &(x, y) in &run {
                    let _ = write!(
                        svg,
                        "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{column_width:.1}\" height=\"{:.1}\" fill=\"{color}\"/>",
                        x - column_width / 2.,
                        y.min(baseline),
                        (y - baseline).abs(),
                    );
                }
            } else if line == ChartLine::Stems {
                for &(x, y) in &run {
                    let (base_x, base_y) = polar_origin.unwrap_or((x, baseline));
                    let _ = write!(svg, "<line x1=\"{base_x:.1}\" y1=\"{base_y:.1}\" x2=\"{x:.1}\" y2=\"{y:.1}\" stroke=\"{color}\" stroke-width=\"{}\"/>", style.line_width(1.8));
                }
            } else if run.len() > 1 && line != ChartLine::Points {
                let mut poly = String::new();
                for (i, &(x, y)) in run.iter().enumerate() {
                    if i > 0 {
                        if line == ChartLine::Steps {
                            let _ = write!(poly, " {x:.1},{:.1}", run[i - 1].1);
                        }
                        poly.push(' ');
                    }
                    let _ = write!(poly, "{x:.1},{y:.1}");
                }
                let _ = write!(
                    svg,
                    "<polyline fill=\"none\" stroke=\"{color}\" stroke-width=\"{}\"{dash} points=\"{poly}\"/>", style.line_width(1.8)
                );
            }
            let skip = (stride - point_index % stride) % stride;
            if legacy
                && !matches!(line, ChartLine::Stems | ChartLine::Columns)
                && run.len() == 1
                && (marker.is_none() || skip != 0)
            {
                write_chart_marker(&mut svg, ChartMarker::Circle, run[0], 3., color);
            } else if let Some(marker) = marker {
                for &point in run.iter().skip(skip).step_by(stride) {
                    write_chart_marker(&mut svg, marker, point, diameter / 2., color);
                }
            }
            point_index += run.len();
            run.clear();
        }
    }
    if clip_traces {
        svg.push_str("</svg>");
    }
    svg.push_str(&legend);
    svg.push_str("</svg>");
    svg
}

fn height_color_hex(t: f32) -> String {
    let t = t.clamp(0.0, 1.0);
    const STOPS: [(f32, [f32; 3]); 4] = [
        (0.00, [16.0, 78.0, 112.0]),
        (0.38, [18.0, 146.0, 134.0]),
        (0.72, [227.0, 168.0, 56.0]),
        (1.00, [186.0, 58.0, 44.0]),
    ];
    for pair in STOPS.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        if t <= t1 {
            let f = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
            let r = (c0[0] + (c1[0] - c0[0]) * f) as u8;
            let g = (c0[1] + (c1[1] - c0[1]) * f) as u8;
            let b = (c0[2] + (c1[2] - c0[2]) * f) as u8;
            return format!("#{r:02x}{g:02x}{b:02x}");
        }
    }
    "#ba3a2c".into()
}

fn render_plot3d_svg(plot: &Plot3dReport<'_>) -> String {
    use crate::editing::Plot3dMode;
    let title = plot.spec.title();
    let Ok(grid) = plot.grid else {
        let err = plot.grid.as_ref().unwrap_err();
        return format!(
            "<div class=\"chart-err\">3D-график ({}): {}</div>",
            escape_html(&title),
            escape_html(err)
        );
    };
    let w = 640.0f32;
    let h = 320.0f32;
    let z_span = (grid.z_max - grid.z_min).max(1e-12);
    let norm_z = |z: f64| ((z - grid.z_min) / z_span) as f32;

    let mut svg = String::with_capacity(8192);
    let _ = write!(
        svg,
        "<svg class=\"chart-svg\" viewBox=\"0 0 {w} {h}\" xmlns=\"http://www.w3.org/2000/svg\">\
         <rect x=\"0.5\" y=\"0.5\" width=\"{}\" height=\"{}\" rx=\"6\" fill=\"#ffffff\" stroke=\"#dae4e8\"/>\
         <text x=\"12\" y=\"19\" font-size=\"12\" fill=\"#1a2a36\">{}</text>",
        w - 1.0,
        h - 1.0,
        escape_html(&title)
    );

    let rows = grid.rows;
    let cols = grid.cols;
    match plot.spec.mode {
        Plot3dMode::Surface => {
            let yaw = plot.spec.yaw_deg.to_radians();
            let pitch = plot.spec.pitch_deg.to_radians();
            let (sy, cy) = yaw.sin_cos();
            let (sp, cp) = pitch.sin_cos();
            let cx = w * 0.5;
            let cy_pos = h * 0.52;
            let scale = h * 0.34;
            let project = |x: f32, y: f32, z: f32| -> ((f32, f32), f32) {
                let rx = x * cy - y * sy;
                let ry = x * sy + y * cy;
                let py = ry * sp + z * cp;
                let depth = ry * cp - z * sp;
                ((cx + rx * scale, cy_pos - py * scale), depth)
            };
            let mut projected = vec![None; rows * cols];
            for r in 0..rows {
                let ny = -1.0 + 2.0 * (r as f32 / (rows - 1) as f32);
                for c in 0..cols {
                    let nx = -1.0 + 2.0 * (c as f32 / (cols - 1) as f32);
                    if let Some(z) = grid.values[r * cols + c] {
                        let tz = norm_z(z);
                        let nz = -0.7 + 1.4 * tz;
                        let (pt, depth) = project(nx, ny, nz);
                        projected[r * cols + c] = Some((pt, depth, tz));
                    }
                }
            }
            let mut quads: Vec<(f32, [(f32, f32); 4], f32)> = Vec::new();
            for r in 0..rows - 1 {
                for c in 0..cols - 1 {
                    let (
                        Some((p00, d00, t00)),
                        Some((p10, d10, t10)),
                        Some((p11, d11, t11)),
                        Some((p01, d01, t01)),
                    ) = (
                        projected[r * cols + c],
                        projected[r * cols + c + 1],
                        projected[(r + 1) * cols + c + 1],
                        projected[(r + 1) * cols + c],
                    )
                    else {
                        continue;
                    };
                    quads.push((
                        0.25 * (d00 + d10 + d11 + d01),
                        [p00, p10, p11, p01],
                        0.25 * (t00 + t10 + t11 + t01),
                    ));
                }
            }
            quads.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (_, pts, tz) in quads {
                let fill = height_color_hex(tz);
                let _ = write!(
                    svg,
                    "<polygon points=\"{:.1},{:.1} {:.1},{:.1} {:.1},{:.1} {:.1},{:.1}\" fill=\"{fill}\" stroke=\"#1a2a36\" stroke-opacity=\"0.35\" stroke-width=\"0.6\"/>",
                    pts[0].0, pts[0].1, pts[1].0, pts[1].1, pts[2].0, pts[2].1, pts[3].0, pts[3].1
                );
            }
        }
        Plot3dMode::Contour => {
            let left = 44.0f32;
            let top = 30.0f32;
            let pw = w - 84.0;
            let ph = h - 58.0;
            let cw = pw / (cols - 1) as f32;
            let ch = ph / (rows - 1) as f32;
            for r in 0..rows - 1 {
                let y_bot = top + ph - r as f32 * ch;
                let y_top = y_bot - ch;
                for c in 0..cols - 1 {
                    let (Some(z00), Some(z10), Some(z11), Some(z01)) = (
                        grid.values[r * cols + c],
                        grid.values[r * cols + c + 1],
                        grid.values[(r + 1) * cols + c + 1],
                        grid.values[(r + 1) * cols + c],
                    ) else {
                        continue;
                    };
                    let fill = height_color_hex(norm_z(0.25 * (z00 + z10 + z11 + z01)));
                    let x_left = left + c as f32 * cw;
                    let _ = write!(
                        svg,
                        "<rect x=\"{x_left:.1}\" y=\"{y_top:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"{fill}\"/>",
                        cw + 0.5,
                        ch + 0.5
                    );
                }
            }
            let _ = write!(
                svg,
                "<rect x=\"{left:.1}\" y=\"{top:.1}\" width=\"{pw:.1}\" height=\"{ph:.1}\" fill=\"none\" stroke=\"#4f6571\"/>"
            );
        }
    }
    let _ = write!(
        svg,
        "<text x=\"12\" y=\"{:.1}\" font-size=\"10.5\" fill=\"#4f6571\">z ∈ [{}; {}]</text></svg>",
        h - 8.0,
        escape_html(&tick_str(grid.z_min)),
        escape_html(&tick_str(grid.z_max))
    );
    svg
}

pub fn render_html_report(
    title: &str,
    sheet: &Sheet,
    charts: &HashMap<usize, ChartReport<'_>>,
    settings: &PageSettings,
    precision: Option<usize>,
) -> String {
    let empty_images = HashMap::new();
    render_html_report_with_images(title, sheet, charts, &empty_images, settings, precision)
}

pub fn render_html_report_with_images(
    title: &str,
    sheet: &Sheet,
    charts: &HashMap<usize, ChartReport<'_>>,
    images: &HashMap<usize, crate::editing::ImageSpec>,
    settings: &PageSettings,
    precision: Option<usize>,
) -> String {
    let empty_3d = HashMap::new();
    render_html_report_full(title, sheet, charts, &empty_3d, images, settings, precision)
}

pub fn render_html_report_full(
    title: &str,
    sheet: &Sheet,
    charts: &HashMap<usize, ChartReport<'_>>,
    plots3d: &HashMap<usize, Plot3dReport<'_>>,
    images: &HashMap<usize, crate::editing::ImageSpec>,
    settings: &PageSettings,
    precision: Option<usize>,
) -> String {
    render_html_report_range(
        title, sheet, charts, plots3d, images, settings, precision, None,
    )
}

pub fn render_html_report_range(
    title: &str,
    sheet: &Sheet,
    charts: &HashMap<usize, ChartReport<'_>>,
    plots3d: &HashMap<usize, Plot3dReport<'_>>,
    images: &HashMap<usize, crate::editing::ImageSpec>,
    settings: &PageSettings,
    precision: Option<usize>,
    range: Option<std::ops::RangeInclusive<usize>>,
) -> String {
    let pages = compute_pages(sheet, settings.pagination_height());
    let total_pages = pages.len();
    let pages: Vec<_> = pages
        .iter()
        .filter(|page| {
            range
                .as_ref()
                .is_none_or(|range| range.contains(&page.number))
        })
        .collect();
    let report_pages = pages.len();
    let paper = settings.paper.unwrap_or_default();
    let size = paper.size.name();
    let orientation = if paper.landscape {
        "landscape"
    } else {
        "portrait"
    };
    let margins = format!(
        "{}mm {}mm {}mm {}mm",
        paper.top, paper.right, paper.bottom, paper.left
    );
    let (paper_width, paper_height) = paper.dimensions_mm();
    let print_width = paper_width - paper.left - paper.right;
    // Leave room for Chromium's rounding of the selected paper size.
    let print_height = paper_height - paper.top - paper.bottom - 0.6;
    let anchors = report_anchors(
        sheet,
        pages
            .iter()
            .flat_map(|page| page.region_indices.iter().copied()),
    );
    let mut html = String::with_capacity(8192);
    let _ = write!(
        html,
        r#"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<title>{title}</title>
<style>
@page {{ size: {size} {orientation}; margin: {margins}; }}
:root {{ --report-width: {print_width}mm; --report-height: {print_height}mm; font-family: "Segoe UI", system-ui, -apple-system, sans-serif; color: #1a2a36; background: #eaf0f2; }}
body {{ margin: 0; padding: 18px; }}
.toolbar {{ max-width: {paper_width}mm; margin: 0 auto 14px; display: flex; justify-content: space-between; align-items: center; background: #fff; padding: 10px 16px; border: 1px solid #dae4e8; border-radius: 8px; }}
.toolbar button {{ background: #006861; color: #fff; border: none; border-radius: 5px; padding: 7px 14px; font-size: 13px; cursor: pointer; }}
.page {{ width: {paper_width}mm; min-height: {paper_height}mm; margin: 0 auto 20px; background: #fff; border: 1px solid #dae4e8; border-radius: 6px; padding: {margins}; box-sizing: border-box; display: flex; flex-direction: column; justify-content: space-between; page-break-after: always; break-after: page; }}
.page:last-child {{ page-break-after: auto; break-after: auto; }}
.hdr, .ftr {{ font-size: 11px; color: #4f6571; display: flex; justify-content: space-between; border-color: #dae4e8; }}
.hdr {{ border-bottom: 1px solid #dae4e8; padding-bottom: 6px; margin-bottom: 14px; }}
.ftr {{ border-top: 1px solid #dae4e8; padding-top: 6px; margin-top: 14px; }}
.content {{ flex: 1; }}
.report-content {{ display: flow-root; overflow-wrap: anywhere; }}
.print-measure {{ position: fixed; visibility: hidden; inset: 0 auto auto 0; width: var(--report-width); height: var(--report-height); }}
h1 {{ font-size: 21px; margin: 8px 0 10px; color: #1a2a36; }}
h2 {{ font-size: 16px; margin: 8px 0 8px; color: #1a2a36; }}
p.txt {{ font-size: 13px; line-height: 1.45; margin: 6px 0; color: #364d59; white-space: pre-wrap; }}
.formula {{ font-family: "Cambria Math", "Segoe UI", serif; font-size: 14.5px; margin: 7px 0; padding: 4px 8px; background: #f8fbfb; border-left: 3px solid #006861; border-radius: 3px; }}
.formula .res {{ color: #006861; font-weight: 600; }}
.formula .err {{ color: #a12921; }}
.chart-wrap {{ margin: 12px 0; }}
.chart-svg {{ width: 100%; max-width: 660px; height: auto; display: block; }}
.chart-err {{ padding: 10px; border: 1px solid #e7b8b4; background: #fdeeed; color: #a12921; border-radius: 5px; font-size: 12px; }}
@media print {{
  body {{ background: #fff; padding: 0; }}
  .no-print {{ display: none !important; }}
  .page {{ width: var(--report-width); height: var(--report-height); min-height: 0; margin: 0; border: none; border-radius: 0; padding: 0; overflow: hidden; break-inside: avoid; }}
  .hdr, .ftr {{ flex: none; }}
  .content {{ min-height: 0; }}
  .report-content {{ width: var(--report-width); zoom: var(--print-zoom, 1); }}
}}
</style>
</head>
<body>
<div class="toolbar no-print">
  <span><strong>{title}</strong> · страниц: {report_pages}</span>
  <button onclick="window.print()">Печать / Сохранить в PDF</button>
</div>
"#,
        title = escape_html(title)
    );

    for page in pages {
        let labels = page_labels(settings, title, page.number, total_pages);
        let _ = write!(
            html,
            "<section class=\"page\" data-page=\"{}\">",
            page.number
        );
        let _ = write!(
            html,
            "<header class=\"hdr\"><span>{}</span><span></span></header><div class=\"content\"><div class=\"report-content\">",
            escape_html(&labels.header)
        );
        for &idx in &page.region_indices {
            let region = &sheet.regions[idx];
            let properties = &region.visual.properties;
            let _ = write!(html, "<span id=\"region-{idx}\"></span>");
            let close_region =
                if properties.background.is_some() || properties.border || properties.highlight {
                    html.push_str(
                        r#"<div style="display:flow-root;padding:3px;print-color-adjust:exact;"#,
                    );
                    if let Some(color) = properties.background {
                        let _ = write!(
                            html,
                            "background-color:{};",
                            crate::presentation::region_color_hex(color)
                        );
                    }
                    if properties.border {
                        html.push_str("border:1px solid #162234;");
                    }
                    if properties.highlight {
                        html.push_str("outline:2px solid #ce9b21;");
                    }
                    html.push_str("\">");
                    "</div>"
                } else {
                    ""
                };
            if let Some(target) = anchors.get(properties.link.as_str()).copied().flatten() {
                let _ = write!(
                    html,
                    "<a href=\"#region-{target}\">Перейти к региону #{}</a>",
                    escape_html(&properties.link)
                );
            }
            if region.visual.plot_calculation_disabled
                && (charts.contains_key(&idx) || plots3d.contains_key(&idx))
            {
                html.push_str("<div class=\"chart-wrap\">Вычисление графика отключено</div>");
                html.push_str(close_region);
                continue;
            }
            if let Some(chart) = charts.get(&idx) {
                let _ = write!(
                    html,
                    "<div class=\"chart-wrap\">{}</div>",
                    render_chart_svg(chart)
                );
                html.push_str(close_region);
                continue;
            }
            if let Some(plot3d) = plots3d.get(&idx) {
                let _ = write!(
                    html,
                    "<div class=\"chart-wrap\">{}</div>",
                    render_plot3d_svg(plot3d)
                );
                html.push_str(close_region);
                continue;
            }
            if let Some(img) = images.get(&idx) {
                let (width, _) = crate::raster::fit_image_size(
                    (img.width, img.height),
                    (region.visual.width, region.visual.height),
                );
                let _ = write!(
                    html,
                    "<div class=\"chart-wrap\"><img src=\"data:{};base64,{}\" alt=\"{}\" style=\"width:{width:.2}px;max-width:100%;height:auto;border:1px solid #dae4e8;border-radius:5px;\"/></div>",
                    escape_html(&img.mime),
                    img.data_base64,
                    escape_html(&img.name)
                );
                html.push_str(close_region);
                continue;
            }
            if let Some(text) = &region.text {
                if region.visual.graphical {
                    let _ = write!(html, "<div class=\"chart-err\">{}</div>", escape_html(text));
                } else if let Some(rich) = sheet.rendered_rich_text(idx, precision) {
                    use crate::rich_text::ParagraphList;
                    let mut current_list = None;
                    for paragraph in rich.paragraphs() {
                        let list = match paragraph.format.list {
                            ParagraphList::None => None,
                            ParagraphList::Bulleted => Some("ul"),
                            ParagraphList::Numbered => Some("ol"),
                        };
                        if current_list != list {
                            if let Some(tag) = current_list {
                                let _ = write!(html, "</{tag}>");
                            }
                            if let Some(tag) = list {
                                let _ = write!(html, r#"<{tag} style="padding-inline-start:2em">"#);
                            }
                            current_list = list;
                        }
                        if list.is_some() {
                            html.push_str("<li>");
                        }
                        let tag = match paragraph.format.style.heading_level() {
                            1 => "h1",
                            2 => "h2",
                            _ => "p",
                        };
                        let _ = write!(
                            html,
                            r#"<{tag} class="txt" style="white-space:pre-wrap;tab-size:4;text-align:{}">"#,
                            paragraph.format.alignment.name()
                        );
                        if paragraph.text.is_empty() {
                            html.push_str("<br>");
                        }
                        let mut active_link = None;
                        for run in paragraph.runs {
                            let format = run.format;
                            let font = format.font.name();
                            let fallback = format.font.generic_family();
                            let size = format.size;
                            let weight = if format.bold { "bold" } else { "normal" };
                            let slant = if format.italic { "italic" } else { "normal" };
                            let underline = if format.underline {
                                "underline"
                            } else {
                                "none"
                            };
                            let tag = match format.script {
                                crate::editing::TextScript::Baseline => "span",
                                crate::editing::TextScript::Superscript => "sup",
                                crate::editing::TextScript::Subscript => "sub",
                            };
                            let size = if tag == "span" {
                                size.to_string()
                            } else {
                                format!("{:.2}", f64::from(size) * 0.72)
                            };
                            if active_link != run.link {
                                if active_link.is_some() {
                                    html.push_str("</a>");
                                }
                                if let Some(link) = run.link {
                                    let _ = write!(
                                        html,
                                        r#"<a href="{}" rel="noreferrer">"#,
                                        escape_html(link.as_str())
                                    );
                                }
                                active_link = run.link;
                            }
                            let _ = write!(
                                html,
                                r#"<{tag} style="font-family:'{font}',{fallback};font-size:{size}pt;font-weight:{weight};font-style:{slant};text-decoration:{underline}">{}</{tag}>"#,
                                escape_html(run.text)
                            );
                        }
                        if active_link.is_some() {
                            html.push_str("</a>");
                        }
                        let _ = write!(html, "</{tag}>");
                        if list.is_some() {
                            html.push_str("</li>");
                        }
                    }
                    if let Some(tag) = current_list {
                        let _ = write!(html, "</{tag}>");
                    }
                } else if let Some(format) = region.visual.text_format {
                    let (tag, class) = match region.visual.heading {
                        1 => ("h1", ""),
                        2 => ("h2", ""),
                        _ => ("p", "txt"),
                    };
                    let font = format.font.name();
                    let fallback = format.font.generic_family();
                    let size = format.size;
                    let weight = if format.bold { "bold" } else { "normal" };
                    let slant = if format.italic { "italic" } else { "normal" };
                    let underline = if format.underline {
                        "underline"
                    } else {
                        "none"
                    };
                    let alignment = format.alignment.name();
                    let _ = write!(
                        html,
                        "<{tag} class=\"{class}\" style=\"font-family:'{font}',{fallback};font-size:{size}pt;font-weight:{weight};font-style:{slant};text-decoration:{underline};text-align:{alignment};white-space:pre-wrap;tab-size:4\">{}</{tag}>",
                        escape_html(text)
                    );
                } else {
                    match region.visual.heading {
                        1 => {
                            let _ = write!(html, "<h1>{}</h1>", escape_html(text));
                        }
                        2 => {
                            let _ = write!(html, "<h2>{}</h2>", escape_html(text));
                        }
                        _ => {
                            let _ = write!(html, "<p class=\"txt\">{}</p>", escape_html(text));
                        }
                    }
                }
                html.push_str(close_region);
                continue;
            }
            let formula = escape_html(if region.visual.formula.is_empty() {
                &region.label
            } else {
                &region.visual.formula
            });
            if let Some((rows, cols, cells)) = sheet.output_table_preview(idx, precision, 64, 32) {
                let _ = write!(html, "<div class=\"formula\">{formula}</div><table class=\"matrix-result\" style=\"border-collapse:collapse;max-width:100%\">");
                for row in &cells {
                    html.push_str("<tr>");
                    for cell in row {
                        let _ = write!(html, "<td style=\"border:1px solid #acb7bd;padding:2px 6px;text-align:right;white-space:pre-wrap\">{}</td>", escape_html(cell));
                    }
                    html.push_str("</tr>");
                }
                html.push_str("</table>");
                if rows > 64 || cols > 32 {
                    let _ = write!(
                        html,
                        "<div>Показано {}×{} из {rows}×{cols}</div>",
                        rows.min(64),
                        cols.min(32)
                    );
                }
                html.push_str(close_region);
                continue;
            }
            match sheet.display_with_precision(idx, precision) {
                Err(_) if region.calculation_disabled() => {
                    let _ = write!(
                        html,
                        "<div class=\"formula\">{formula} · вычисление отключено</div>"
                    );
                }
                Ok(_) if region.visual.function => {
                    let _ = write!(html, "<div class=\"formula\">{formula}</div>");
                }
                Ok(val) if region.visual.formula.ends_with('→') => {
                    let _ = write!(
                        html,
                        "<div class=\"formula\">{formula} <span class=\"res\">{}</span></div>",
                        escape_html(&val)
                    );
                }
                Ok(val) => {
                    let _ = write!(
                        html,
                        "<div class=\"formula\">{formula} <span class=\"res\">= {}</span></div>",
                        escape_html(&val)
                    );
                }
                Err(err) => {
                    let _ = write!(
                        html,
                        "<div class=\"formula\">{formula} <span class=\"err\">· {}</span></div>",
                        escape_html(&err)
                    );
                }
            }
            html.push_str(close_region);
        }
        let _ = write!(
            html,
            "</div></div><footer class=\"ftr\"><span>{}</span><span>{}</span></footer></section>\n",
            escape_html(&labels.footer),
            escape_html(&labels.number)
        );
    }

    // Measure using the printed width even when beforeprint runs in screen media.
    html.push_str(
        r#"<script>
function fitPrintedPages() {
  const ruler = document.createElement('div');
  ruler.className = 'print-measure';
  document.body.append(ruler);
  const {width, height} = ruler.getBoundingClientRect();
  for (const page of document.querySelectorAll('.page')) {
    const content = page.querySelector('.report-content');
    const headerAndFooter = [page.querySelector('.hdr'), page.querySelector('.ftr')];
    content.style.width = width + 'px';
    content.style.zoom = '1';
    let available = height;
    for (const item of headerAndFooter) {
      const style = getComputedStyle(item);
      available -= item.getBoundingClientRect().height + parseFloat(style.marginTop) + parseFloat(style.marginBottom);
    }
    const scale = Math.min(1, (available - 1) / Math.max(1, content.scrollHeight), width / Math.max(1, content.scrollWidth));
    content.style.removeProperty('width');
    content.style.removeProperty('zoom');
    content.style.setProperty('--print-zoom', Math.max(0.001, scale));
  }
  ruler.remove();
}
window.addEventListener('load', fitPrintedPages);
window.addEventListener('beforeprint', fitPrintedPages);
</script>
</body>
</html>
"#,
    );
    html
}

pub fn write_html_report(path: &Path, html: &str) -> Calc<()> {
    write_report(path, html)
}

pub fn write_report(path: &Path, contents: &str) -> Calc<()> {
    std::fs::write(path, contents.as_bytes())
        .map_err(|error| format!("{}: {error}", path.display()))
}

const BROWSERS: &[&str] = &[
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    "chrome",
    "msedge",
    "chromium",
];

fn browser_job_directory() -> Calc<PathBuf> {
    static NEXT_JOB: AtomicU64 = AtomicU64::new(0);
    let job = NEXT_JOB.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("list-rs-report-{}-{job}", std::process::id()));
    std::fs::create_dir(&dir)
        .map_err(|error| format!("Не удалось создать папку отчёта: {error}"))?;
    Ok(dir)
}

pub fn export_pdf_via_browser(html_content: &str, pdf_path: &Path) -> Calc<()> {
    let dir = browser_job_directory()?;
    let result = print_pdf(html_content, pdf_path, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn report_file_url(html: &Path) -> String {
    let mut file_url = String::from(if cfg!(windows) { "file:///" } else { "file://" });
    for byte in html.to_string_lossy().replace('\\', "/").bytes() {
        if byte.is_ascii_alphanumeric() || b"/:-._~".contains(&byte) {
            file_url.push(char::from(byte));
        } else {
            let _ = write!(file_url, "%{byte:02X}");
        }
    }
    file_url
}

fn report_browser(executable: &str, profile: &Path) -> Command {
    let mut command = Command::new(executable);
    command
        .args([
            "--disable-background-networking",
            "--disable-background-mode",
            "--disable-extensions",
            "--no-first-run",
            "--no-default-browser-check",
        ])
        .arg(format!("--user-data-dir={}", profile.display()))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

#[cfg(feature = "desktop")]
fn print_on_load(html: &str) -> Calc<String> {
    let (body, end) = html.rsplit_once("</body>").ok_or("неверный HTML отчёта")?;
    Ok(format!(
        "{body}<script>window.addEventListener('load', () => window.print(), {{once: true}});</script>\n</body>{end}"
    ))
}

#[cfg(feature = "desktop")]
pub fn open_print_dialog(html_content: &str) -> Calc<()> {
    let html_content = print_on_load(html_content)?;
    let dir = browser_job_directory()?;
    let html = dir.join("report.html");
    if let Err(error) = write_html_report(&html, &html_content) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(error);
    }
    let url = report_file_url(&html);
    for (index, executable) in BROWSERS.iter().enumerate() {
        if let Ok(mut child) = report_browser(executable, &dir.join(format!("browser-{index}")))
            .arg("--new-window")
            .arg(&url)
            .spawn()
        {
            std::thread::spawn(move || {
                let _ = child.wait();
                let _ = std::fs::remove_dir_all(dir);
            });
            return Ok(());
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    Err(
        "Для печати нужен Chrome или Edge. Можно сохранить отчёт в HTML и открыть его в браузере."
            .into(),
    )
}

fn print_pdf(html_content: &str, pdf_path: &Path, dir: &Path) -> Calc<()> {
    let html = dir.join("report.html");
    let output = dir.join("report.pdf");
    write_html_report(&html, html_content)?;
    let file_url = report_file_url(&html);
    let mut browser_started = false;
    let mut timed_out = false;
    let deadline = Instant::now() + Duration::from_secs(45);
    for (index, bin) in BROWSERS.iter().enumerate() {
        if Instant::now() >= deadline {
            break;
        }
        let _ = std::fs::remove_file(&output);
        let mut command = report_browser(bin, &dir.join(format!("browser-{index}")));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let Ok(mut child) = command
            .args(["--headless", "--disable-gpu", "--no-pdf-header-footer"])
            .arg(format!("--print-to-pdf={}", output.display()))
            .arg(&file_url)
            .spawn()
        else {
            continue;
        };
        browser_started = true;
        let attempt_deadline = deadline.min(Instant::now() + Duration::from_secs(25));
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => {
                    if let Ok(bytes) = std::fs::read(&output) {
                        if bytes.starts_with(b"%PDF-") && bytes.trim_ascii_end().ends_with(b"%%EOF")
                        {
                            return std::fs::write(pdf_path, bytes).map_err(|error| {
                                format!("Не удалось сохранить {}: {error}", pdf_path.display())
                            });
                        }
                    }
                    break;
                }
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < attempt_deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break;
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("Не удалось проверить завершение браузера: {error}"));
                }
            }
        }
    }
    if timed_out {
        Err("Браузер не завершил экспорт PDF вовремя. Сохраните HTML-отчёт и распечатайте его из браузера.".into())
    } else if browser_started {
        Err("Браузер не создал PDF. Сохраните HTML-отчёт и распечатайте его из браузера.".into())
    } else {
        Err("Не найден Edge или Chrome для прямой печати в PDF. Используйте «Экспорт отчёта (HTML / Печать)…» и сохраните PDF через окно печати.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editing::{insert_region, ChartSpec, NewRegion, SecondaryAxis, TextStyle};

    #[cfg(feature = "desktop")]
    #[test]
    fn print_launch_prepares_only_the_selected_report_for_the_browser_dialog() {
        let sheet = Sheet::import(crate::BLANK).unwrap();
        let html = render_html_report(
            "Расчёт",
            &sheet,
            &HashMap::new(),
            &PageSettings::default(),
            None,
        );
        assert!(!html.contains("() => window.print()"));
        let printable = print_on_load(&html).unwrap();
        assert_eq!(
            printable
                .matches("window.addEventListener('load', () => window.print()")
                .count(),
            1
        );
        assert!(printable.contains("() => window.print(), {once: true}"));
        assert_eq!(printable.matches("data-page=\"1\"").count(), 1);
        assert!(printable.ends_with("</body>\n</html>\n"));
        assert!(print_on_load("incomplete").is_err());
    }

    #[test]
    fn configured_paper_sets_page_capacity_and_expands_numbered_headers() {
        use crate::editing::{read_page_settings, set_page_settings, PaperLayout, PaperSize};

        let (xml, _) =
            insert_region(crate::BLANK, 25., 35., NewRegion::Text("Первый раздел")).unwrap();
        let (xml, _) = insert_region(&xml, 25., 610., NewRegion::Formula("2^3 =")).unwrap();
        let sheet = Sheet::import(&xml).unwrap();
        let legacy = read_page_settings(&xml).unwrap();
        assert_eq!(compute_pages(&sheet, legacy.pagination_height()).len(), 1);
        let settings = PageSettings {
            paper: Some(PaperLayout {
                size: PaperSize::Letter,
                landscape: true,
                top: 20.,
                right: 15.,
                bottom: 25.,
                left: 22.,
            }),
            header: "{title} · {page}/{pages}".into(),
            footer: "{page} · {unknown}".into(),
            first_page: 7,
            ..legacy
        };
        let xml = set_page_settings(&xml, &settings).unwrap();
        let reopened = read_page_settings(&xml).unwrap();
        assert_eq!(settings, reopened);
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let pages = compute_pages(&sheet, reopened.pagination_height());
        assert_eq!(pages.len(), 2);
        let labels = page_labels(&reopened, "Расчёт <А>", pages[1].number, pages.len());
        assert_eq!(labels.header, "Расчёт <А> · 8/2");
        assert_eq!(labels.footer, "8 · {unknown}");
        assert_eq!(labels.number, "Стр. 8");
        let html = render_html_report("Расчёт <А>", &sheet, &HashMap::new(), &reopened, None);
        assert!(html.contains("@page { size: Letter landscape; margin: 20mm 15mm 25mm 22mm; }"));
        assert!(html.contains("Расчёт &lt;А&gt; · 7/2"));
        assert!(html.contains("Расчёт &lt;А&gt; · 8/2"));
        assert!(html.contains("Стр. 8"));
        assert_eq!(html.matches("class=\"page\"").count(), 2);
        let range = printed_page_range(reopened.first_page, pages.len(), 8, 8).unwrap();
        let partial = render_html_report_range(
            "Расчёт <А>",
            &sheet,
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            &reopened,
            None,
            Some(range),
        );
        assert!(partial.contains("Расчёт &lt;А&gt; · 8/2"));
        assert!(partial.contains("Стр. 8"));
        assert!(!partial.contains("Первый раздел"));
        assert!(partial.contains("страниц: 1"));
        assert_eq!(partial.matches("class=\"page\"").count(), 1);
        assert!(printed_page_range(reopened.first_page, pages.len(), 8, 7).is_err());
    }

    #[test]
    fn chart_with_secondary_log_axis_projects_traces_in_separate_scales() {
        let curves = Ok(vec![
            (
                "Температура".into(),
                vec![Some([0., 0.]), Some([5., 5.]), Some([10., 10.])],
            ),
            (
                "Нагрузка".into(),
                vec![Some([0., 100.]), Some([5., 1000.]), Some([10., 10000.])],
            ),
        ]);
        let mut options = ChartOptions {
            x_min: Some(0.),
            x_max: Some(10.),
            y_min: Some(0.),
            y_max: Some(10.),
            y2_enabled: true,
            y2: Some(SecondaryAxis {
                min: Some(100.),
                max: Some(10000.),
                logarithmic: true,
                grid: true,
                grid_color: [12, 84, 176],
                show_markers: true,
                marker_values: [Some(10.), Some(1000.)],
                marker_color: [174, 60, 5],
                divisions: 2,
                label: "Нагрузка & момент".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        options.appearance.traces[1].secondary_y = true;
        let render = |options: &ChartOptions, is_polar| {
            render_chart_svg(&ChartReport {
                curves: &curves,
                options,
                is_polar,
                title: "Шкалы",
            })
        };
        let svg = render(&options, false);
        let xml = roxmltree::Document::parse(&svg).unwrap();
        let y2 = xml
            .descendants()
            .find(|n| n.attribute("class") == Some("chart-y2"))
            .unwrap();
        let ticks: Vec<_> = y2.children().filter_map(|n| n.text()).collect();
        assert_eq!(ticks, ["100", "1000", "1.0e4", "Нагрузка & момент"]);
        let markers: Vec<_> = y2
            .children()
            .filter(|n| n.attribute("class") == Some("chart-y2-marker"))
            .collect();
        assert_eq!(markers.len(), 1);
        assert!(markers[0]
            .children()
            .any(|n| n.attribute("stroke") == Some("#ae3c05")));
        assert!(markers[0].children().any(|n| n.text() == Some("1000")));
        assert!(y2
            .children()
            .any(|n| n.attribute("stroke-dasharray").is_some()
                && n.attribute("stroke") == Some("#0c54b0")));
        let lines: Vec<_> = xml
            .descendants()
            .filter(|n| n.has_tag_name("polyline"))
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].attribute("points"), lines[1].attribute("points"));
        assert_eq!(
            lines[1].parent().unwrap().attribute("overflow"),
            Some("hidden")
        );

        assert!(!render(&options, true).contains("chart-y2"));
        options.y2_enabled = false;
        assert!(!render(&options, false).contains("chart-y2"));
    }

    #[test]
    fn chart_auto_markers_keep_phase_across_gaps() {
        let mut points: Vec<_> = (0..121).map(|i| Some([f64::from(i), 1.])).collect();
        points.insert(61, None);
        let curves = Ok(vec![("Ряд".into(), points)]);
        let options = ChartOptions {
            markers: true,
            show_legend: false,
            ..Default::default()
        };
        let svg = render_chart_svg(&ChartReport {
            curves: &curves,
            options: &options,
            is_polar: false,
            title: "",
        });
        let document = roxmltree::Document::parse(&svg).unwrap();
        let segments: Vec<_> = document
            .descendants()
            .filter(|n| n.has_tag_name("polyline"))
            .collect();
        assert_eq!(segments.len(), 2);
        let expected: Vec<_> = segments
            .iter()
            .flat_map(|n| n.attribute("points").unwrap().split_whitespace())
            .step_by(2)
            .map(|xy| xy.split_once(',').unwrap().0)
            .collect();
        let markers: Vec<_> = document
            .descendants()
            .filter(|n| n.has_tag_name("circle"))
            .map(|n| n.attribute("cx").unwrap())
            .collect();
        assert_eq!(markers, expected);
    }

    #[test]
    fn chart_markers_use_per_trace_shape_size_and_phase_across_gaps() {
        let curves = Ok(vec![
            (
                "Измерения".into(),
                vec![
                    Some([0., 1.]),
                    Some([1., 2.]),
                    None,
                    Some([2., 0.]),
                    Some([3., 1.]),
                    Some([4., 2.]),
                ],
            ),
            ("Одиночная точка".into(), vec![Some([2., 1.])]),
        ]);
        let mut options = ChartOptions::default();
        options.markers = true;
        options.appearance.traces[0] = ChartTraceStyle {
            line: ChartLine::Points,
            marker: ChartMarker::Square,
            marker_size: 14,
            marker_every: 3,
            color: Some([17, 22, 30]),
            ..ChartTraceStyle::default()
        };
        options.appearance.traces[1].marker = ChartMarker::None;
        let svg = render_chart_svg(&ChartReport {
            curves: &curves,
            options: &options,
            is_polar: false,
            title: "Измерения",
        });
        let document = roxmltree::Document::parse(&svg).unwrap();
        let squares: Vec<_> = document
            .descendants()
            .filter(|node| node.has_tag_name("rect") && node.attribute("fill") == Some("#11161e"))
            .collect();
        assert_eq!(squares.len(), 3);
        assert_eq!(squares[0].attribute("width"), Some("14.0"));
        assert_eq!(squares[0].attribute("x"), Some("80.4")); // X = 0
        assert_eq!(squares[1].attribute("width"), Some("14.0"));
        assert_eq!(squares[1].attribute("x"), Some("460.8")); // X = 3
        assert_eq!(squares[2].attribute("width"), Some("12.0")); // legend swatch
        assert!(!svg.contains("<polyline"));
        assert!(!svg.contains("<circle"));
    }

    #[test]
    fn multipage_cyrillic_report_matches_preview_pages_and_embeds_svg_chart() {
        let blank = include_str!("../examples/blank.xmcd");
        let (xml, _) = insert_region(
            blank,
            12.,
            20.,
            NewRegion::StyledText("Расчёт балки на изгиб", TextStyle::Heading1),
        )
        .unwrap();
        let (xml, _) = insert_region(&xml, 12., 70., NewRegion::Formula("F := 10 * kN")).unwrap();
        let (xml, _) = insert_region(&xml, 12., 120., NewRegion::PageBreak).unwrap();
        let spec = ChartSpec::Function {
            expression: "sin(x)".into(),
            from: 0.,
            to: 3.14,
        };
        let (xml, _) = insert_region(&xml, 12., 160., NewRegion::Chart(&spec)).unwrap();
        let image = crate::editing::ImageSpec {
            name: "Схема".into(),
            mime: "image/png".into(),
            width: 1,
            height: 1,
            data_base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a9uoAAAAASUVORK5CYII=".into(),
        };
        let (xml, _) = insert_region(&xml, 12., 500., NewRegion::Image(&image)).unwrap();

        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let settings = PageSettings {
            header: "Отчёт по прочности".into(),
            footer: "Лист · 2026".into(),
            show_page_numbers: true,
            page_height: 840.0,
            ..PageSettings::default()
        };
        let pages = compute_pages(&sheet, settings.page_height);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].region_indices.len(), 2);
        assert_eq!(pages[1].region_indices.len(), 2);
        let images = HashMap::from([(pages[1].region_indices[1], image)]);

        let plot_idx = pages[1].region_indices[0];
        let curves = sheet.chart_curves(plot_idx, &spec);
        let mut opts = ChartOptions {
            x_min: Some(-1000.),
            x_max: Some(1000.),
            ..ChartOptions::default()
        };
        opts.appearance.exponential_threshold = Some(3);
        let mut charts = HashMap::new();
        charts.insert(
            plot_idx,
            ChartReport {
                curves: &curves,
                options: &opts,
                is_polar: false,
                title: "sin(x)",
            },
        );
        let html =
            render_html_report_with_images("Балка", &sheet, &charts, &images, &settings, Some(4));
        assert!(html.contains("Расчёт балки на изгиб"));
        assert!(html.contains("Отчёт по прочности"));
        assert!(html.contains("Стр. 1 из 2"));
        assert!(html.contains("Стр. 2 из 2"));
        assert!(html.contains("<svg class=\"chart-svg\""));
        assert!(html.contains("<polyline"));
        assert!(html.contains(">-1e3</text>"));
        assert!(html.contains(">1e3</text>"));
        assert!(html.contains("alt=\"Схема\""));
        let rtf = render_rtf_report("Балка", &sheet, &images, &settings, Some(4), None);
        assert!(rtf.is_ascii());
        assert!(rtf.contains(r"\rtf1"));
        assert!(rtf.contains(r"\b "));
        assert!(rtf.contains(r"\u1056?"));
        assert!(rtf.contains(r"\pngblip"));
        assert!(rtf.contains(" kN"));
        assert_eq!(rtf.matches("\\page\n").count(), 1);
        let partial = render_rtf_report("Балка", &sheet, &images, &settings, None, Some(2..=2));
        assert!(partial.contains(r"\pngblip"));
        assert!(!partial.contains(" kN"));
        assert!(!partial.contains("\\page\n"));
    }

    #[test]
    fn report_embeds_3d_surface_svg_and_formats_symbolic_without_equals() {
        let blank = include_str!("../examples/blank.xmcd");
        let (xml, _) =
            insert_region(blank, 12., 20., NewRegion::Formula("2 * x + 3 * x ->")).unwrap();
        let spec3d = crate::editing::Plot3dSpec::default_surface();
        let (xml, _) = insert_region(&xml, 12., 70., NewRegion::Plot3d(&spec3d)).unwrap();
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let grid = sheet.surface_grid(1, &spec3d);
        let mut plots3d = HashMap::new();
        plots3d.insert(
            1,
            Plot3dReport {
                grid: &grid,
                spec: &spec3d,
            },
        );
        let html = render_html_report_full(
            "Тест 3D",
            &sheet,
            &HashMap::new(),
            &plots3d,
            &HashMap::new(),
            &PageSettings::default(),
            None,
        );
        assert!(html.contains("<polygon"));
        assert!(!html.contains("→ <span class=\"res\">= "));
        assert!(html.contains("5·x"));
    }
}
#[test]
fn chart_steps_keep_gaps_and_stems_start_on_their_own_axis() {
    use crate::editing::{ChartSpec, SecondaryAxis};
    let mut options = ChartOptions {
        show_legend: false,
        y2_enabled: true,
        y2: Some(SecondaryAxis {
            logarithmic: true,
            min: Some(10.),
            ..Default::default()
        }),
        ..Default::default()
    };
    options.appearance.traces[0].line = ChartLine::Steps;
    options.appearance.traces[1].line = ChartLine::Stems;
    options.appearance.traces[0].marker = ChartMarker::Circle;
    options.appearance.traces[1].marker = ChartMarker::CircleOutline;
    options.appearance.traces[0].color = Some([255, 0, 0]);
    options.appearance.traces[1].color = Some([0, 0, 255]);
    let spec = ChartSpec::Vectors {
        x: "x".into(),
        y: "a; b".into(),
    };
    options.appearance.traces[1].secondary_y = true;
    let (xml, id) = crate::editing::insert_region(
        include_str!("../examples/blank.xmcd"),
        12.,
        20.,
        crate::editing::NewRegion::ChartConfigured(&spec, &options),
    )
    .unwrap();
    assert_eq!(crate::editing::chart_options(&xml).unwrap()[&id], options);
    let curves = Ok(vec![
        (
            "a".into(),
            vec![
                Some([0., 1.]),
                Some([1., 2.]),
                None,
                Some([2., 4.]),
                Some([3., 2.]),
            ],
        ),
        ("b".into(), vec![Some([1., 30.]), None, Some([2., 100.])]),
    ]);
    let svg = render_chart_svg(&ChartReport {
        curves: &curves,
        options: &options,
        is_polar: false,
        title: "",
    });
    let xml = roxmltree::Document::parse(&svg).unwrap();
    let steps: Vec<_> = xml
        .descendants()
        .filter(|n| n.has_tag_name("polyline") && n.attribute("stroke") == Some("#ff0000"))
        .collect();
    assert_eq!(steps.len(), 2);
    for step in steps {
        let coords: Vec<_> = step
            .attribute("points")
            .unwrap()
            .split_whitespace()
            .map(|p| p.split_once(',').unwrap())
            .collect();
        assert_eq!(coords.len(), 3);
        assert_eq!(coords[0].1, coords[1].1);
        assert_eq!(coords[1].0, coords[2].0);
    }
    let stems: Vec<_> = xml
        .descendants()
        .filter(|n| n.has_tag_name("line") && n.attribute("stroke") == Some("#0000ff"))
        .collect();
    assert_eq!(stems.len(), 2);
    assert!(stems
        .iter()
        .all(|n| n.attribute("x1") == n.attribute("x2") && n.attribute("y1") == Some("268.0")));
    let circles: Vec<_> = xml
        .descendants()
        .filter(|n| n.has_tag_name("circle"))
        .collect();
    assert_eq!(
        circles
            .iter()
            .filter(|n| n.attribute("fill") == Some("#ff0000"))
            .count(),
        4
    );
    assert_eq!(
        circles
            .iter()
            .filter(
                |n| n.attribute("fill") == Some("none") && n.attribute("stroke") == Some("#0000ff")
            )
            .count(),
        2
    );
}

#[test]
fn chart_error_bars_use_original_indices_and_clip_nonpositive_log_end() {
    use crate::editing::SecondaryAxis;
    let mut options = ChartOptions {
        show_legend: false,
        y2_enabled: true,
        y2: Some(SecondaryAxis {
            logarithmic: true,
            min: Some(1.),
            max: Some(100.),
            ..Default::default()
        }),
        ..Default::default()
    };
    options.appearance.traces[0].secondary_y = true;
    options.error_margins[0] = vec![3., 40., 1., 0.];
    let curves = Ok(vec![(
        "a".into(),
        vec![Some([0., 2.]), None, Some([2., 10.]), Some([3., 20.])],
    )]);
    let svg = render_chart_svg(&ChartReport {
        curves: &curves,
        options: &options,
        is_polar: false,
        title: "",
    });
    let xml = roxmltree::Document::parse(&svg).unwrap();
    let paths: Vec<_> = xml
        .descendants()
        .filter(|node| node.attribute("class") == Some("chart-error-bar"))
        .map(|node| node.attribute("d").unwrap())
        .collect();
    assert_eq!(paths.len(), 2);
    assert!(paths[0].contains("V268.0"));
    assert_eq!(paths[0].matches(" h6").count(), 1);
    assert_eq!(paths[1].matches(" h6").count(), 2);
}

#[test]
fn chart_columns_survive_xmcd_and_use_zero_or_logarithmic_axis_floor() {
    use crate::editing::{ChartSpec, SecondaryAxis};
    for (logarithmic, min, max, values) in [
        (false, -4., 4., [-2., 2.]),
        (true, 10., 1000., [100., 1000.]),
    ] {
        let mut options = ChartOptions {
            show_legend: false,
            y2_enabled: true,
            y2: Some(SecondaryAxis {
                logarithmic,
                min: Some(min),
                max: Some(max),
                ..Default::default()
            }),
            ..Default::default()
        };
        options.appearance.traces[0].line = ChartLine::Columns;
        options.appearance.traces[0].color = Some([255, 0, 0]);
        options.appearance.traces[0].secondary_y = true;
        let (xml, id) = crate::editing::insert_region(
            include_str!("../examples/blank.xmcd"),
            12.,
            20.,
            crate::editing::NewRegion::ChartConfigured(
                &ChartSpec::Vectors {
                    x: "x".into(),
                    y: "a".into(),
                },
                &options,
            ),
        )
        .unwrap();
        let saved = crate::editing::chart_options(&xml).unwrap();
        assert_eq!(saved[&id], options);
        let curves = Ok(vec![(
            "a".into(),
            vec![Some([2., values[0]]), None, Some([1., values[1]])],
        )]);
        let svg = render_chart_svg(&ChartReport {
            curves: &curves,
            options: &saved[&id],
            is_polar: false,
            title: "",
        });
        let svg = roxmltree::Document::parse(&svg).unwrap();
        let columns: Vec<_> = svg
            .descendants()
            .filter(|n| n.has_tag_name("rect") && n.attribute("fill") == Some("#ff0000"))
            .collect();
        assert_eq!(columns.len(), 2);
        let attr =
            |i: usize, name: &str| columns[i].attribute(name).unwrap().parse::<f64>().unwrap();
        assert!(attr(0, "x") > attr(1, "x"));
        assert_eq!(attr(0, "width"), attr(1, "width"));
        let bottom = |i| attr(i, "y") + attr(i, "height");
        if logarithmic {
            assert!((bottom(0) - 268.).abs() < 0.2 && (bottom(1) - 268.).abs() < 0.2);
        } else {
            assert!((attr(0, "y") - bottom(1)).abs() < 0.2);
        }
    }
}
