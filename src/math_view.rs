use eframe::egui::{
    self, vec2, Color32, Event, FontId, Key, Painter, PointerButton, Pos2, Rect, Response, Shape,
    Stroke, StrokeKind,
};
use list_rs::math_editor::{
    parse_source_to_slot, BigOpKind, Cursor, MathEditor, MathItem, MathSlot, MatrixEdit,
    ProgramCommand, SlotPart, SubscriptKind, MAX_EDITABLE_MATRIX_CELLS,
};

#[derive(Clone, Copy)]
pub struct Style {
    pub font_size: f32,
    pub ink: Color32,
    pub accent: Color32,
    pub muted: Color32,
    pub index_color: Color32,
    pub placeholder_bg: Color32,
    pub partial_derivative: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}

impl Metrics {
    pub fn height(self) -> f32 {
        self.ascent + self.descent
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteTab {
    Operators,
    Plots,
    Matrix,
    Evaluation,
    Calculus,
    Symbolic,
    Program,
    Greek,
    Logic,
}

#[derive(Clone, Copy, Debug)]
pub enum PaletteAction {
    Fraction,
    Power,
    LiteralSub,
    IndexSub,
    Sqrt,
    Abs,
    BigOp(BigOpKind),
    Derivative,
    Program(usize),
    ProgramCommand(ProgramCommand),
    AddProgramLine,
    Matrix(usize, usize),
    Call(&'static str),
    Raw(&'static str),
    Unit(&'static str),
}

impl PaletteAction {
    pub fn apply(&self, editor: &mut MathEditor) -> bool {
        editor.edit(|editor| match *self {
            Self::Fraction => editor.insert_fraction(),
            Self::Power => editor.insert_power(),
            Self::LiteralSub => editor.insert_subscript(SubscriptKind::Literal),
            Self::IndexSub => editor.insert_subscript(SubscriptKind::Index),
            Self::Sqrt => editor.insert_sqrt(),
            Self::Abs => editor.insert_abs(),
            Self::BigOp(k) => editor.insert_big_op(k),
            Self::Derivative => editor.insert_derivative(),
            Self::Program(n) => editor.insert_program(n),
            Self::ProgramCommand(command) => editor.insert_program_command(command),
            Self::AddProgramLine => editor.add_program_line(),
            Self::Matrix(r, c) => editor.insert_matrix(r, c),
            Self::Call(name) => editor.insert_call_template(name),
            Self::Raw(text) => editor.insert_raw(text),
            Self::Unit(symbol) => editor.insert_unit(symbol),
        })
    }
}

struct HitTarget {
    path: Vec<(usize, SlotPart)>,
    offset: usize,
    caret_x: f32,
    rect: Rect,
}

fn sub_font(size: f32, scale: f32) -> f32 {
    (size * scale).max(9.0)
}

fn char_display(c: char) -> char {
    match c {
        '*' => '·',
        '-' => '−',
        _ => c,
    }
}

struct MatrixLayout {
    col_widths: Vec<f32>,
    row_ascents: Vec<f32>,
    row_descents: Vec<f32>,
    total_width: f32,
    total_height: f32,
}

fn measure_matrix(
    painter: &Painter,
    rows: usize,
    cols: usize,
    cells: &[MathSlot],
    font_size: f32,
    interactive: bool,
) -> MatrixLayout {
    let inner = sub_font(font_size, 0.90);
    let mut col_widths = vec![(inner * 0.9).max(12.0); cols];
    let mut row_ascents = vec![inner * 0.78; rows];
    let mut row_descents = vec![inner * 0.24; rows];
    for r in 0..rows {
        for c in 0..cols {
            if let Some(cell) = cells.get(r * cols + c) {
                let m = measure_slot(painter, cell, inner, interactive);
                col_widths[c] = col_widths[c].max(m.width);
                row_ascents[r] = row_ascents[r].max(m.ascent);
                row_descents[r] = row_descents[r].max(m.descent);
            }
        }
    }
    let col_gap = 10.0;
    let row_gap = 5.0;
    let bracket_pad = 12.0;
    let content_w: f32 = col_widths.iter().sum::<f32>() + col_gap * cols.saturating_sub(1) as f32;
    let content_h: f32 = row_ascents
        .iter()
        .zip(&row_descents)
        .map(|(a, d)| a + d)
        .sum::<f32>()
        + row_gap * rows.saturating_sub(1) as f32;
    MatrixLayout {
        col_widths,
        row_ascents,
        row_descents,
        total_width: content_w + bracket_pad,
        total_height: content_h + 6.0,
    }
}

pub fn measure_slot(
    painter: &Painter,
    slot: &MathSlot,
    font_size: f32,
    interactive: bool,
) -> Metrics {
    if slot.items.is_empty() {
        return Metrics {
            width: if interactive {
                (font_size * 0.7).max(9.0)
            } else {
                font_size * 0.35
            },
            ascent: font_size * 0.78,
            descent: font_size * 0.24,
        };
    }
    let mut width = 0.0f32;
    let mut ascent = font_size * 0.78;
    let mut descent = font_size * 0.24;
    for item in &slot.items {
        let m = measure_item(painter, item, font_size, interactive);
        width += m.width;
        ascent = ascent.max(m.ascent);
        descent = descent.max(m.descent);
    }
    Metrics {
        width,
        ascent,
        descent,
    }
}

fn program_label(command: ProgramCommand, index: usize, arg_count: usize) -> String {
    match index {
        0 => format!("{}(", command.name()),
        index if index == arg_count => ")".into(),
        _ => ", ".into(),
    }
}

fn measure_item(painter: &Painter, item: &MathItem, font_size: f32, interactive: bool) -> Metrics {
    match item {
        MathItem::Char(c) => {
            let s = char_display(*c).to_string();
            let galley = painter.layout_no_wrap(s, FontId::proportional(font_size), Color32::BLACK);
            Metrics {
                width: galley.rect.width().max(font_size * 0.28),
                ascent: font_size * 0.78,
                descent: font_size * 0.24,
            }
        }
        MathItem::Fraction { num, den } => {
            let inner = sub_font(font_size, 0.90);
            let nm = measure_slot(painter, num, inner, interactive);
            let dm = measure_slot(painter, den, inner, interactive);
            let axis = font_size * 0.32;
            let gap = 3.0;
            Metrics {
                width: nm.width.max(dm.width) + 8.0,
                ascent: (axis + gap + nm.height()).max(font_size * 0.78),
                descent: (dm.height() + gap - axis).max(font_size * 0.35),
            }
        }
        MathItem::Power { base, exp } => {
            let bm = measure_slot(painter, base, font_size, interactive);
            let em = measure_slot(painter, exp, sub_font(font_size, 0.72), interactive);
            let lift = bm.ascent * 0.52;
            Metrics {
                width: bm.width + em.width + 1.5,
                ascent: bm.ascent.max(lift + em.ascent),
                descent: bm.descent,
            }
        }
        MathItem::Subscript { base, sub, .. } => {
            let bm = measure_slot(painter, base, font_size, interactive);
            let sm = measure_slot(painter, sub, sub_font(font_size, 0.72), interactive);
            let drop = font_size * 0.28;
            Metrics {
                width: bm.width + sm.width + 1.5,
                ascent: bm.ascent,
                descent: bm.descent.max(drop + sm.descent),
            }
        }
        MathItem::Sqrt(inner) => {
            let im = measure_slot(painter, inner, font_size, interactive);
            let radical_w = (font_size * 0.62).max(9.0);
            Metrics {
                width: radical_w + im.width + 4.0,
                ascent: im.ascent + 3.5,
                descent: im.descent,
            }
        }
        MathItem::Abs(inner) => {
            let im = measure_slot(painter, inner, font_size, interactive);
            Metrics {
                width: im.width + 10.0,
                ascent: im.ascent + 1.5,
                descent: im.descent + 1.5,
            }
        }
        MathItem::BigOp {
            kind,
            lower,
            upper,
            func,
        } => {
            let lim_f = sub_font(font_size, 0.70);
            let lm = measure_slot(painter, lower, lim_f, interactive);
            let um = measure_slot(painter, upper, lim_f, interactive);
            let fm = measure_slot(painter, func, font_size, interactive);
            let sym_g = painter.layout_no_wrap(
                kind.symbol().to_owned(),
                FontId::proportional(font_size * 1.45),
                Color32::BLACK,
            );
            let op_w = sym_g.rect.width().max(lm.width).max(um.width) + 6.0;
            let op_asc = font_size * 0.85 + um.height() + 2.0;
            let op_desc = font_size * 0.45 + lm.height() + 2.0;
            Metrics {
                width: op_w + 4.0 + fm.width,
                ascent: op_asc.max(fm.ascent),
                descent: op_desc.max(fm.descent),
            }
        }
        MathItem::Derivative { func, point } => {
            let frac_f = sub_font(font_size, 0.82);
            let pt_f = sub_font(font_size, 0.72);
            let fm = measure_slot(painter, func, font_size, interactive);
            let pm = measure_slot(painter, point, pt_f, interactive);
            let op_w = frac_f * 1.55 + 6.0;
            let op_asc = font_size * 0.32 + 2.0 + frac_f;
            let op_desc = frac_f + 2.0 - font_size * 0.32;
            Metrics {
                width: op_w + 4.0 + fm.width + 7.0 + pm.width,
                ascent: op_asc.max(fm.ascent),
                descent: op_desc.max(fm.descent).max(font_size * 0.28 + pm.descent),
            }
        }
        MathItem::ProgramCommand { command, args } => {
            let mut metrics = Metrics {
                width: 0.0,
                ascent: font_size * 0.78,
                descent: font_size * 0.24,
            };
            for index in 0..=args.len() {
                metrics.width += painter
                    .layout_no_wrap(
                        program_label(*command, index, args.len()),
                        FontId::proportional(font_size),
                        Color32::BLACK,
                    )
                    .rect
                    .width();
                if let Some(arg) = args.get(index) {
                    let arg_metrics = measure_slot(painter, arg, font_size, interactive);
                    metrics.width += arg_metrics.width;
                    metrics.ascent = metrics.ascent.max(arg_metrics.ascent);
                    metrics.descent = metrics.descent.max(arg_metrics.descent);
                }
            }
            metrics
        }
        MathItem::Program { lines } => {
            let inner = sub_font(font_size, 0.92);
            let row_gap = 4.0;
            let mut max_w = (inner * 2.0).max(24.0);
            let mut total_h = 0.0f32;
            for (i, line) in lines.iter().enumerate() {
                let lm = measure_slot(painter, line, inner, interactive);
                max_w = max_w.max(lm.width);
                if i > 0 {
                    total_h += row_gap;
                }
                total_h += lm.height();
            }
            total_h = (total_h + 6.0).max(font_size * 1.2);
            let half = total_h * 0.5;
            let axis = font_size * 0.30;
            Metrics {
                width: max_w + 14.0,
                ascent: (half + axis).max(font_size * 0.78),
                descent: (half - axis).max(font_size * 0.24),
            }
        }
        MathItem::Matrix { rows, cols, cells } => {
            let layout = measure_matrix(painter, *rows, *cols, cells, font_size, interactive);
            let half = layout.total_height * 0.5;
            let axis = font_size * 0.30;
            Metrics {
                width: layout.total_width,
                ascent: (half + axis).max(font_size * 0.78),
                descent: (half - axis).max(font_size * 0.24),
            }
        }
    }
}

pub fn paint_static(painter: &Painter, origin: Pos2, slot: &MathSlot, style: Style) -> Metrics {
    let m = measure_slot(painter, slot, style.font_size, false);
    let baseline = origin.y + m.ascent;
    let mut hits = Vec::new();
    let mut path = Vec::new();
    paint_slot(
        painter,
        origin.x,
        baseline,
        slot,
        style.font_size,
        style,
        None,
        &mut path,
        &mut hits,
        false,
    );
    m
}

pub fn paint_editor(
    painter: &Painter,
    origin: Pos2,
    editor: &mut MathEditor,
    style: Style,
    response: Option<&Response>,
    show_caret: bool,
) -> Option<Rect> {
    let m = measure_slot(painter, &editor.root, style.font_size, true);
    let baseline = origin.y + m.ascent;
    let mut hits = Vec::new();
    let mut path = Vec::new();
    let highlight = painter.add(Shape::Noop);
    let cursor = (show_caret && !editor.has_selection()).then_some(&editor.cursor);
    paint_slot(
        painter,
        origin.x,
        baseline,
        &editor.root,
        style.font_size,
        style,
        cursor,
        &mut path,
        &mut hits,
        true,
    );
    if let Some(response) = response {
        let shift = response.ctx.input(|input| input.modifiers.shift);
        if response.drag_started_by(PointerButton::Primary) && !shift {
            let start = response.ctx.input(|input| input.pointer.press_origin());
            if let Some(start) = start.and_then(|pos| hit_cursor(&hits, pos, false)) {
                editor.set_cursor(start.path, start.offset);
            }
        }
        let dragging = response.dragged_by(PointerButton::Primary)
            || response.drag_stopped_by(PointerButton::Primary);
        if let Some(target) = response
            .interact_pointer_pos()
            .filter(|_| {
                dragging
                    || response.clicked()
                    || (response.secondary_clicked() && !editor.has_selection())
            })
            .and_then(|pos| hit_cursor(&hits, pos, dragging))
        {
            if dragging || shift {
                editor.select_to(target);
            } else if response.double_clicked() {
                editor.select_slot(target.path);
            } else {
                editor.set_cursor(target.path, target.offset);
            }
            response.ctx.request_repaint();
        }
    }
    if show_caret {
        if let Some(rect) = selection_rect(editor, &hits) {
            painter.set(
                highlight,
                Shape::rect_filled(rect, 2.0, style.accent.gamma_multiply(0.22)),
            );
        }
    }
    hits.iter()
        .find(|target| target.path == editor.cursor.path && target.offset == editor.cursor.offset)
        .map(|target| target.rect)
}

fn selection_rect(editor: &MathEditor, hits: &[HitTarget]) -> Option<Rect> {
    if let Some(selection) = editor.matrix_selection() {
        return hits
            .iter()
            .filter(|hit| {
                let Some((&(item, SlotPart::Cell(index)), path)) = hit.path.split_last() else {
                    return false;
                };
                path == selection.path
                    && item == selection.item
                    && selection.rows.contains(&(index / selection.stride))
                    && selection.cols.contains(&(index % selection.stride))
            })
            .map(|hit| hit.rect)
            .reduce(|left, right| left.union(right));
    }
    let (path, range) = editor.selection()?;
    let boundary = |offset| {
        hits.iter()
            .find(|target| target.path == path && target.offset == offset)
    };
    let (start, end) = (boundary(range.start)?, boundary(range.end)?);
    Some(Rect::from_min_max(
        Pos2::new(start.caret_x, start.rect.top()),
        Pos2::new(end.caret_x, end.rect.bottom()),
    ))
}

fn hit_cursor(hits: &[HitTarget], pos: Pos2, allow_outside: bool) -> Option<Cursor> {
    let horizontal = |target: &HitTarget| (pos.x - target.caret_x).abs();
    let inside = |padding| {
        hits.iter()
            .filter(|target| target.rect.expand(padding).contains(pos))
            .min_by(|a, b| {
                b.path
                    .len()
                    .cmp(&a.path.len())
                    .then_with(|| horizontal(a).total_cmp(&horizontal(b)))
            })
    };
    let target = inside(0.0).or_else(|| inside(4.0)).or_else(|| {
        if allow_outside {
            let distance = |target: &HitTarget| {
                let y = pos.y.clamp(target.rect.top(), target.rect.bottom());
                (pos.y - y).hypot(horizontal(target))
            };
            hits.iter()
                .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        } else {
            None
        }
    })?;
    Some(Cursor {
        path: target.path.clone(),
        offset: target.offset,
    })
}

#[allow(clippy::too_many_arguments)]
fn paint_slot(
    painter: &Painter,
    x: f32,
    baseline: f32,
    slot: &MathSlot,
    font_size: f32,
    style: Style,
    cursor: Option<&Cursor>,
    path: &mut Vec<(usize, SlotPart)>,
    hits: &mut Vec<HitTarget>,
    interactive: bool,
) {
    let active_here = cursor.is_some_and(|c| c.path == *path);
    let slot_metrics = measure_slot(painter, slot, font_size, interactive);
    let slot_rect = Rect::from_min_size(
        Pos2::new(x, baseline - slot_metrics.ascent),
        vec2(slot_metrics.width, slot_metrics.height()),
    );

    if interactive && slot.items.is_empty() {
        let box_rect = Rect::from_min_size(
            Pos2::new(x + 1.0, baseline - font_size * 0.72),
            vec2((slot_metrics.width - 2.0).max(6.0), font_size * 0.88),
        );
        let stroke_color = if active_here {
            style.accent
        } else {
            style.muted
        };
        painter.rect(
            box_rect,
            2.0,
            style.placeholder_bg,
            Stroke::new(1.0_f32, stroke_color),
            StrokeKind::Inside,
        );
        hits.push(HitTarget {
            path: path.clone(),
            offset: 0,
            caret_x: box_rect.center().x,
            rect: box_rect,
        });
        if active_here {
            draw_caret(
                painter,
                box_rect.left() + 2.5,
                baseline,
                font_size,
                style.accent,
            );
        }
        return;
    }

    let mut cur_x = x;
    if interactive {
        hits.push(HitTarget {
            path: path.clone(),
            offset: 0,
            caret_x: cur_x,
            rect: Rect::from_min_size(
                Pos2::new(cur_x - 3.0, slot_rect.top()),
                vec2(6.0, slot_rect.height()),
            ),
        });
    }
    if active_here && cursor.is_some_and(|c| c.offset == 0) {
        draw_caret(painter, cur_x, baseline, font_size, style.accent);
    }

    for (index, item) in slot.items.iter().enumerate() {
        let m = measure_item(painter, item, font_size, interactive);
        match item {
            MathItem::Char(c) => {
                let s = char_display(*c).to_string();
                let galley = painter.layout_no_wrap(s, FontId::proportional(font_size), style.ink);
                let top = baseline - font_size * 0.80;
                painter.galley(Pos2::new(cur_x, top), galley, style.ink);
                if interactive {
                    let mid = cur_x + m.width * 0.5;
                    hits.push(HitTarget {
                        path: path.clone(),
                        offset: index,
                        caret_x: cur_x,
                        rect: Rect::from_min_size(
                            Pos2::new(cur_x, slot_rect.top()),
                            vec2((mid - cur_x).max(1.0), slot_rect.height()),
                        ),
                    });
                    hits.push(HitTarget {
                        path: path.clone(),
                        offset: index + 1,
                        caret_x: cur_x + m.width,
                        rect: Rect::from_min_size(
                            Pos2::new(mid, slot_rect.top()),
                            vec2((cur_x + m.width - mid).max(1.0), slot_rect.height()),
                        ),
                    });
                }
            }
            MathItem::Fraction { num, den } => {
                let inner = sub_font(font_size, 0.90);
                let nm = measure_slot(painter, num, inner, interactive);
                let dm = measure_slot(painter, den, inner, interactive);
                let axis_y = baseline - font_size * 0.32;
                let gap = 3.0;
                let num_x = cur_x + (m.width - nm.width) * 0.5;
                let num_base = axis_y - gap - nm.descent;
                path.push((index, SlotPart::First));
                paint_slot(
                    painter,
                    num_x,
                    num_base,
                    num,
                    inner,
                    style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();

                painter.line_segment(
                    [
                        Pos2::new(cur_x + 2.0, axis_y),
                        Pos2::new(cur_x + m.width - 2.0, axis_y),
                    ],
                    Stroke::new(1.2_f32, style.ink),
                );

                let den_x = cur_x + (m.width - dm.width) * 0.5;
                let den_base = axis_y + gap + dm.ascent;
                path.push((index, SlotPart::Second));
                paint_slot(
                    painter,
                    den_x,
                    den_base,
                    den,
                    inner,
                    style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();
            }
            MathItem::Power { base, exp } => {
                let bm = measure_slot(painter, base, font_size, interactive);
                let exp_font = sub_font(font_size, 0.72);
                path.push((index, SlotPart::First));
                paint_slot(
                    painter,
                    cur_x,
                    baseline,
                    base,
                    font_size,
                    style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();

                let exp_x = cur_x + bm.width + 1.0;
                let exp_base = baseline - bm.ascent * 0.52;
                path.push((index, SlotPart::Second));
                paint_slot(
                    painter,
                    exp_x,
                    exp_base,
                    exp,
                    exp_font,
                    style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();
            }
            MathItem::Subscript { base, sub, kind } => {
                let bm = measure_slot(painter, base, font_size, interactive);
                let sub_f = sub_font(font_size, 0.72);
                path.push((index, SlotPart::First));
                paint_slot(
                    painter,
                    cur_x,
                    baseline,
                    base,
                    font_size,
                    style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();

                let mut sub_style = style;
                if *kind == SubscriptKind::Index {
                    sub_style.ink = style.index_color;
                }
                let sub_x = cur_x + bm.width + 1.0;
                let sub_base = baseline + font_size * 0.28;
                path.push((index, SlotPart::Second));
                paint_slot(
                    painter,
                    sub_x,
                    sub_base,
                    sub,
                    sub_f,
                    sub_style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();
            }
            MathItem::Sqrt(inner) => {
                let im = measure_slot(painter, inner, font_size, interactive);
                let radical_w = (font_size * 0.62).max(9.0);
                let top_y = baseline - im.ascent - 2.0;
                let bot_y = baseline + im.descent * 0.65;
                let mid_y = baseline - im.ascent * 0.25;
                let stroke = Stroke::new(1.25_f32, style.ink);
                let pts = vec![
                    Pos2::new(cur_x + 1.0, mid_y),
                    Pos2::new(cur_x + radical_w * 0.28, mid_y - 1.5),
                    Pos2::new(cur_x + radical_w * 0.52, bot_y),
                    Pos2::new(cur_x + radical_w - 0.5, top_y),
                    Pos2::new(cur_x + radical_w + im.width + 2.5, top_y),
                ];
                painter.add(egui::Shape::line(pts, stroke));
                path.push((index, SlotPart::First));
                paint_slot(
                    painter,
                    cur_x + radical_w + 1.0,
                    baseline,
                    inner,
                    font_size,
                    style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();
            }
            MathItem::Abs(inner) => {
                let im = measure_slot(painter, inner, font_size, interactive);
                let top_y = baseline - im.ascent - 1.0;
                let bot_y = baseline + im.descent + 1.0;
                let stroke = Stroke::new(1.3_f32, style.ink);
                painter.line_segment(
                    [Pos2::new(cur_x + 2.5, top_y), Pos2::new(cur_x + 2.5, bot_y)],
                    stroke,
                );
                path.push((index, SlotPart::First));
                paint_slot(
                    painter,
                    cur_x + 5.0,
                    baseline,
                    inner,
                    font_size,
                    style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();
                let rx = cur_x + 5.0 + im.width + 2.5;
                painter.line_segment([Pos2::new(rx, top_y), Pos2::new(rx, bot_y)], stroke);
            }
            MathItem::BigOp {
                kind,
                lower,
                upper,
                func,
            } => {
                let lim_f = sub_font(font_size, 0.70);
                let lm = measure_slot(painter, lower, lim_f, interactive);
                let um = measure_slot(painter, upper, lim_f, interactive);
                let sym_g = painter.layout_no_wrap(
                    kind.symbol().to_owned(),
                    FontId::proportional(font_size * 1.45),
                    style.ink,
                );
                let op_w = sym_g.rect.width().max(lm.width).max(um.width) + 6.0;
                let center_x = cur_x + op_w * 0.5;
                // Upper limit
                let upper_x = center_x - um.width * 0.5;
                let upper_base = baseline - font_size * 0.85 - um.descent;
                path.push((index, SlotPart::Second));
                paint_slot(
                    painter,
                    upper_x,
                    upper_base,
                    upper,
                    lim_f,
                    style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();
                // Big operator glyph
                painter.galley(
                    Pos2::new(
                        center_x - sym_g.rect.width() * 0.5,
                        baseline - font_size * 0.92,
                    ),
                    sym_g,
                    style.ink,
                );
                // Lower limit
                let lower_x = center_x - lm.width * 0.5;
                let lower_base = baseline + font_size * 0.45 + lm.ascent;
                path.push((index, SlotPart::First));
                paint_slot(
                    painter,
                    lower_x,
                    lower_base,
                    lower,
                    lim_f,
                    style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();
                // Integrand / summand
                path.push((index, SlotPart::Third));
                paint_slot(
                    painter,
                    cur_x + op_w + 4.0,
                    baseline,
                    func,
                    font_size,
                    style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();
            }
            MathItem::Derivative { func, point } => {
                let frac_f = sub_font(font_size, 0.82);
                let pt_f = sub_font(font_size, 0.72);
                let fm = measure_slot(painter, func, font_size, interactive);
                let op_w = frac_f * 1.55 + 6.0;
                let axis_y = baseline - font_size * 0.32;
                let cx = cur_x + op_w * 0.5;
                painter.text(
                    Pos2::new(cx, axis_y - 2.0),
                    egui::Align2::CENTER_BOTTOM,
                    if style.partial_derivative { "∂" } else { "d" },
                    FontId::proportional(frac_f),
                    style.ink,
                );
                painter.line_segment(
                    [
                        Pos2::new(cur_x + 2.0, axis_y),
                        Pos2::new(cur_x + op_w - 2.0, axis_y),
                    ],
                    Stroke::new(1.15_f32, style.ink),
                );
                painter.text(
                    Pos2::new(cx, axis_y + 2.0),
                    egui::Align2::CENTER_TOP,
                    if style.partial_derivative {
                        "∂x"
                    } else {
                        "dx"
                    },
                    FontId::proportional(frac_f),
                    style.ink,
                );
                let fx = cur_x + op_w + 4.0;
                path.push((index, SlotPart::First));
                paint_slot(
                    painter,
                    fx,
                    baseline,
                    func,
                    font_size,
                    style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();
                let bar_x = fx + fm.width + 3.0;
                painter.line_segment(
                    [
                        Pos2::new(bar_x, baseline - fm.ascent - 1.0),
                        Pos2::new(bar_x, baseline + fm.descent + 3.0),
                    ],
                    Stroke::new(1.2_f32, style.muted),
                );
                path.push((index, SlotPart::Second));
                paint_slot(
                    painter,
                    bar_x + 3.5,
                    baseline + font_size * 0.28,
                    point,
                    pt_f,
                    style,
                    cursor,
                    path,
                    hits,
                    interactive,
                );
                path.pop();
            }
            MathItem::ProgramCommand { command, args } => {
                let mut arg_x = cur_x;
                for arg_index in 0..=args.len() {
                    let color = if arg_index == 0 {
                        style.index_color
                    } else {
                        style.ink
                    };
                    let label = painter.layout_no_wrap(
                        program_label(*command, arg_index, args.len()),
                        FontId::proportional(font_size),
                        color,
                    );
                    let label_width = label.rect.width();
                    painter.galley(Pos2::new(arg_x, baseline - font_size * 0.80), label, color);
                    arg_x += label_width;
                    if let Some(arg) = args.get(arg_index) {
                        path.push((index, SlotPart::Cell(arg_index)));
                        paint_slot(
                            painter,
                            arg_x,
                            baseline,
                            arg,
                            font_size,
                            style,
                            cursor,
                            path,
                            hits,
                            interactive,
                        );
                        path.pop();
                        arg_x += measure_slot(painter, arg, font_size, interactive).width;
                    }
                }
            }
            MathItem::Program { lines } => {
                let inner_f = sub_font(font_size, 0.92);
                let row_gap = 4.0;
                let top_y = baseline - m.ascent + 1.0;
                let bot_y = baseline + m.descent - 1.0;
                let bar_x = cur_x + 3.5;
                painter.line_segment(
                    [Pos2::new(bar_x, top_y), Pos2::new(bar_x, bot_y)],
                    Stroke::new(2.2_f32, style.ink),
                );
                let mut row_top = top_y + 3.0;
                for (line_idx, line) in lines.iter().enumerate() {
                    let lm = measure_slot(painter, line, inner_f, interactive);
                    let row_base = row_top + lm.ascent;
                    path.push((index, SlotPart::Cell(line_idx)));
                    paint_slot(
                        painter,
                        cur_x + 10.0,
                        row_base,
                        line,
                        inner_f,
                        style,
                        cursor,
                        path,
                        hits,
                        interactive,
                    );
                    path.pop();
                    row_top += lm.height() + row_gap;
                }
            }
            MathItem::Matrix { rows, cols, cells } => {
                let inner_f = sub_font(font_size, 0.90);
                let layout = measure_matrix(painter, *rows, *cols, cells, font_size, interactive);
                let top_y = baseline - m.ascent + 1.0;
                let bot_y = top_y + layout.total_height - 2.0;
                let left_x = cur_x + 2.0;
                let right_x = cur_x + layout.total_width - 2.0;
                let hook = 4.0;
                let stroke = Stroke::new(1.25_f32, style.ink);
                // Left square bracket
                painter.add(egui::Shape::line(
                    vec![
                        Pos2::new(left_x + hook, top_y),
                        Pos2::new(left_x, top_y),
                        Pos2::new(left_x, bot_y),
                        Pos2::new(left_x + hook, bot_y),
                    ],
                    stroke,
                ));
                // Right square bracket
                painter.add(egui::Shape::line(
                    vec![
                        Pos2::new(right_x - hook, top_y),
                        Pos2::new(right_x, top_y),
                        Pos2::new(right_x, bot_y),
                        Pos2::new(right_x - hook, bot_y),
                    ],
                    stroke,
                ));

                let col_gap = 10.0;
                let row_gap = 5.0;
                let mut row_top = top_y + 3.0;
                for r in 0..*rows {
                    let row_base = row_top + layout.row_ascents[r];
                    let mut cell_x = left_x + 4.0;
                    for c in 0..*cols {
                        let cell_idx = r * *cols + c;
                        if let Some(cell) = cells.get(cell_idx) {
                            let cm = measure_slot(painter, cell, inner_f, interactive);
                            let centered_x = cell_x + (layout.col_widths[c] - cm.width) * 0.5;
                            path.push((index, SlotPart::Cell(cell_idx)));
                            paint_slot(
                                painter,
                                centered_x,
                                row_base,
                                cell,
                                inner_f,
                                style,
                                cursor,
                                path,
                                hits,
                                interactive,
                            );
                            path.pop();
                        }
                        cell_x += layout.col_widths[c] + col_gap;
                    }
                    row_top += layout.row_ascents[r] + layout.row_descents[r] + row_gap;
                }
            }
        }
        cur_x += m.width;
        if interactive {
            hits.push(HitTarget {
                path: path.clone(),
                offset: index + 1,
                caret_x: cur_x,
                rect: Rect::from_min_size(
                    Pos2::new(cur_x - 3.0, slot_rect.top()),
                    vec2(6.0, slot_rect.height()),
                ),
            });
        }
        if active_here && cursor.is_some_and(|c| c.offset == index + 1) {
            draw_caret(painter, cur_x, baseline, font_size, style.accent);
        }
    }
}

fn draw_caret(painter: &Painter, x: f32, baseline: f32, font_size: f32, color: Color32) {
    painter.line_segment(
        [
            Pos2::new(x, baseline - font_size * 0.78),
            Pos2::new(x, baseline + font_size * 0.20),
        ],
        Stroke::new(1.6_f32, color),
    );
}

fn copy_selection(ctx: &egui::Context, editor: &mut MathEditor, cut: bool) -> bool {
    let Some(slot) = editor.selected_items() else {
        return false;
    };
    let source = slot.to_source();
    ctx.copy_text(source.clone());
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("formula_clipboard"), (source, slot)));
    cut && editor.edit(|editor| {
        editor.delete_selection();
    })
}

pub fn editor_context_menu(
    response: &Response,
    editor: &mut MathEditor,
    id: egui::Id,
    caret: Option<Rect>,
) -> bool {
    let ctx = &response.ctx;
    let keyboard = ctx.input_mut(|input| input.consume_key(egui::Modifiers::SHIFT, Key::F10));
    let anchor = if keyboard {
        Some(caret.unwrap_or(response.rect).left_bottom())
    } else if response.secondary_clicked() {
        response.interact_pointer_pos()
    } else {
        None
    };
    if let Some(anchor) = anchor {
        ctx.data_mut(|data| data.insert_temp(id, anchor));
        egui::Popup::open_id(ctx, id);
    }
    let Some(anchor) = ctx.data(|data| data.get_temp::<Pos2>(id)) else {
        return false;
    };
    egui::Popup::new(id, ctx.clone(), anchor, response.layer_id)
        .open_memory(None)
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .style(egui::containers::menu::menu_style)
        .show(|ui| {
            let selected = editor.has_selection();
            if ui
                .add_enabled(selected, egui::Button::new("Вырезать"))
                .clicked()
            {
                ui.close();
                return copy_selection(ctx, editor, true);
            }
            if ui
                .add_enabled(selected, egui::Button::new("Копировать"))
                .clicked()
            {
                copy_selection(ctx, editor, false);
                ui.close();
            }
            if ui.button("Вставить").clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                ui.close();
            }
            if ui
                .add_enabled(!editor.is_empty(), egui::Button::new("Выделить всё"))
                .clicked()
            {
                editor.select_slot(Vec::new());
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(editor.can_undo(), egui::Button::new("Отменить"))
                .clicked()
            {
                ui.close();
                return editor.undo();
            }
            if ui
                .add_enabled(editor.can_redo(), egui::Button::new("Повторить"))
                .clicked()
            {
                ui.close();
                return editor.redo();
            }
            false
        })
        .is_some_and(|result| result.inner)
}

pub fn handle_keyboard(ctx: &egui::Context, editor: &mut MathEditor) -> bool {
    let events = ctx.input(|i| i.events.clone());
    let clipboard = egui::Id::new("formula_clipboard");
    let mut changed = false;
    for event in events {
        match event {
            Event::Copy | Event::Cut => changed |= copy_selection(ctx, editor, event == Event::Cut),
            Event::Text(text) if !text.is_empty() => {
                changed |= editor.edit(|editor| editor.insert_text(&text));
            }
            Event::Paste(text) if !text.trim().is_empty() => {
                let internal = ctx.data(|data| data.get_temp::<(String, MathSlot)>(clipboard));
                let slot = match internal {
                    Some((source, slot)) if source == text => slot,
                    _ => csv_matrix(&text).unwrap_or_else(|| parse_source_to_slot(&text)),
                };
                changed |= editor.edit(|editor| editor.paste(slot));
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                if modifiers.ctrl || modifiers.command {
                    match key {
                        Key::A => editor.select_slot(Vec::new()),
                        Key::Z if !modifiers.shift => changed |= editor.undo(),
                        Key::Y | Key::Z => changed |= editor.redo(),
                        Key::ArrowLeft if modifiers.shift => {
                            editor.move_matrix_selection(0, -1);
                        }
                        Key::ArrowRight if modifiers.shift => {
                            editor.move_matrix_selection(0, 1);
                        }
                        Key::ArrowUp if modifiers.shift => {
                            editor.move_matrix_selection(-1, 0);
                        }
                        Key::ArrowDown if modifiers.shift => {
                            editor.move_matrix_selection(1, 0);
                        }
                        _ => {}
                    }
                    continue;
                }
                match key {
                    Key::ArrowLeft => editor.move_horizontal(true, modifiers.shift),
                    Key::ArrowRight => editor.move_horizontal(false, modifiers.shift),
                    Key::ArrowUp => editor.move_vertical_selection(true, modifiers.shift),
                    Key::ArrowDown => editor.move_vertical_selection(false, modifiers.shift),
                    Key::Tab => editor.move_next_slot(modifiers.shift),
                    Key::Backspace => changed |= editor.edit(MathEditor::backspace),
                    Key::Delete => changed |= editor.edit(MathEditor::delete),
                    Key::Enter if modifiers.shift => {
                        changed |= editor.edit(MathEditor::add_program_line);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    changed
}

fn csv_matrix(text: &str) -> Option<MathSlot> {
    if !text.contains('\t') && text.trim().lines().count() < 2 {
        return None;
    }
    let table = list_rs::data_io::parse_csv(text).ok()?;
    if !table.headers.is_empty() {
        return None;
    }
    if table.values.len() > MAX_EDITABLE_MATRIX_CELLS {
        return Some(MathSlot::from_chars(&table.matrix_literal().ok()?));
    }
    Some(MathSlot {
        items: vec![MathItem::Matrix {
            rows: table.rows,
            cols: table.cols,
            cells: table
                .values
                .iter()
                .map(|number| MathSlot::from_chars(&number.to_string()))
                .collect(),
        }],
    })
}

pub fn matrix_edit_menu(ui: &mut egui::Ui, editor: &mut MathEditor) -> bool {
    let Some((rows, cols)) = editor.matrix_dimensions() else {
        return false;
    };
    let mut changed = false;
    ui.label(format!("{rows} × {cols}"));
    for (label, action) in [
        ("Добавить строку ниже", MatrixEdit::InsertRow),
        ("Удалить строку", MatrixEdit::DeleteRow),
        ("Добавить столбец справа", MatrixEdit::InsertColumn),
        ("Удалить столбец", MatrixEdit::DeleteColumn),
    ] {
        if ui
            .add_enabled(action.available(rows, cols), egui::Button::new(label))
            .clicked()
        {
            changed = editor.edit(|editor| editor.edit_matrix(action));
            ui.close();
        }
    }
    changed
}

pub fn palette_buttons(ui: &mut egui::Ui, editor: &mut MathEditor) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for (label, name, tip, action) in [
            (
                "a/b",
                "Вертикальная дробь",
                "Вертикальная дробь (/)",
                PaletteAction::Fraction,
            ),
            ("xⁿ", "Степень", "Степень (^)", PaletteAction::Power),
            (
                "√x",
                "Квадратный корень",
                "Квадратный корень",
                PaletteAction::Sqrt,
            ),
            (
                "xₐ",
                "Индекс — часть имени",
                "Индекс — часть имени (.)",
                PaletteAction::LiteralSub,
            ),
            (
                "A[i]",
                "Индекс элемента массива",
                "Индекс элемента массива ([)",
                PaletteAction::IndexSub,
            ),
            (
                "[2×2]",
                "Матрица 2×2",
                "Матрица 2×2",
                PaletteAction::Matrix(2, 2),
            ),
            ("|x|", "Модуль", "Модуль |x|", PaletteAction::Abs),
            ("π", "Число пи", "Константа π", PaletteAction::Raw("π")),
        ] {
            let response = ui.small_button(label).on_hover_text(tip);
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
            if response.clicked() {
                changed |= action.apply(editor);
            }
        }
        if editor.matrix_dimensions().is_some() {
            if let Some(response) = ui
                .menu_button("Строки и столбцы", |ui| {
                    matrix_edit_menu(ui, editor)
                })
                .inner
            {
                changed |= response;
            }
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_numerator_then_cut_paste_replace_and_undo() {
        let ctx = egui::Context::default();
        let mut editor = MathEditor::from_source("(sqrt(9) + 3) / 2 =");
        let original = editor.to_source();
        let origin = Pos2::new(28., 23.);
        let style = Style {
            partial_derivative: false,
            font_size: 24.,
            ink: Color32::BLACK,
            accent: Color32::BLUE,
            muted: Color32::GRAY,
            index_color: Color32::BLUE,
            placeholder_bg: Color32::WHITE,
        };
        let tick = |editor: &mut MathEditor, events, modifiers| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640., 400.))),
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        handle_keyboard(ctx, editor);
                        let (_, response) =
                            ui.allocate_exact_size(vec2(400., 100.), egui::Sense::click_and_drag());
                        paint_editor(ui.painter(), origin, editor, style, Some(&response), true);
                    });
                },
            )
        };
        let pointer = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let none = egui::Modifiers::NONE;
        let _ = tick(&mut editor, vec![], none);

        // The numerator's left boundary precedes the radical. Its right boundary
        // follows the last digit, safely above the fraction's horizontal rule.
        let painter = ctx.layer_painter(egui::LayerId::background());
        let numerator = editor.slot_at(&[(0, SlotPart::First)]).unwrap();
        let num = measure_slot(&painter, numerator, sub_font(style.font_size, 0.90), true);
        let start = origin + vec2(2., num.ascent);
        let end = start + vec2(num.width + 3., 0.);
        let _ = tick(
            &mut editor,
            vec![Event::PointerMoved(start), pointer(start, true)],
            none,
        );
        let _ = tick(&mut editor, vec![Event::PointerMoved(end)], none);
        let _ = tick(&mut editor, vec![pointer(end, false)], none);
        let selected = editor
            .selected_items()
            .expect("drag should select the numerator");
        assert_eq!(selected.to_source(), "sqrt(9) + 3");

        let output = tick(&mut editor, vec![Event::Cut], none);
        assert!(output
            .platform_output
            .commands
            .contains(&egui::OutputCommand::CopyText(selected.to_source())));
        assert!(editor.selected_items().is_none());
        let _ = tick(&mut editor, vec![Event::Paste(selected.to_source())], none);
        assert_eq!(editor.to_source(), original);
        assert_eq!(editor.slot_at(&[(0, SlotPart::First)]), Some(&selected));

        editor.select_slot(vec![(0, SlotPart::First)]);
        let _ = tick(&mut editor, vec![Event::Text("10".into())], none);
        assert_eq!(editor.to_source(), "10 / 2 =");
        let ctrl = egui::Modifiers::CTRL;
        let _ = tick(
            &mut editor,
            vec![Event::Key {
                key: Key::Z,
                physical_key: Some(Key::Z),
                pressed: true,
                repeat: false,
                modifiers: ctrl,
            }],
            ctrl,
        );
        assert_eq!(editor.to_source(), original);
        let _ = tick(&mut editor, vec![Event::Paste("sqrt(16)".into())], none);
        assert_eq!(editor.to_source(), "sqrt(16) / 2 =");
    }
}
