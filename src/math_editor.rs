use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubscriptKind {
    Literal,
    Index,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BigOpKind {
    Integral,
    Sum,
    Product,
}

impl BigOpKind {
    pub fn func_name(self) -> &'static str {
        match self {
            Self::Integral => "integ",
            Self::Sum => "isum",
            Self::Product => "iprod",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Integral => "∫",
            Self::Sum => "∑",
            Self::Product => "∏",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotPart {
    First,
    Second,
    Third,
    Cell(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramCommand {
    If,
    IfElse,
    For,
    While,
    Return,
}

impl ProgramCommand {
    pub fn name(self) -> &'static str {
        match self {
            Self::If | Self::IfElse => "if",
            Self::For => "for",
            Self::While => "while",
            Self::Return => "return",
        }
    }

    fn arg_count(self) -> usize {
        match self {
            Self::If | Self::While => 2,
            Self::IfElse | Self::For => 3,
            Self::Return => 1,
        }
    }

    fn from_call(name: &str, arg_count: usize) -> Option<Self> {
        match (name, arg_count) {
            ("if", 2) => Some(Self::If),
            ("if", 3) => Some(Self::IfElse),
            ("for", 3) => Some(Self::For),
            ("while", 2) => Some(Self::While),
            ("return", 1) => Some(Self::Return),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MathItem {
    Char(char),
    Fraction {
        num: MathSlot,
        den: MathSlot,
    },
    Power {
        base: MathSlot,
        exp: MathSlot,
    },
    Subscript {
        base: MathSlot,
        sub: MathSlot,
        kind: SubscriptKind,
    },
    Sqrt(MathSlot),
    Abs(MathSlot),
    BigOp {
        kind: BigOpKind,
        lower: MathSlot,
        upper: MathSlot,
        func: MathSlot,
    },
    Derivative {
        func: MathSlot,
        point: MathSlot,
    },
    Program {
        lines: Vec<MathSlot>,
    },
    ProgramCommand {
        command: ProgramCommand,
        args: Vec<MathSlot>,
    },
    Matrix {
        rows: usize,
        cols: usize,
        cells: Vec<MathSlot>,
    },
}

impl MathItem {
    pub fn child(&self, part: SlotPart) -> Option<&MathSlot> {
        match (self, part) {
            (Self::Fraction { num, .. }, SlotPart::First) => Some(num),
            (Self::Fraction { den, .. }, SlotPart::Second) => Some(den),
            (Self::Power { base, .. }, SlotPart::First) => Some(base),
            (Self::Power { exp, .. }, SlotPart::Second) => Some(exp),
            (Self::Subscript { base, .. }, SlotPart::First) => Some(base),
            (Self::Subscript { sub, .. }, SlotPart::Second) => Some(sub),
            (Self::Sqrt(inner) | Self::Abs(inner), SlotPart::First) => Some(inner),
            (Self::BigOp { lower, .. }, SlotPart::First) => Some(lower),
            (Self::BigOp { upper, .. }, SlotPart::Second) => Some(upper),
            (Self::BigOp { func, .. }, SlotPart::Third) => Some(func),
            (Self::Derivative { func, .. }, SlotPart::First) => Some(func),
            (Self::Derivative { point, .. }, SlotPart::Second) => Some(point),
            (Self::Program { lines }, SlotPart::Cell(idx)) => lines.get(idx),
            (
                Self::Matrix { cells, .. } | Self::ProgramCommand { args: cells, .. },
                SlotPart::Cell(idx),
            ) => cells.get(idx),
            _ => None,
        }
    }

    pub fn child_mut(&mut self, part: SlotPart) -> Option<&mut MathSlot> {
        match (self, part) {
            (Self::Fraction { num, .. }, SlotPart::First) => Some(num),
            (Self::Fraction { den, .. }, SlotPart::Second) => Some(den),
            (Self::Power { base, .. }, SlotPart::First) => Some(base),
            (Self::Power { exp, .. }, SlotPart::Second) => Some(exp),
            (Self::Subscript { base, .. }, SlotPart::First) => Some(base),
            (Self::Subscript { sub, .. }, SlotPart::Second) => Some(sub),
            (Self::Sqrt(inner) | Self::Abs(inner), SlotPart::First) => Some(inner),
            (Self::BigOp { lower, .. }, SlotPart::First) => Some(lower),
            (Self::BigOp { upper, .. }, SlotPart::Second) => Some(upper),
            (Self::BigOp { func, .. }, SlotPart::Third) => Some(func),
            (Self::Derivative { func, .. }, SlotPart::First) => Some(func),
            (Self::Derivative { point, .. }, SlotPart::Second) => Some(point),
            (Self::Program { lines }, SlotPart::Cell(idx)) => lines.get_mut(idx),
            (
                Self::Matrix { cells, .. } | Self::ProgramCommand { args: cells, .. },
                SlotPart::Cell(idx),
            ) => cells.get_mut(idx),
            _ => None,
        }
    }

    pub fn first_part(&self) -> Option<SlotPart> {
        match self {
            Self::Char(_) => None,
            Self::ProgramCommand { .. } => Some(SlotPart::Cell(0)),
            Self::Matrix { cells, .. } if !cells.is_empty() => Some(SlotPart::Cell(0)),
            Self::Program { lines } if !lines.is_empty() => Some(SlotPart::Cell(0)),
            Self::Matrix { .. } | Self::Program { .. } => None,
            _ => Some(SlotPart::First),
        }
    }

    pub fn last_part(&self) -> Option<SlotPart> {
        match self {
            Self::Char(_) => None,
            Self::Sqrt(_) | Self::Abs(_) => Some(SlotPart::First),
            Self::BigOp { .. } => Some(SlotPart::Third),
            Self::Matrix { cells, .. } if !cells.is_empty() => {
                Some(SlotPart::Cell(cells.len() - 1))
            }
            Self::ProgramCommand { args, .. } => args.len().checked_sub(1).map(SlotPart::Cell),
            Self::Program { lines } if !lines.is_empty() => Some(SlotPart::Cell(lines.len() - 1)),
            Self::Matrix { .. } | Self::Program { .. } => None,
            _ => Some(SlotPart::Second),
        }
    }

    pub fn next_part(&self, part: SlotPart) -> Option<SlotPart> {
        match (self, part) {
            (
                Self::Fraction { .. }
                | Self::Power { .. }
                | Self::Subscript { .. }
                | Self::Derivative { .. }
                | Self::BigOp { .. },
                SlotPart::First,
            ) => Some(SlotPart::Second),
            (Self::BigOp { .. }, SlotPart::Second) => Some(SlotPart::Third),
            (
                Self::Matrix { cells, .. } | Self::ProgramCommand { args: cells, .. },
                SlotPart::Cell(idx),
            ) if idx + 1 < cells.len() => Some(SlotPart::Cell(idx + 1)),
            (Self::Program { lines }, SlotPart::Cell(idx)) if idx + 1 < lines.len() => {
                Some(SlotPart::Cell(idx + 1))
            }
            _ => None,
        }
    }

    pub fn prev_part(&self, part: SlotPart) -> Option<SlotPart> {
        match (self, part) {
            (
                Self::Fraction { .. }
                | Self::Power { .. }
                | Self::Subscript { .. }
                | Self::Derivative { .. }
                | Self::BigOp { .. },
                SlotPart::Second,
            ) => Some(SlotPart::First),
            (Self::BigOp { .. }, SlotPart::Third) => Some(SlotPart::Second),
            (
                Self::Matrix { .. } | Self::Program { .. } | Self::ProgramCommand { .. },
                SlotPart::Cell(idx),
            ) if idx > 0 => Some(SlotPart::Cell(idx - 1)),
            _ => None,
        }
    }

    pub fn is_structural(&self) -> bool {
        !matches!(self, Self::Char(_))
    }

    fn is_empty_structure(&self) -> bool {
        match self {
            Self::Char(_) => false,
            Self::Fraction { num, den } => num.items.is_empty() && den.items.is_empty(),
            Self::Power { base, exp } => base.items.is_empty() && exp.items.is_empty(),
            Self::Subscript { base, sub, .. } => base.items.is_empty() && sub.items.is_empty(),
            Self::Sqrt(inner) | Self::Abs(inner) => inner.items.is_empty(),
            Self::BigOp {
                lower, upper, func, ..
            } => lower.items.is_empty() && upper.items.is_empty() && func.items.is_empty(),
            Self::Derivative { func, point } => func.items.is_empty() && point.items.is_empty(),
            Self::Program { lines } => lines.iter().all(MathSlot::is_empty),
            Self::ProgramCommand { args, .. } => args.iter().all(MathSlot::is_empty),
            Self::Matrix { cells, .. } => cells.iter().all(MathSlot::is_empty),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MathSlot {
    pub items: Vec<MathItem>,
}

impl MathSlot {
    pub fn from_chars(text: &str) -> Self {
        Self {
            items: text.chars().map(MathItem::Char).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn to_source(&self) -> String {
        let mut out = String::new();
        for item in &self.items {
            match item {
                MathItem::Char(c) => out.push(*c),
                MathItem::Fraction { num, den } => {
                    let left = num.grouped_atom(false);
                    let right = den.grouped_atom(true);
                    out.push_str(&format!("{left} / {right}"));
                }
                MathItem::Power { base, exp } => {
                    let left = base.grouped_atom(true);
                    let right = exp.grouped_atom(true);
                    out.push_str(&format!("{left}^{right}"));
                }
                MathItem::Subscript {
                    base,
                    sub,
                    kind: SubscriptKind::Literal,
                } => {
                    let b = base.to_source();
                    let s = sub.to_source();
                    out.push_str(b.trim());
                    out.push('.');
                    out.push_str(s.trim());
                }
                MathItem::Subscript {
                    base,
                    sub,
                    kind: SubscriptKind::Index,
                } => {
                    let b = base.grouped_atom(true);
                    let s = sub.to_source();
                    out.push_str(&format!("{b}[{}]", s.trim()));
                }
                MathItem::Sqrt(inner) => {
                    let body = inner.to_source();
                    out.push_str(&format!("sqrt({})", body.trim()));
                }
                MathItem::Abs(inner) => {
                    let body = inner.to_source();
                    out.push_str(&format!("abs({})", body.trim()));
                }
                MathItem::BigOp {
                    kind,
                    lower,
                    upper,
                    func,
                } => {
                    out.push_str(&format!(
                        "{}({}, {}, {})",
                        kind.func_name(),
                        func.to_source().trim(),
                        lower.to_source().trim(),
                        upper.to_source().trim()
                    ));
                }
                MathItem::Derivative { func, point } => {
                    out.push_str(&format!(
                        "diff({}, {})",
                        func.to_source().trim(),
                        point.to_source().trim()
                    ));
                }
                MathItem::ProgramCommand { command, args } => {
                    out.push_str(command.name());
                    out.push('(');
                    for (index, arg) in args.iter().enumerate() {
                        if index > 0 {
                            out.push_str(", ");
                        }
                        out.push_str(arg.to_source().trim());
                    }
                    out.push(')');
                }
                MathItem::Program { lines } => {
                    let body = lines
                        .iter()
                        .map(|l| l.to_source())
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("; ");
                    out.push_str(&format!("prog({body})"));
                }
                MathItem::Matrix { rows, cols, cells } => {
                    out.push('[');
                    for r in 0..*rows {
                        if r > 0 {
                            out.push_str("; ");
                        }
                        for c in 0..*cols {
                            if c > 0 {
                                out.push_str(", ");
                            }
                            if let Some(cell) = cells.get(r * *cols + c) {
                                out.push_str(cell.to_source().trim());
                            }
                        }
                    }
                    out.push(']');
                }
            }
        }
        out
    }

    fn grouped_atom(&self, strict: bool) -> String {
        let raw = self.to_source();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        if is_simple_atom(trimmed) || is_wrapped_in_parens(trimmed) {
            return trimmed.to_owned();
        }
        if !strict && self.items.len() == 1 {
            if matches!(
                &self.items[0],
                MathItem::Subscript { .. }
                    | MathItem::Sqrt(_)
                    | MathItem::Abs(_)
                    | MathItem::Matrix { .. }
            ) {
                return trimmed.to_owned();
            }
        }
        format!("({trimmed})")
    }

    pub fn has_2d_structures(&self) -> bool {
        self.items.iter().any(MathItem::is_structural)
    }
}

fn is_simple_atom(s: &str) -> bool {
    if s.is_empty() || s.contains("..") {
        return false;
    }
    s.chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
}

fn is_wrapped_in_parens(s: &str) -> bool {
    if !(s.starts_with('(') && s.ends_with(')')) {
        return false;
    }
    let mut depth = 0i32;
    for (idx, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 && idx + 1 < s.len() {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub path: Vec<(usize, SlotPart)>,
    pub offset: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MathEditor {
    pub root: MathSlot,
    pub cursor: Cursor,
    anchor: Option<Cursor>,
    undo: Vec<EditState>,
    redo: Vec<EditState>,
}

pub const MAX_EDITABLE_MATRIX_CELLS: usize = 64;

#[derive(Clone, Copy)]
pub enum MatrixEdit {
    InsertRow,
    DeleteRow,
    InsertColumn,
    DeleteColumn,
}

impl MatrixEdit {
    pub fn available(self, rows: usize, cols: usize) -> bool {
        match self {
            Self::InsertRow => (rows + 1) * cols <= MAX_EDITABLE_MATRIX_CELLS,
            Self::DeleteRow => rows > 1,
            Self::InsertColumn => rows * (cols + 1) <= MAX_EDITABLE_MATRIX_CELLS,
            Self::DeleteColumn => cols > 1,
        }
    }
}

pub struct MatrixSelection<'a> {
    pub path: &'a [(usize, SlotPart)],
    pub item: usize,
    pub stride: usize,
    pub rows: Range<usize>,
    pub cols: Range<usize>,
}

impl MatrixSelection<'_> {
    pub fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows
            .clone()
            .flat_map(move |row| self.cols.clone().map(move |col| row * self.stride + col))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EditState {
    root: MathSlot,
    cursor: Cursor,
    anchor: Option<Cursor>,
}

const EDIT_HISTORY_LIMIT: usize = 64;

impl MathEditor {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_source(source: &str) -> Self {
        let root = parse_source_to_slot(source);
        let offset = root.items.len();
        Self {
            root,
            cursor: Cursor {
                path: Vec::new(),
                offset,
            },
            ..Self::default()
        }
    }

    pub fn edit(&mut self, change: impl FnOnce(&mut Self)) -> bool {
        let before = EditState {
            root: self.root.clone(),
            cursor: self.cursor.clone(),
            anchor: self.anchor.clone(),
        };
        change(self);
        if self.root == before.root {
            return false;
        }
        if self.undo.len() == EDIT_HISTORY_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(before);
        self.redo.clear();
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(state) = self.undo.pop() else {
            return false;
        };
        let replaced = self.restore(state);
        self.redo.push(replaced);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(state) = self.redo.pop() else {
            return false;
        };
        let replaced = self.restore(state);
        self.undo.push(replaced);
        true
    }

    fn restore(&mut self, state: EditState) -> EditState {
        EditState {
            root: std::mem::replace(&mut self.root, state.root),
            cursor: std::mem::replace(&mut self.cursor, state.cursor),
            anchor: std::mem::replace(&mut self.anchor, state.anchor),
        }
    }

    pub fn selection(&self) -> Option<(&[(usize, SlotPart)], Range<usize>)> {
        if self.matrix_selection().is_some() {
            return None;
        }
        let anchor = self.anchor.as_ref()?;
        let head = &self.cursor;
        let depth = anchor
            .path
            .iter()
            .zip(&head.path)
            .take_while(|(left, right)| left == right)
            .count();
        // A caret inside a child covers the whole item in the common slot.
        let bounds = |cursor: &Cursor| match cursor.path.get(depth) {
            Some(&(index, _)) => (index, index + 1),
            None => (cursor.offset, cursor.offset),
        };
        let (a_start, a_end) = bounds(anchor);
        let (b_start, b_end) = bounds(head);
        let range = a_start.min(b_start)..a_end.max(b_end);
        (!range.is_empty()).then_some((&head.path[..depth], range))
    }

    pub fn select_to(&mut self, target: Cursor) {
        if let Some(len) = self.slot_at(&target.path).map(|slot| slot.items.len()) {
            self.anchor.get_or_insert_with(|| self.cursor.clone());
            self.cursor = Cursor {
                offset: target.offset.min(len),
                ..target
            };
        }
    }

    pub fn has_selection(&self) -> bool {
        self.matrix_selection().is_some() || self.selection().is_some()
    }

    pub fn select_slot(&mut self, path: Vec<(usize, SlotPart)>) {
        if let Some(len) = self.slot_at(&path).map(|slot| slot.items.len()) {
            self.set_cursor(path.clone(), 0);
            self.select_to(Cursor { path, offset: len });
        }
    }

    pub fn clear_selection(&mut self) {
        self.anchor = None;
    }

    pub fn selected_items(&self) -> Option<MathSlot> {
        if let Some(selection) = self.matrix_selection() {
            let MathItem::Matrix { cells, .. } =
                &self.slot_at(selection.path)?.items[selection.item]
            else {
                return None;
            };
            return Some(MathSlot {
                items: vec![MathItem::Matrix {
                    rows: selection.rows.len(),
                    cols: selection.cols.len(),
                    cells: selection
                        .indices()
                        .map(|index| cells[index].clone())
                        .collect(),
                }],
            });
        }
        let (path, range) = self.selection()?;
        let slot = self.slot_at(path)?;
        Some(MathSlot {
            items: slot.items[range].to_vec(),
        })
    }

    fn take_selection(&mut self) -> Option<Vec<MathItem>> {
        if let Some(selection) = self.matrix_selection() {
            let mut path = selection.path.to_vec();
            path.push((
                selection.item,
                SlotPart::Cell(selection.rows.start * selection.stride + selection.cols.start),
            ));
            self.select_slot(path);
        }
        let selection = self.selection().map(|(path, range)| (path.to_vec(), range));
        self.clear_selection();
        let (path, range) = selection?;
        let slot = self.slot_at_mut(&path)?;
        let offset = range.start;
        let items = slot.items.drain(range).collect();
        self.cursor = Cursor { path, offset };
        Some(items)
    }

    pub fn delete_selection(&mut self) -> bool {
        if let Some(selection) = self.matrix_selection() {
            let path = selection.path.to_vec();
            let item = selection.item;
            let indices: Vec<_> = selection.indices().collect();
            let index = indices[0];
            if let Some(MathItem::Matrix { cells, .. }) = self
                .slot_at_mut(&path)
                .and_then(|slot| slot.items.get_mut(item))
            {
                for index in indices {
                    cells[index] = MathSlot::from_chars("0");
                }
            }
            let mut path = path;
            path.push((item, SlotPart::Cell(index)));
            self.select_slot(path);
            return true;
        }
        self.take_selection().is_some()
    }

    pub fn paste(&mut self, slot: MathSlot) {
        if slot.is_empty() {
            return;
        }
        self.take_selection();
        let offset = self.cursor.offset;
        let len = slot.items.len();
        self.current_slot_mut()
            .items
            .splice(offset..offset, slot.items);
        self.cursor.offset += len;
    }

    pub fn move_horizontal(&mut self, left: bool, extend: bool) {
        if !extend {
            if let Some((path, range)) = self.selection() {
                self.set_cursor(path.to_vec(), if left { range.start } else { range.end });
            } else {
                self.clear_selection();
                if left {
                    self.move_left();
                } else {
                    self.move_right();
                }
            }
            return;
        }

        self.anchor.get_or_insert_with(|| self.cursor.clone());
        let len = self
            .slot_at(&self.cursor.path)
            .map_or(0, |slot| slot.items.len());
        match (left, self.cursor.offset) {
            (true, 1..) => self.cursor.offset -= 1,
            (false, offset) if offset < len => self.cursor.offset += 1,
            _ => {
                if let Some((index, _)) = self.cursor.path.pop() {
                    self.cursor.offset = index + usize::from(!left);
                    if let Some((path, range)) = self.selection() {
                        self.anchor = Some(Cursor {
                            path: path.to_vec(),
                            offset: if left { range.end } else { range.start },
                        });
                    }
                }
            }
        }
    }

    fn active_matrix_cell(&self) -> Option<(usize, usize, usize, usize)> {
        self.cursor
            .path
            .iter()
            .enumerate()
            .rev()
            .find_map(|(depth, &(item, part))| {
                let SlotPart::Cell(cell) = part else {
                    return None;
                };
                match self.slot_at(&self.cursor.path[..depth])?.items.get(item)? {
                    MathItem::Matrix { rows, cols, .. } => Some((depth, *rows, *cols, cell)),
                    _ => None,
                }
            })
    }

    pub fn matrix_dimensions(&self) -> Option<(usize, usize)> {
        self.active_matrix_cell()
            .map(|(_, rows, cols, _)| (rows, cols))
    }

    pub fn matrix_selection(&self) -> Option<MatrixSelection<'_>> {
        let anchor = self.anchor.as_ref()?;
        let depth = anchor
            .path
            .iter()
            .zip(&self.cursor.path)
            .take_while(|(left, right)| left == right)
            .count();
        let &(item, SlotPart::Cell(start)) = anchor.path.get(depth)? else {
            return None;
        };
        let &(end_item, SlotPart::Cell(end)) = self.cursor.path.get(depth)? else {
            return None;
        };
        if item != end_item || start == end {
            return None;
        }
        let path = &self.cursor.path[..depth];
        let MathItem::Matrix { cols, .. } = self.slot_at(path)?.items.get(item)? else {
            return None;
        };
        let (start_row, start_col) = (start / cols, start % cols);
        let (end_row, end_col) = (end / cols, end % cols);
        Some(MatrixSelection {
            path,
            item,
            stride: *cols,
            rows: start_row.min(end_row)..start_row.max(end_row) + 1,
            cols: start_col.min(end_col)..start_col.max(end_col) + 1,
        })
    }

    pub fn move_matrix_selection(&mut self, row_step: isize, col_step: isize) -> bool {
        let Some((depth, rows, cols, cell)) = self.active_matrix_cell() else {
            return false;
        };
        let row = (cell / cols).saturating_add_signed(row_step).min(rows - 1);
        let col = (cell % cols).saturating_add_signed(col_step).min(cols - 1);
        let next = row * cols + col;
        if next == cell {
            return true;
        }
        let item = self.cursor.path[depth].0;
        let mut path = self.cursor.path[..depth].to_vec();
        path.push((item, SlotPart::Cell(next)));
        self.select_to(Cursor { path, offset: 0 });
        true
    }

    pub fn edit_matrix(&mut self, action: MatrixEdit) {
        let Some((depth, rows, cols, cell)) = self.active_matrix_cell() else {
            return;
        };
        if !action.available(rows, cols) {
            return;
        }
        let (row, col) = (cell / cols, cell % cols);
        let (new_rows, new_cols, next_row, next_col) = match action {
            MatrixEdit::InsertRow => (rows + 1, cols, row + 1, col),
            MatrixEdit::DeleteRow => (rows - 1, cols, row.min(rows - 2), col),
            MatrixEdit::InsertColumn => (rows, cols + 1, row, col + 1),
            MatrixEdit::DeleteColumn => (rows, cols - 1, row, col.min(cols - 2)),
        };
        let item = self.cursor.path[depth].0;
        let mut path = self.cursor.path[..depth].to_vec();
        let Some(MathItem::Matrix {
            rows: row_count,
            cols: col_count,
            cells,
        }) = self
            .slot_at_mut(&path)
            .and_then(|slot| slot.items.get_mut(item))
        else {
            return;
        };
        let mut resized = vec![MathSlot::default(); new_rows * new_cols];
        for (index, old_cell) in std::mem::take(cells).into_iter().enumerate() {
            let (r, c) = (index / cols, index % cols);
            let (r, c) = match action {
                MatrixEdit::InsertRow => (r + usize::from(r > row), c),
                MatrixEdit::DeleteRow if r != row => (r - usize::from(r > row), c),
                MatrixEdit::InsertColumn => (r, c + usize::from(c > col)),
                MatrixEdit::DeleteColumn if c != col => (r, c - usize::from(c > col)),
                _ => continue,
            };
            resized[r * new_cols + c] = old_cell;
        }
        *row_count = new_rows;
        *col_count = new_cols;
        *cells = resized;
        path.push((item, SlotPart::Cell(next_row * new_cols + next_col)));
        self.set_cursor(path, 0);
    }

    pub fn move_vertical_selection(&mut self, up: bool, extend: bool) {
        if extend {
            self.anchor.get_or_insert_with(|| self.cursor.clone());
        } else {
            self.clear_selection();
        }
        self.move_vertical(up);
    }

    pub fn to_source(&self) -> String {
        self.root.to_source()
    }

    pub fn is_empty(&self) -> bool {
        self.root.is_empty()
    }

    pub fn slot_at(&self, path: &[(usize, SlotPart)]) -> Option<&MathSlot> {
        let mut current = &self.root;
        for &(index, part) in path {
            current = current.items.get(index)?.child(part)?;
        }
        Some(current)
    }

    fn slot_at_mut(&mut self, path: &[(usize, SlotPart)]) -> Option<&mut MathSlot> {
        let mut current = &mut self.root;
        for &(index, part) in path {
            current = current.items.get_mut(index)?.child_mut(part)?;
        }
        Some(current)
    }

    fn current_slot_mut(&mut self) -> &mut MathSlot {
        let path = self.cursor.path.clone();
        if self.slot_at(&path).is_none() {
            self.cursor.path.clear();
            self.cursor.offset = self.root.items.len();
            return &mut self.root;
        }
        self.slot_at_mut(&path).expect("validated cursor path")
    }

    fn clamp_cursor(&mut self) {
        let len = self
            .slot_at(&self.cursor.path)
            .map_or(0, |slot| slot.items.len());
        if self.slot_at(&self.cursor.path).is_none() {
            self.cursor.path.clear();
            self.cursor.offset = self.root.items.len();
        } else {
            self.cursor.offset = self.cursor.offset.min(len);
        }
    }

    pub fn set_cursor(&mut self, path: Vec<(usize, SlotPart)>, offset: usize) {
        if let Some(len) = self.slot_at(&path).map(|slot| slot.items.len()) {
            self.clear_selection();
            self.cursor.path = path;
            self.cursor.offset = offset.min(len);
        }
    }

    pub fn insert_text(&mut self, text: &str) {
        for c in text.chars() {
            if matches!(c, '\r' | '\n' | '\t') {
                continue;
            }
            self.insert_char(c);
        }
    }

    /// A unit selected from the catalog is a factor after a numeric literal.
    /// Typed text and pasted source still use the ordinary parser.
    pub fn insert_unit(&mut self, symbol: &str) {
        self.take_selection();
        self.clamp_cursor();
        let offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        let (left, right) = slot.items.split_at(offset);
        let token_char = |item: &MathItem| matches!(item, MathItem::Char(c) if c.is_alphanumeric() || matches!(c, '_' | '.'));
        if !right.first().is_some_and(token_char) {
            let mut end = left.len();
            while end > 0 && matches!(left[end-1], MathItem::Char(c) if c.is_whitespace()) {
                end -= 1;
            }
            let mut start = end;
            while start > 0 && token_char(&left[start - 1]) {
                start -= 1;
            }
            let token: String = left[start..end]
                .iter()
                .filter_map(|item| match item {
                    MathItem::Char(c) => Some(*c),
                    _ => None,
                })
                .collect();
            if token.contains(|c: char| c.is_ascii_digit()) && token.parse::<f64>().is_ok() {
                self.insert_raw("*");
            }
        }
        self.insert_raw(symbol);
    }

    pub fn insert_raw(&mut self, text: &str) {
        self.take_selection();
        self.clamp_cursor();
        let mut offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        for c in text.chars() {
            slot.items.insert(offset, MathItem::Char(c));
            offset += 1;
        }
        self.cursor.offset = offset;
    }

    pub fn insert_char(&mut self, c: char) {
        self.clamp_cursor();
        match c {
            '/' => {
                self.insert_fraction();
                return;
            }
            '^' => {
                self.insert_power();
                return;
            }
            '[' => {
                self.insert_subscript(SubscriptKind::Index);
                return;
            }
            '(' if self.has_selection() => {
                let items = self.take_selection().unwrap_or_default();
                self.paste(MathSlot {
                    items: std::iter::once(MathItem::Char('('))
                        .chain(items)
                        .chain(std::iter::once(MathItem::Char(')')))
                        .collect(),
                });
                return;
            }
            '|' if self.has_selection() => {
                self.insert_abs();
                return;
            }
            '.' if !self.has_selection() => {
                if self.try_convert_literal_sub_to_range() {
                    return;
                }
                if self.preceded_by_identifier_for_literal_sub() {
                    self.insert_subscript(SubscriptKind::Literal);
                    return;
                }
            }
            _ => {}
        }
        self.take_selection();
        let offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        slot.items.insert(offset, MathItem::Char(c));
        self.cursor.offset = offset + 1;
    }

    fn try_convert_literal_sub_to_range(&mut self) -> bool {
        let Some(&(parent_idx, SlotPart::Second)) = self.cursor.path.last() else {
            return false;
        };
        let parent_path = self.cursor.path[..self.cursor.path.len() - 1].to_vec();
        let is_empty_literal = self
            .slot_at(&parent_path)
            .and_then(|s| s.items.get(parent_idx))
            .is_some_and(|item| {
                matches!(
                    item,
                    MathItem::Subscript {
                        sub,
                        kind: SubscriptKind::Literal,
                        ..
                    } if sub.is_empty()
                )
            });
        if !is_empty_literal {
            return false;
        }
        let parent_slot = self.slot_at_mut(&parent_path).expect("parent exists");
        let removed = parent_slot.items.remove(parent_idx);
        let MathItem::Subscript { base, .. } = removed else {
            unreachable!();
        };
        let count = base.items.len();
        let mut insert_at = parent_idx;
        for item in base.items {
            parent_slot.items.insert(insert_at, item);
            insert_at += 1;
        }
        parent_slot.items.insert(insert_at, MathItem::Char('.'));
        parent_slot.items.insert(insert_at + 1, MathItem::Char('.'));
        self.cursor.path = parent_path;
        self.cursor.offset = parent_idx + count + 2;
        true
    }

    fn preceded_by_identifier_for_literal_sub(&self) -> bool {
        if self.cursor.offset == 0 {
            return false;
        }
        let Some(slot) = self.slot_at(&self.cursor.path) else {
            return false;
        };
        let mut i = self.cursor.offset;
        let mut saw_alpha = false;
        while i > 0 {
            match slot.items[i - 1] {
                MathItem::Char(ch) if ch.is_alphabetic() || ch == '_' => {
                    saw_alpha = true;
                    i -= 1;
                }
                MathItem::Char(ch) if ch.is_ascii_digit() => {
                    i -= 1;
                }
                _ => break,
            }
        }
        saw_alpha
    }

    pub fn insert_fraction(&mut self) {
        self.clamp_cursor();
        let selected = self.take_selection();
        let mut offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        let num_items = selected.unwrap_or_else(|| take_preceding_atom(slot, &mut offset, true));
        let enter_part = if num_items.is_empty() {
            SlotPart::First
        } else {
            SlotPart::Second
        };
        slot.items.insert(
            offset,
            MathItem::Fraction {
                num: MathSlot { items: num_items },
                den: MathSlot::default(),
            },
        );
        self.cursor.path.push((offset, enter_part));
        self.cursor.offset = 0;
    }

    pub fn insert_power(&mut self) {
        self.clamp_cursor();
        let selected = self.take_selection();
        let mut offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        let base_items = selected.unwrap_or_else(|| take_preceding_atom(slot, &mut offset, false));
        let enter_part = if base_items.is_empty() {
            SlotPart::First
        } else {
            SlotPart::Second
        };
        slot.items.insert(
            offset,
            MathItem::Power {
                base: MathSlot { items: base_items },
                exp: MathSlot::default(),
            },
        );
        self.cursor.path.push((offset, enter_part));
        self.cursor.offset = 0;
    }

    pub fn insert_subscript(&mut self, kind: SubscriptKind) {
        self.clamp_cursor();
        let selected = self.take_selection();
        let mut offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        let base_items = selected.unwrap_or_else(|| take_preceding_atom(slot, &mut offset, false));
        let enter_part = if base_items.is_empty() {
            SlotPart::First
        } else {
            SlotPart::Second
        };
        slot.items.insert(
            offset,
            MathItem::Subscript {
                base: MathSlot { items: base_items },
                sub: MathSlot::default(),
                kind,
            },
        );
        self.cursor.path.push((offset, enter_part));
        self.cursor.offset = 0;
    }

    pub fn insert_sqrt(&mut self) {
        self.clamp_cursor();
        let items = self.take_selection().unwrap_or_default();
        let len = items.len();
        let offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        slot.items
            .insert(offset, MathItem::Sqrt(MathSlot { items }));
        self.cursor.path.push((offset, SlotPart::First));
        self.cursor.offset = len;
    }

    pub fn insert_matrix(&mut self, rows: usize, cols: usize) {
        self.take_selection();
        let rows = rows.clamp(1, 8);
        let cols = cols.clamp(1, 8);
        self.clamp_cursor();
        let offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        let cells = vec![MathSlot::default(); rows * cols];
        slot.items
            .insert(offset, MathItem::Matrix { rows, cols, cells });
        self.cursor.path.push((offset, SlotPart::Cell(0)));
        self.cursor.offset = 0;
    }

    pub fn insert_abs(&mut self) {
        self.clamp_cursor();
        let items = self.take_selection().unwrap_or_default();
        let len = items.len();
        let offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        slot.items.insert(offset, MathItem::Abs(MathSlot { items }));
        self.cursor.path.push((offset, SlotPart::First));
        self.cursor.offset = len;
    }

    pub fn insert_big_op(&mut self, kind: BigOpKind) {
        self.take_selection();
        self.clamp_cursor();
        let offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        slot.items.insert(
            offset,
            MathItem::BigOp {
                kind,
                lower: MathSlot::default(),
                upper: MathSlot::default(),
                func: MathSlot::default(),
            },
        );
        self.cursor.path.push((offset, SlotPart::First));
        self.cursor.offset = 0;
    }

    pub fn insert_derivative(&mut self) {
        self.take_selection();
        self.clamp_cursor();
        let offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        slot.items.insert(
            offset,
            MathItem::Derivative {
                func: MathSlot::default(),
                point: MathSlot::default(),
            },
        );
        self.cursor.path.push((offset, SlotPart::First));
        self.cursor.offset = 0;
    }

    pub fn insert_program(&mut self, line_count: usize) {
        self.take_selection();
        self.clamp_cursor();
        let count = line_count.clamp(1, 32);
        let offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        slot.items.insert(
            offset,
            MathItem::Program {
                lines: vec![MathSlot::default(); count],
            },
        );
        self.cursor.path.push((offset, SlotPart::Cell(0)));
        self.cursor.offset = 0;
    }

    pub fn add_program_line(&mut self) {
        self.clear_selection();
        self.clamp_cursor();
        for depth in (0..self.cursor.path.len()).rev() {
            let (item_idx, part) = self.cursor.path[depth];
            let SlotPart::Cell(line_idx) = part else {
                continue;
            };
            let parent_path = self.cursor.path[..depth].to_vec();
            let is_prog = self
                .slot_at(&parent_path)
                .and_then(|s| s.items.get(item_idx))
                .is_some_and(|it| matches!(it, MathItem::Program { .. }));
            if is_prog {
                if let Some(MathItem::Program { lines }) = self
                    .slot_at_mut(&parent_path)
                    .and_then(|s| s.items.get_mut(item_idx))
                {
                    if lines.len() < 32 {
                        let next = (line_idx + 1).min(lines.len());
                        lines.insert(next, MathSlot::default());
                        self.cursor.path.truncate(depth);
                        self.cursor.path.push((item_idx, SlotPart::Cell(next)));
                        self.cursor.offset = 0;
                    }
                }
                return;
            }
        }
        self.insert_program(2);
    }

    pub fn insert_program_command(&mut self, command: ProgramCommand) {
        self.take_selection();
        self.clamp_cursor();
        let offset = self.cursor.offset;
        self.current_slot_mut().items.insert(
            offset,
            MathItem::ProgramCommand {
                command,
                args: vec![MathSlot::default(); command.arg_count()],
            },
        );
        self.cursor.path.push((offset, SlotPart::Cell(0)));
        self.cursor.offset = 0;
    }

    pub fn insert_call_template(&mut self, name: &str) {
        self.take_selection();
        self.clamp_cursor();
        let mut offset = self.cursor.offset;
        let slot = self.current_slot_mut();
        for c in name.chars() {
            slot.items.insert(offset, MathItem::Char(c));
            offset += 1;
        }
        slot.items.insert(offset, MathItem::Char('('));
        slot.items.insert(offset + 1, MathItem::Char(')'));
        self.cursor.offset = offset + 1;
    }

    pub fn move_left(&mut self) {
        self.clamp_cursor();
        if self.cursor.offset > 0 {
            let prev_idx = self.cursor.offset - 1;
            let last_part = self
                .slot_at(&self.cursor.path)
                .and_then(|s| s.items.get(prev_idx))
                .and_then(MathItem::last_part);
            if let Some(part) = last_part {
                self.cursor.path.push((prev_idx, part));
                self.cursor.offset = self.slot_at(&self.cursor.path).map_or(0, |s| s.items.len());
            } else {
                self.cursor.offset -= 1;
            }
            return;
        }
        if let Some((parent_idx, part)) = self.cursor.path.pop() {
            let prev = self
                .slot_at(&self.cursor.path)
                .and_then(|s| s.items.get(parent_idx))
                .and_then(|item| item.prev_part(part));
            if let Some(prev_part) = prev {
                self.cursor.path.push((parent_idx, prev_part));
                self.cursor.offset = self.slot_at(&self.cursor.path).map_or(0, |s| s.items.len());
            } else {
                self.cursor.offset = parent_idx;
            }
        }
    }

    pub fn move_right(&mut self) {
        self.clamp_cursor();
        let len = self.slot_at(&self.cursor.path).map_or(0, |s| s.items.len());
        if self.cursor.offset < len {
            let idx = self.cursor.offset;
            let first_part = self
                .slot_at(&self.cursor.path)
                .and_then(|s| s.items.get(idx))
                .and_then(MathItem::first_part);
            if let Some(part) = first_part {
                self.cursor.path.push((idx, part));
                self.cursor.offset = 0;
            } else {
                self.cursor.offset += 1;
            }
            return;
        }
        if let Some((parent_idx, part)) = self.cursor.path.pop() {
            let next = self
                .slot_at(&self.cursor.path)
                .and_then(|s| s.items.get(parent_idx))
                .and_then(|item| item.next_part(part));
            if let Some(next_part) = next {
                self.cursor.path.push((parent_idx, next_part));
                self.cursor.offset = 0;
            } else {
                self.cursor.offset = parent_idx + 1;
            }
        }
    }

    pub fn move_up(&mut self) {
        self.clamp_cursor();
        self.move_vertical(true);
    }

    pub fn move_down(&mut self) {
        self.clamp_cursor();
        self.move_vertical(false);
    }

    fn move_vertical(&mut self, up: bool) {
        for depth in (0..self.cursor.path.len()).rev() {
            let (item_idx, part) = self.cursor.path[depth];
            let parent_path = &self.cursor.path[..depth];
            let Some(item) = self
                .slot_at(parent_path)
                .and_then(|s| s.items.get(item_idx))
            else {
                continue;
            };
            let target = match (item, part, up) {
                (MathItem::Fraction { .. }, SlotPart::Second, true) => Some(SlotPart::First),
                (MathItem::Fraction { .. }, SlotPart::First, false) => Some(SlotPart::Second),
                (MathItem::Power { .. }, SlotPart::First, true) => Some(SlotPart::Second),
                (MathItem::Power { .. }, SlotPart::Second, false) => Some(SlotPart::First),
                (MathItem::Subscript { .. }, SlotPart::First, false) => Some(SlotPart::Second),
                (MathItem::Subscript { .. }, SlotPart::Second, true) => Some(SlotPart::First),
                (MathItem::Matrix { cols, .. }, SlotPart::Cell(idx), true) => {
                    let row = idx / *cols;
                    let col = idx % *cols;
                    (row > 0).then(|| SlotPart::Cell((row - 1) * *cols + col))
                }
                (MathItem::Matrix { rows, cols, .. }, SlotPart::Cell(idx), false) => {
                    let row = idx / *cols;
                    let col = idx % *cols;
                    (row + 1 < *rows).then(|| SlotPart::Cell((row + 1) * *cols + col))
                }
                (MathItem::BigOp { .. }, SlotPart::First, true) => Some(SlotPart::Second),
                (MathItem::BigOp { .. }, SlotPart::Second, false) => Some(SlotPart::First),
                (MathItem::BigOp { .. }, SlotPart::Third, true) => Some(SlotPart::Second),
                (MathItem::BigOp { .. }, SlotPart::Third, false) => Some(SlotPart::First),
                (MathItem::Program { .. }, SlotPart::Cell(idx), true) => {
                    (idx > 0).then(|| SlotPart::Cell(idx - 1))
                }
                (MathItem::Program { lines }, SlotPart::Cell(idx), false) => {
                    (idx + 1 < lines.len()).then(|| SlotPart::Cell(idx + 1))
                }
                _ => None,
            };
            if let Some(target_part) = target {
                self.cursor.path.truncate(depth);
                self.cursor.path.push((item_idx, target_part));
                let target_len = self.slot_at(&self.cursor.path).map_or(0, |s| s.items.len());
                self.cursor.offset = self.cursor.offset.min(target_len);
                return;
            }
        }
    }

    pub fn move_next_slot(&mut self, reverse: bool) {
        self.clear_selection();
        self.clamp_cursor();
        let Some((parent_idx, part)) = self.cursor.path.pop() else {
            return;
        };
        let target = self
            .slot_at(&self.cursor.path)
            .and_then(|s| s.items.get(parent_idx))
            .and_then(|item| {
                if reverse {
                    item.prev_part(part)
                } else {
                    item.next_part(part)
                }
            });
        if let Some(next_part) = target {
            self.cursor.path.push((parent_idx, next_part));
            self.cursor.offset = if reverse {
                self.slot_at(&self.cursor.path).map_or(0, |s| s.items.len())
            } else {
                0
            };
        } else {
            self.cursor.offset = if reverse { parent_idx } else { parent_idx + 1 };
        }
    }

    pub fn backspace(&mut self) {
        if self.delete_selection() {
            return;
        }
        self.clamp_cursor();
        if self.cursor.offset > 0 {
            let prev_idx = self.cursor.offset - 1;
            let (is_struct, is_empty, last_part) = self
                .slot_at(&self.cursor.path)
                .and_then(|s| s.items.get(prev_idx))
                .map_or((false, false, None), |item| {
                    (
                        item.is_structural(),
                        item.is_empty_structure(),
                        item.last_part(),
                    )
                });
            if !is_struct || is_empty {
                let slot = self.current_slot_mut();
                slot.items.remove(prev_idx);
                self.cursor.offset = prev_idx;
            } else if let Some(part) = last_part {
                self.cursor.path.push((prev_idx, part));
                self.cursor.offset = self.slot_at(&self.cursor.path).map_or(0, |s| s.items.len());
            }
            return;
        }
        let Some(&(parent_idx, part)) = self.cursor.path.last() else {
            return;
        };
        let parent_path = self.cursor.path[..self.cursor.path.len() - 1].to_vec();
        let current_empty = self
            .slot_at(&self.cursor.path)
            .is_some_and(MathSlot::is_empty);
        if !current_empty {
            self.move_left();
            return;
        }
        let is_program = self
            .slot_at(&parent_path)
            .and_then(|s| s.items.get(parent_idx))
            .is_some_and(|item| matches!(item, MathItem::Program { .. }));
        if is_program {
            if let SlotPart::Cell(line_idx) = part {
                let parent_slot = self.slot_at_mut(&parent_path).expect("parent exists");
                if let Some(MathItem::Program { lines }) = parent_slot.items.get_mut(parent_idx) {
                    if lines.len() > 1 {
                        lines.remove(line_idx);
                        let target_line = line_idx.saturating_sub(1).min(lines.len() - 1);
                        let target_len = lines[target_line].items.len();
                        self.cursor.path = parent_path;
                        self.cursor
                            .path
                            .push((parent_idx, SlotPart::Cell(target_line)));
                        self.cursor.offset = target_len;
                        return;
                    }
                }
                parent_slot.items.remove(parent_idx);
                self.cursor.path = parent_path;
                self.cursor.offset = parent_idx;
                return;
            }
        }
        let is_multi_slot = self
            .slot_at(&parent_path)
            .and_then(|s| s.items.get(parent_idx))
            .is_some_and(|item| {
                matches!(
                    item,
                    MathItem::Matrix { .. }
                        | MathItem::BigOp { .. }
                        | MathItem::Derivative { .. }
                        | MathItem::ProgramCommand { .. }
                )
            });
        if is_multi_slot {
            let all_empty = self
                .slot_at(&parent_path)
                .and_then(|s| s.items.get(parent_idx))
                .is_some_and(MathItem::is_empty_structure);
            if all_empty {
                let parent_slot = self.slot_at_mut(&parent_path).expect("parent exists");
                parent_slot.items.remove(parent_idx);
                self.cursor.path = parent_path;
                self.cursor.offset = parent_idx;
            } else {
                self.move_left();
            }
            return;
        }
        let parent_slot = self.slot_at_mut(&parent_path).expect("parent exists");
        let removed = parent_slot.items.remove(parent_idx);
        let survivor = match (removed, part) {
            (MathItem::Fraction { num, .. }, SlotPart::Second)
            | (MathItem::Power { base: num, .. }, SlotPart::Second)
            | (MathItem::Subscript { base: num, .. }, SlotPart::Second) => num,
            (MathItem::Fraction { den, .. }, SlotPart::First)
            | (MathItem::Power { exp: den, .. }, SlotPart::First)
            | (MathItem::Subscript { sub: den, .. }, SlotPart::First) => den,
            (MathItem::Sqrt(inner) | MathItem::Abs(inner), SlotPart::First) => inner,
            _ => MathSlot::default(),
        };
        let count = survivor.items.len();
        for (i, item) in survivor.items.into_iter().enumerate() {
            parent_slot.items.insert(parent_idx + i, item);
        }
        self.cursor.path = parent_path;
        self.cursor.offset = parent_idx + count;
    }

    pub fn delete(&mut self) {
        if self.delete_selection() {
            return;
        }
        self.clamp_cursor();
        let len = self.slot_at(&self.cursor.path).map_or(0, |s| s.items.len());
        if self.cursor.offset < len {
            let idx = self.cursor.offset;
            let (is_struct, is_empty, first_part) = self
                .slot_at(&self.cursor.path)
                .and_then(|s| s.items.get(idx))
                .map_or((false, false, None), |item| {
                    (
                        item.is_structural(),
                        item.is_empty_structure(),
                        item.first_part(),
                    )
                });
            if !is_struct || is_empty {
                let slot = self.current_slot_mut();
                slot.items.remove(idx);
            } else if let Some(part) = first_part {
                self.cursor.path.push((idx, part));
                self.cursor.offset = 0;
            }
        }
    }
}

fn take_preceding_atom(
    slot: &mut MathSlot,
    offset: &mut usize,
    unwrap_parens: bool,
) -> Vec<MathItem> {
    if *offset == 0 {
        return Vec::new();
    }
    let last = *offset - 1;
    if slot.items[last].is_structural() {
        *offset -= 1;
        return vec![slot.items.remove(last)];
    }
    if matches!(slot.items[last], MathItem::Char(')')) {
        let mut depth = 0i32;
        let mut start = None;
        for i in (0..=last).rev() {
            match slot.items[i] {
                MathItem::Char(')') => depth += 1,
                MathItem::Char('(') => {
                    depth -= 1;
                    if depth == 0 {
                        start = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(open_idx) = start {
            let mut fn_start = open_idx;
            while fn_start > 0 {
                match slot.items[fn_start - 1] {
                    MathItem::Char(c) if c.is_alphanumeric() || c == '_' => fn_start -= 1,
                    _ => break,
                }
            }
            let drained: Vec<_> = slot.items.drain(fn_start..*offset).collect();
            *offset = fn_start;
            if unwrap_parens && fn_start == open_idx && drained.len() >= 2 {
                return drained[1..drained.len() - 1].to_vec();
            }
            return drained;
        }
    }
    if matches!(
        slot.items[last],
        MathItem::Char(c) if c.is_alphanumeric() || c == '_' || c == '.'
    ) {
        let mut start = last;
        while start > 0 {
            match slot.items[start - 1] {
                MathItem::Char('.') if matches!(slot.items[start], MathItem::Char('.')) => {
                    break;
                }
                MathItem::Char(c) if c.is_alphanumeric() || c == '_' || c == '.' => {
                    start -= 1;
                }
                _ => break,
            }
        }
        let drained: Vec<_> = slot.items.drain(start..*offset).collect();
        *offset = start;
        return drained;
    }
    Vec::new()
}

// --- Parser from textual formula source into 2D MathSlot ---

pub fn parse_source_to_slot(source: &str) -> MathSlot {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return MathSlot::default();
    }
    for (delim, rendered) in [(":=", " := "), ("===", " === "), ("≡", " === ")] {
        if let Some((lhs, rhs)) = split_top_level(trimmed, delim) {
            let mut items = parse_expr_slot(lhs.trim()).items;
            items.extend(rendered.chars().map(MathItem::Char));
            let (body, has_eq) = strip_trailing_eq(rhs.trim());
            items.extend(parse_expr_slot(body).items);
            if has_eq {
                items.extend(" =".chars().map(MathItem::Char));
            }
            return MathSlot { items };
        }
    }
    if let Some(body) = trimmed
        .strip_suffix("->")
        .or_else(|| trimmed.strip_suffix('→'))
    {
        let mut items = parse_expr_slot(body.trim()).items;
        items.extend(" ->".chars().map(MathItem::Char));
        return MathSlot { items };
    }
    let (body, has_eq) = strip_trailing_eq(trimmed);
    let mut items = parse_expr_slot(body).items;
    if has_eq {
        items.extend(" =".chars().map(MathItem::Char));
    }
    MathSlot { items }
}

fn strip_trailing_eq(s: &str) -> (&str, bool) {
    if let Some(rest) = s.strip_suffix('=') {
        if !rest.ends_with(['=', '!', '<', '>', ':']) {
            return (rest.trim_end(), true);
        }
    }
    (s, false)
}

fn split_top_level<'a>(s: &'a str, delim: &str) -> Option<(&'a str, &'a str)> {
    let mut paren = 0i32;
    let mut bracket = 0i32;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => paren += 1,
            ')' => paren -= 1,
            '[' => bracket += 1,
            ']' => bracket -= 1,
            _ => {}
        }
        if paren == 0 && bracket == 0 && s[idx..].starts_with(delim) {
            return Some((&s[..idx], &s[idx + delim.len()..]));
        }
    }
    None
}

fn parse_expr_slot(source: &str) -> MathSlot {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return MathSlot::default();
    }
    let mut p = SourceParser {
        chars: trimmed.chars().collect(),
        pos: 0,
    };
    let parsed = p.parse_additive();
    p.skip_ws();
    if p.peek().is_some() {
        return MathSlot::from_chars(trimmed);
    }
    parsed
}

struct SourceParser {
    chars: Vec<char>,
    pos: usize,
}

impl SourceParser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_next(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos += 1;
        }
    }

    fn parse_additive(&mut self) -> MathSlot {
        let mut items = self.parse_multiplicative().items;
        loop {
            self.skip_ws();
            let Some(op) = self.peek() else { break };
            if matches!(op, ')' | ']' | ',' | ';') {
                break;
            }
            if op == '.' && self.peek_next() == Some('.') {
                self.pos += 2;
                items.push(MathItem::Char('.'));
                items.push(MathItem::Char('.'));
                items.extend(self.parse_multiplicative().items);
                continue;
            }
            if op == '<' && self.peek_next() == Some('-') {
                self.pos += 2;
                items.extend(" <- ".chars().map(MathItem::Char));
                items.extend(self.parse_multiplicative().items);
                continue;
            }
            if op == '←' {
                self.pos += 1;
                items.extend(" <- ".chars().map(MathItem::Char));
                items.extend(self.parse_multiplicative().items);
                continue;
            }
            if matches!(
                op,
                '+' | '-' | '−' | '<' | '>' | '=' | '!' | '≠' | '≤' | '≥'
            ) {
                self.pos += 1;
                items.push(MathItem::Char(' '));
                items.push(MathItem::Char(op));
                if matches!(op, '<' | '>' | '=' | '!') && self.peek() == Some('=') {
                    self.pos += 1;
                    items.push(MathItem::Char('='));
                }
                items.push(MathItem::Char(' '));
                items.extend(self.parse_multiplicative().items);
            } else {
                break;
            }
        }
        MathSlot { items }
    }

    fn parse_multiplicative(&mut self) -> MathSlot {
        let mut left = self.parse_power();
        loop {
            self.skip_ws();
            let Some(op) = self.peek() else { break };
            if matches!(op, '/' | '÷') {
                self.pos += 1;
                let right = self.parse_power();
                left = MathSlot {
                    items: vec![MathItem::Fraction {
                        num: unwrap_slot_parens(left),
                        den: unwrap_slot_parens(right),
                    }],
                };
            } else if matches!(op, '*' | '·' | '×') {
                self.pos += 1;
                left.items.push(MathItem::Char(' '));
                left.items.push(MathItem::Char(op));
                left.items.push(MathItem::Char(' '));
                left.items.extend(self.parse_power().items);
            } else {
                break;
            }
        }
        left
    }

    fn parse_power(&mut self) -> MathSlot {
        let base = self.parse_unary();
        self.skip_ws();
        if self.peek() == Some('^') {
            self.pos += 1;
            let exp = self.parse_power();
            return MathSlot {
                items: vec![MathItem::Power {
                    base,
                    exp: unwrap_slot_parens(exp),
                }],
            };
        }
        base
    }

    fn parse_unary(&mut self) -> MathSlot {
        self.skip_ws();
        if matches!(self.peek(), Some('-' | '−' | '+')) {
            let sign = self.chars[self.pos];
            self.pos += 1;
            let mut rest = self.parse_unary();
            rest.items.insert(0, MathItem::Char(sign));
            return rest;
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> MathSlot {
        let mut node = self.parse_primary();
        loop {
            self.skip_ws();
            match self.peek() {
                Some('[') => {
                    self.pos += 1;
                    let sub = self.parse_bracket_contents();
                    node = MathSlot {
                        items: vec![MathItem::Subscript {
                            base: node,
                            sub,
                            kind: SubscriptKind::Index,
                        }],
                    };
                }
                Some('(')
                    if !node.is_empty()
                        && !matches!(node.items.last(), Some(MathItem::Char('('))) =>
                {
                    let fname = node.to_source();
                    let fname = fname.trim();
                    self.pos += 1;
                    match fname {
                        "sqrt" => {
                            let inner = self.parse_additive();
                            self.skip_ws();
                            if self.peek() == Some(')') {
                                self.pos += 1;
                            }
                            node = MathSlot {
                                items: vec![MathItem::Sqrt(unwrap_slot_parens(inner))],
                            };
                        }
                        "abs" => {
                            let inner = self.parse_additive();
                            self.skip_ws();
                            if self.peek() == Some(')') {
                                self.pos += 1;
                            }
                            node = MathSlot {
                                items: vec![MathItem::Abs(unwrap_slot_parens(inner))],
                            };
                        }
                        "integ" | "isum" | "iprod" => {
                            let saved = self.pos;
                            let args = self.parse_arg_list(',');
                            if args.len() == 3 {
                                let kind = match fname {
                                    "integ" => BigOpKind::Integral,
                                    "isum" => BigOpKind::Sum,
                                    _ => BigOpKind::Product,
                                };
                                let mut iter = args.into_iter();
                                let func = unwrap_slot_parens(iter.next().unwrap());
                                let lower = unwrap_slot_parens(iter.next().unwrap());
                                let upper = unwrap_slot_parens(iter.next().unwrap());
                                node = MathSlot {
                                    items: vec![MathItem::BigOp {
                                        kind,
                                        lower,
                                        upper,
                                        func,
                                    }],
                                };
                            } else {
                                self.pos = saved;
                                node.items.push(MathItem::Char('('));
                                self.parse_delimited_into(')', &mut node.items);
                            }
                        }
                        "diff" => {
                            let saved = self.pos;
                            let args = self.parse_arg_list(',');
                            if args.len() == 2 {
                                let mut iter = args.into_iter();
                                let func = unwrap_slot_parens(iter.next().unwrap());
                                let point = unwrap_slot_parens(iter.next().unwrap());
                                node = MathSlot {
                                    items: vec![MathItem::Derivative { func, point }],
                                };
                            } else {
                                self.pos = saved;
                                node.items.push(MathItem::Char('('));
                                self.parse_delimited_into(')', &mut node.items);
                            }
                        }
                        "if" | "for" | "while" | "return" => {
                            let saved = self.pos;
                            let args = self.parse_arg_list(',');
                            if let Some(command) = ProgramCommand::from_call(fname, args.len()) {
                                node.items = vec![MathItem::ProgramCommand { command, args }];
                            } else {
                                self.pos = saved;
                                node.items.push(MathItem::Char('('));
                                self.parse_delimited_into(')', &mut node.items);
                            }
                        }
                        "prog" => {
                            let lines = self.parse_arg_list(';');
                            let lines = if lines.is_empty() {
                                vec![MathSlot::default()]
                            } else {
                                lines
                            };
                            node = MathSlot {
                                items: vec![MathItem::Program { lines }],
                            };
                        }
                        _ => {
                            node.items.push(MathItem::Char('('));
                            self.parse_delimited_into(')', &mut node.items);
                        }
                    }
                }
                _ => break,
            }
        }
        node
    }

    fn parse_bracket_contents(&mut self) -> MathSlot {
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            if self.peek().is_none() || self.peek() == Some(']') {
                if self.peek() == Some(']') {
                    self.pos += 1;
                }
                break;
            }
            items.extend(self.parse_additive().items);
            self.skip_ws();
            if matches!(self.peek(), Some(',' | ';')) {
                let sep = self.chars[self.pos];
                self.pos += 1;
                items.push(MathItem::Char(sep));
                items.push(MathItem::Char(' '));
            } else {
                if self.peek() == Some(']') {
                    self.pos += 1;
                }
                break;
            }
        }
        MathSlot { items }
    }

    fn parse_matrix_literal(&mut self) -> MathSlot {
        let start = self.pos - 1;
        let mut rows: Vec<Vec<MathSlot>> = Vec::new();
        let mut current_row: Vec<MathSlot> = Vec::new();
        loop {
            self.skip_ws();
            if self.peek().is_none() || self.peek() == Some(']') {
                if self.peek() == Some(']') {
                    self.pos += 1;
                }
                break;
            }
            current_row.push(self.parse_additive());
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.pos += 1;
                }
                Some(';') => {
                    self.pos += 1;
                    rows.push(std::mem::take(&mut current_row));
                }
                Some(']') => {
                    self.pos += 1;
                    break;
                }
                _ => break,
            }
        }
        if !current_row.is_empty() {
            rows.push(current_row);
        }
        let cols = rows.first().map_or(0, Vec::len);
        let row_count = rows.len();
        if row_count > 0
            && cols > 0
            && rows.iter().all(|r| r.len() == cols)
            && row_count * cols <= MAX_EDITABLE_MATRIX_CELLS
        {
            let cells = rows.into_iter().flatten().collect();
            return MathSlot {
                items: vec![MathItem::Matrix {
                    rows: row_count,
                    cols,
                    cells,
                }],
            };
        }
        MathSlot {
            items: self.chars[start..self.pos]
                .iter()
                .copied()
                .map(MathItem::Char)
                .collect(),
        }
    }

    fn parse_arg_list(&mut self, sep: char) -> Vec<MathSlot> {
        let mut args = Vec::new();
        loop {
            self.skip_ws();
            if self.peek().is_none() {
                break;
            }
            if self.peek() == Some(')') {
                self.pos += 1;
                break;
            }
            args.push(self.parse_additive());
            self.skip_ws();
            if self.peek() == Some(sep) {
                self.pos += 1;
            } else if self.peek() == Some(')') {
                self.pos += 1;
                break;
            } else {
                break;
            }
        }
        args
    }

    fn parse_delimited_into(&mut self, close: char, out: &mut Vec<MathItem>) {
        loop {
            self.skip_ws();
            if self.peek().is_none() {
                break;
            }
            if self.peek() == Some(close) {
                self.pos += 1;
                out.push(MathItem::Char(close));
                break;
            }
            out.extend(self.parse_additive().items);
            self.skip_ws();
            if matches!(self.peek(), Some(',' | ';')) {
                let sep = self.chars[self.pos];
                self.pos += 1;
                out.push(MathItem::Char(sep));
                out.push(MathItem::Char(' '));
            } else if self.peek() == Some(close) {
                self.pos += 1;
                out.push(MathItem::Char(close));
                break;
            } else {
                break;
            }
        }
    }

    fn parse_primary(&mut self) -> MathSlot {
        self.skip_ws();
        let Some(ch) = self.peek() else {
            return MathSlot::default();
        };
        if ch == '(' {
            self.pos += 1;
            let mut items = vec![MathItem::Char('(')];
            self.parse_delimited_into(')', &mut items);
            return MathSlot { items };
        }
        if ch == '[' {
            self.pos += 1;
            return self.parse_matrix_literal();
        }
        if ch.is_ascii_digit()
            || (ch == '.' && self.peek_next().is_some_and(|c| c.is_ascii_digit()))
        {
            let mut items = Vec::new();
            while let Some(c) = self.peek() {
                if c == '.' && self.peek_next() == Some('.') {
                    break;
                }
                if c.is_ascii_digit() || c == '.' {
                    items.push(MathItem::Char(c));
                    self.pos += 1;
                } else if matches!(c, 'e' | 'E')
                    && self
                        .peek_next()
                        .is_some_and(|n| n.is_ascii_digit() || matches!(n, '+' | '-'))
                {
                    items.push(MathItem::Char(c));
                    self.pos += 1;
                    if matches!(self.peek(), Some('+' | '-')) {
                        items.push(MathItem::Char(self.chars[self.pos]));
                        self.pos += 1;
                    }
                } else if c == 'i'
                    && !self
                        .peek_next()
                        .is_some_and(|n| n.is_alphanumeric() || n == '_')
                {
                    items.push(MathItem::Char(c));
                    self.pos += 1;
                    break;
                } else {
                    break;
                }
            }
            return MathSlot { items };
        }
        if ch.is_alphabetic() || ch == '_' {
            let mut name = Vec::new();
            while let Some(c) = self.peek() {
                if c.is_alphanumeric() || c == '_' {
                    name.push(MathItem::Char(c));
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.peek() == Some('.') && self.peek_next() != Some('.') {
                let save = self.pos;
                self.pos += 1;
                let mut sub = Vec::new();
                while let Some(c) = self.peek() {
                    if c.is_alphanumeric() || c == '_' {
                        sub.push(MathItem::Char(c));
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                if !sub.is_empty() {
                    return MathSlot {
                        items: vec![MathItem::Subscript {
                            base: MathSlot { items: name },
                            sub: MathSlot { items: sub },
                            kind: SubscriptKind::Literal,
                        }],
                    };
                }
                self.pos = save;
            }
            return MathSlot { items: name };
        }
        self.pos += 1;
        MathSlot {
            items: vec![MathItem::Char(ch)],
        }
    }
}

fn unwrap_slot_parens(slot: MathSlot) -> MathSlot {
    if slot.items.len() >= 2
        && matches!(slot.items.first(), Some(MathItem::Char('(')))
        && matches!(slot.items.last(), Some(MathItem::Char(')')))
    {
        let mut depth = 0i32;
        let mut wraps_all = true;
        for (i, item) in slot.items.iter().enumerate() {
            match item {
                MathItem::Char('(') => depth += 1,
                MathItem::Char(')') => {
                    depth -= 1;
                    if depth == 0 && i + 1 < slot.items.len() {
                        wraps_all = false;
                        break;
                    }
                }
                _ => {}
            }
        }
        if wraps_all && depth == 0 {
            return MathSlot {
                items: slot.items[1..slot.items.len() - 1].to_vec(),
            };
        }
    }
    slot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_row_and_column_edits_keep_cells_and_undo_the_shape() {
        let mut editor = MathEditor::from_source("[1, 2; 3, sqrt(16)]");
        let original = editor.root.clone();
        editor.set_cursor(vec![(0, SlotPart::Cell(0))], 1);
        assert!(editor.edit(|edit| edit.edit_matrix(MatrixEdit::InsertRow)));
        assert_eq!(editor.matrix_dimensions(), Some((3, 2)));
        assert_eq!(editor.cursor.path, vec![(0, SlotPart::Cell(2))]);
        editor.insert_text("5");
        editor.move_next_slot(false);
        editor.insert_text("6");
        assert_eq!(editor.to_source(), "[1, 2; 5, 6; 3, sqrt(16)]");

        assert!(editor.edit(|edit| edit.edit_matrix(MatrixEdit::DeleteColumn)));
        assert_eq!(editor.to_source(), "[1; 5; 3]");
        assert!(!editor.edit(|edit| edit.edit_matrix(MatrixEdit::DeleteColumn)));
        assert!(editor.undo());
        assert_eq!(editor.to_source(), "[1, 2; 5, 6; 3, sqrt(16)]");
        assert!(editor.undo());
        assert_eq!(editor.root, original);
        assert!(editor.edit(|edit| edit.edit_matrix(MatrixEdit::DeleteRow)));
        assert_eq!(editor.to_source(), "[3, sqrt(16)]");
        assert!(!editor.edit(|edit| edit.edit_matrix(MatrixEdit::DeleteRow)));

        let mut nested = MathEditor::from_source("[[1, 2], 3]");
        nested.set_cursor(vec![(0, SlotPart::Cell(0)), (0, SlotPart::Cell(0))], 1);
        assert!(nested.edit(|edit| edit.edit_matrix(MatrixEdit::InsertColumn)));
        nested.insert_text("9");
        assert_eq!(nested.to_source(), "[[1, 9, 2], 3]");
        assert!(nested.edit(|edit| edit.edit_matrix(MatrixEdit::DeleteColumn)));
        assert_eq!(nested.to_source(), "[[1, 2], 3]");
    }

    #[test]
    fn matrix_selection_copies_and_clears_only_the_rectangle() {
        let mut editor = MathEditor::from_source("[1, 2, 3; 4, 5, 6; 7, 8, 9]");
        editor.set_cursor(vec![(0, SlotPart::Cell(1))], 0);
        assert!(editor.move_matrix_selection(0, 1));
        assert!(editor.move_matrix_selection(1, 0));
        assert_eq!(editor.selected_items().unwrap().to_source(), "[2, 3; 5, 6]");
        assert!(editor.edit(MathEditor::delete));
        assert_eq!(editor.to_source(), "[1, 0, 0; 4, 0, 0; 7, 8, 9]");
        assert!(editor.undo());
        assert_eq!(editor.selected_items().unwrap().to_source(), "[2, 3; 5, 6]");
    }

    #[test]
    fn matrix_literals_beyond_the_visual_limit_keep_their_source() {
        let row = std::iter::repeat_n("12", 9).collect::<Vec<_>>().join(", ");
        let matrix = std::iter::repeat_n(row, 8).collect::<Vec<_>>().join("; ");
        let source = format!("M := [{matrix}]");
        let editor = MathEditor::from_source(&source);
        assert_eq!(editor.to_source(), source);
        assert!(!editor.root.has_2d_structures());
    }

    #[test]
    fn nested_selection_replaces_and_restores_only_the_numerator() {
        let mut editor = MathEditor::from_source("(sqrt(9) + 3) / 2 =");
        let original = editor.root.clone();
        let path = vec![(0, SlotPart::First)];
        editor.set_cursor(path.clone(), 0);
        let length = editor.slot_at(&path).unwrap().items.len();
        for _ in 0..length {
            editor.move_horizontal(false, true);
        }
        let selected = editor.selected_items().unwrap();
        assert!(matches!(selected.items[0], MathItem::Sqrt(_)));
        assert_eq!(editor.selection(), Some((path.as_slice(), 0..length)));

        assert!(editor.edit(|editor| editor.insert_text("10")));
        assert_eq!(editor.to_source(), "10 / 2 =");
        assert!(editor.undo());
        assert_eq!(editor.root, original);
        assert_eq!(editor.selected_items(), Some(selected));
        assert!(editor.redo());
        assert_eq!(editor.to_source(), "10 / 2 =");
    }

    #[test]
    fn wrapping_and_cross_slot_selection_keep_structural_items_whole() {
        let mut editor = MathEditor::from_source("a + b");
        let original = editor.to_source();
        for (wrap, expected) in [
            (
                MathEditor::insert_fraction as fn(&mut MathEditor),
                "(a + b) / 2",
            ),
            (MathEditor::insert_power, "(a + b)^2"),
        ] {
            editor.select_slot(Vec::new());
            assert!(editor.edit(|editor| {
                wrap(editor);
                editor.insert_text("2");
            }));
            assert_eq!(editor.to_source(), expected);
            assert!(editor.undo());
        }
        for (wrap, expected) in [
            (
                MathEditor::insert_sqrt as fn(&mut MathEditor),
                "sqrt(a + b)",
            ),
            (MathEditor::insert_abs, "abs(a + b)"),
            (|editor: &mut MathEditor| editor.insert_char('('), "(a + b)"),
        ] {
            editor.select_slot(Vec::new());
            assert!(editor.edit(wrap));
            assert_eq!(editor.to_source(), expected);
            assert!(editor.undo());
            assert_eq!(editor.to_source(), original);
        }

        let mut fraction = MathEditor::from_source("(sqrt(9) + 3) / 2 =");
        fraction.set_cursor(vec![(0, SlotPart::First)], 0);
        fraction.move_vertical_selection(false, true);
        assert_eq!(fraction.selection(), Some((&[][..], 0..1)));
        assert!(fraction.edit(MathEditor::delete));
        assert_eq!(fraction.to_source().trim(), "=");
    }
    use crate::editing::{export_xml, insert_region, NewRegion};
    use crate::sheet::Sheet;

    #[test]
    fn builds_nested_fraction_with_subscripts_and_power_and_navigates_with_arrows() {
        let mut ed = MathEditor::empty();
        ed.insert_text("(x.1");
        ed.move_right();
        ed.insert_char('^');
        ed.insert_text("2");
        ed.move_right();
        ed.insert_text(" + A[1");
        ed.move_right();
        ed.insert_char(')');
        ed.insert_char('/');
        ed.insert_text("1 + 1/2");
        ed.move_up();
        assert_eq!(
            ed.cursor.path,
            vec![(0, SlotPart::Second), (4, SlotPart::First)]
        );
        ed.move_up();
        assert_eq!(ed.cursor.path, vec![(0, SlotPart::First)]);
        ed.move_down();
        assert_eq!(ed.cursor.path, vec![(0, SlotPart::Second)]);
        ed.cursor.offset = ed.slot_at(&ed.cursor.path).unwrap().items.len();
        ed.move_right();
        ed.insert_text(" =");

        let source = ed.to_source();
        assert_eq!(source, "(x.1^2 + A[1]) / (1 + 1 / 2) =");

        let blank = include_str!("../examples/blank.xmcd");
        let (xml, _) = insert_region(blank, 12., 10., NewRegion::Formula("x.1 := 3")).unwrap();
        let (xml, _) = insert_region(&xml, 12., 45., NewRegion::Formula("A := [2; 5]")).unwrap();
        let (xml, id) = insert_region(&xml, 12., 85., NewRegion::Formula(&source)).unwrap();
        let exported = export_xml(&xml, true).unwrap();
        let mut sheet = Sheet::import(&exported).unwrap();
        sheet.full();
        let idx = sheet
            .regions
            .iter()
            .position(|r| r.source_id == id)
            .unwrap();
        let result = sheet.display(idx).unwrap();
        let value: f64 = result.parse().unwrap();
        assert!((value - (14.0 / 1.5)).abs() < 1e-9);
    }

    #[test]
    fn sqrt_and_matrix_grid_navigation_and_roundtrip() {
        let mut ed = MathEditor::empty();
        ed.insert_text("M := ");
        ed.insert_matrix(2, 2);
        ed.insert_text("1");
        ed.move_next_slot(false);
        ed.insert_text("2");
        ed.move_down();
        ed.insert_text("4");
        ed.move_left();
        assert_eq!(ed.to_source(), "M := [1, 2; , 4]");
        ed.move_next_slot(true);
        ed.insert_text("3");
        assert_eq!(ed.to_source(), "M := [1, 2; 3, 4]");

        let mut root_ed = MathEditor::empty();
        root_ed.insert_text("r := ");
        root_ed.insert_sqrt();
        root_ed.insert_text("a^2");
        root_ed.move_right();
        root_ed.insert_text(" + b^2");
        assert_eq!(root_ed.to_source(), "r := sqrt(a^2 + b^2)");

        let parsed = MathEditor::from_source("r := sqrt(a^2 + b^2)");
        assert!(parsed.root.has_2d_structures());
        assert_eq!(parsed.to_source(), "r := sqrt(a^2 + b^2)");

        let parsed_mat = MathEditor::from_source("M := [1, 2; 3, 4]");
        assert_eq!(parsed_mat.to_source(), "M := [1, 2; 3, 4]");
    }

    #[test]
    fn parses_source_to_2d_and_roundtrips() {
        let ed = MathEditor::from_source("Q := (a.1^2 + b[k]) / (c + d) =");
        assert!(ed.root.has_2d_structures());
        assert_eq!(ed.to_source(), "Q := (a.1^2 + b[k]) / (c + d) =");
    }

    #[test]
    fn range_operator_still_works_after_identifier() {
        let mut ed = MathEditor::empty();
        ed.insert_text("k := a..b");
        assert_eq!(ed.to_source(), "k := a..b");
    }

    #[test]
    fn backspace_unwraps_empty_fraction() {
        let mut ed = MathEditor::empty();
        ed.insert_text("a/");
        assert_eq!(ed.cursor.path, vec![(0, SlotPart::Second)]);
        ed.backspace();
        assert!(ed.cursor.path.is_empty());
        assert_eq!(ed.to_source(), "a");
    }

    #[test]
    fn parses_and_serializes_abs_big_ops_derivative_and_program_2d() {
        let mut ed = MathEditor::empty();
        ed.insert_big_op(BigOpKind::Integral);
        ed.insert_text("0");
        ed.move_up();
        ed.insert_text("3");
        ed.move_right();
        ed.insert_text("f");
        assert_eq!(ed.to_source(), "integ(f, 0, 3)");

        let parsed = parse_source_to_slot("integ(f, 0, 3) + isum(g, 1, 5) + diff(f, 2) + abs(x) =");
        assert!(parsed.has_2d_structures());
        assert_eq!(
            parsed.to_source(),
            "integ(f, 0, 3) + isum(g, 1, 5) + diff(f, 2) + abs(x) ="
        );

        let prog = parse_source_to_slot("f(n) := prog(s <- 0; v[0] <- n; return(s))");
        assert!(prog.has_2d_structures());
        assert!(prog
            .to_source()
            .contains("prog(s <- 0; v[0] <- n; return(s))"));
    }

    #[test]
    fn edits_structured_program_arguments_and_reopens_the_saved_formula() {
        let mut editor = MathEditor::empty();
        editor.insert_raw("f(x) := ");
        editor.insert_program(1);
        editor.insert_program_command(ProgramCommand::IfElse);
        editor.insert_raw("x > 0");
        editor.move_next_slot(false);
        editor.insert_program_command(ProgramCommand::Return);
        editor.insert_raw("x");
        editor.move_next_slot(false);
        editor.move_next_slot(false);
        editor.insert_program_command(ProgramCommand::Return);
        editor.insert_raw("-x");

        let source = editor.to_source();
        assert_eq!(source, "f(x) := prog(if(x > 0, return(x), return(-x)))");
        let blank = include_str!("../examples/blank.xmcd");
        let (xml, _) = insert_region(blank, 12., 10., NewRegion::Formula(&source)).unwrap();
        let (xml, id) = insert_region(&xml, 12., 90., NewRegion::Formula("f(-3) =")).unwrap();
        let exported = export_xml(&xml, true).unwrap();
        assert!(exported.contains("<ml:otherwise>"));
        let mut sheet = Sheet::import(&exported).unwrap();
        sheet.full();
        let idx = sheet
            .regions
            .iter()
            .position(|r| r.source_id == id)
            .unwrap();
        assert_eq!(sheet.display(idx).unwrap(), "3");

        let mut reopened = MathEditor::from_source(&source);
        let path = editor.cursor.path.clone();
        reopened.set_cursor(path.clone(), 2);
        assert_eq!(reopened.cursor.path, path);
        reopened.backspace();
        reopened.insert_raw("x + 1");
        assert_eq!(
            reopened.to_source(),
            "f(x) := prog(if(x > 0, return(x), return(-x + 1)))"
        );
        reopened.move_next_slot(false);
        assert_eq!(reopened.cursor.path, path[..path.len() - 1]);
        reopened.move_left();
        assert_eq!(reopened.cursor.path, path);
    }

    #[test]
    fn backspace_in_program_removes_only_empty_line_and_preserves_big_op() {
        let mut ed = MathEditor::empty();
        ed.insert_program(2);
        ed.insert_text("s <- 1");
        ed.move_down();
        // Line 1 is empty: Backspace should remove only line 1, keeping "s <- 1"
        ed.backspace();
        assert_eq!(ed.to_source(), "prog(s <- 1)");

        let mut big = MathEditor::empty();
        big.insert_big_op(BigOpKind::Integral);
        big.insert_text("0");
        big.move_up(); // upper limit is empty
        big.backspace(); // must move left, NOT destroy the integral with lower="0"
        assert_eq!(big.to_source(), "integ(, 0, )");
    }
}
