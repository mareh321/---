use super::{
    ChartLine, ChartMarker, ChartOptions, ChartSpec, ChartTraceStyle, LegendPlacement,
    SecondaryAxis,
};

const FORMAT: &[u8] = b"\x0fd2_graph_format";
const TREE_END: &[u8] = b"\0\x02\0\0\0";
const PLOT: [u8; 4] = [0x19, 0xc1, 0, 0];
const GROUP: [u8; 4] = [0x9f, 0xc1, 0, 0];
const LIST: [u8; 4] = [0x0a, 0xc3, 0, 0];
const TOKEN: [u8; 4] = [2, 0x0f, 0, 0];
const EMPTY: [u8; 4] = [0, 0x0f, 0, 0];

struct Node<'a> {
    id: u8,
    tag: [u8; 4],
    flags: u8,
    parent: u8,
    data: &'a [u8],
}

fn offset(bytes: &[u8], signature: &[u8]) -> Option<usize> {
    bytes.windows(signature.len()).position(|w| w == signature)
}

fn utf16(bytes: &[u8]) -> Option<String> {
    let words: Vec<_> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16(&words).ok()
}

// Each record starts with its sequence number and 0x32. Parent numbers keep
// axis limits, X lists and Y lists distinct even when they use identical names.
fn nodes(tree: &[u8]) -> Option<Vec<Node<'_>>> {
    let root = offset(tree, b"\x32\x19\xc1\0\0\x80")?.checked_sub(1)?;
    let (&end_id, mut tail) = tree.get(root..)?.strip_suffix(TREE_END)?.split_last()?;
    let mut result = Vec::new();
    while let [id, 0x32, a, b, c, d, flags, parent, body @ ..] = tail {
        if parent >= id {
            return None;
        }
        let next = id.checked_add(1)?;
        let end = if next == end_id {
            body.len()
        } else {
            offset(body, &[next, 0x32])?
        };
        result.push(Node {
            id: *id,
            tag: [*a, *b, *c, *d],
            flags: *flags,
            parent: *parent,
            data: &body[..end],
        });
        tail = &body[end..];
    }
    tail.is_empty().then_some(result)
}

fn children<'a, 'b>(nodes: &'a [Node<'b>], parent: u8) -> impl Iterator<Item = &'a Node<'b>> {
    nodes.iter().filter(move |node| node.parent == parent)
}

fn identifier(node: &Node<'_>) -> Option<String> {
    let [0, 0, length @ 2..=65, 1, data @ ..] = node.data else {
        return None;
    };
    if node.tag != TOKEN || node.flags & 0x3f != 0x24 {
        return None;
    }
    let (name, trailing) = data.split_at_checked(2 * usize::from(length - 1))?;
    if trailing.is_empty() || trailing.iter().any(|&byte| byte != 0) {
        return None;
    }
    let name = utf16(name)?;
    let mut chars = name.chars();
    (chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '.')))
    .then_some(name)
}

fn expressions(nodes: &[Node<'_>], axis: &Node<'_>) -> Option<Vec<String>> {
    let mut direct = children(nodes, axis.id);
    if direct.next()?.tag != GROUP {
        return None;
    }
    let expression = direct.last()?;
    if expression.flags & 0x80 == 0 {
        return None;
    }
    match expression.tag {
        EMPTY => Some(Vec::new()),
        LIST => children(nodes, expression.id).map(identifier).collect(),
        _ => Some(vec![identifier(expression)?]),
    }
}

fn explicit_limit(node: &Node<'_>) -> Option<f64> {
    if node.tag != TOKEN || node.flags & 0x3f != 0x24 {
        return None;
    }
    let [0, 0, length, count, text @ ..] = node.data else {
        return None;
    };
    if length.checked_sub(1)? != *count {
        return None;
    }
    let value: f64 = utf16(text.get(..usize::from(*count) * 2)?)?.parse().ok()?;
    value.is_finite().then_some(value)
}

fn limits(nodes: &[Node<'_>], axis: &Node<'_>) -> [Option<f64>; 2] {
    let mut result = [None; 2];
    if let Some(bounds) = children(nodes, axis.id).next() {
        let mut group = bounds;
        // The size/marker group is wrapped around the max/min pair.
        while let Some(next) = children(nodes, group.id).next().filter(|n| n.tag == GROUP) {
            group = next;
        }
        let mut endpoints = children(nodes, group.id);
        let max = endpoints.next().and_then(explicit_limit);
        let min = endpoints.next().and_then(explicit_limit);
        result = [min, max];
    }
    result
}

struct AxisFormat {
    flags: u8,
    label: String,
    grid_color: [u8; 3],
    marker_color: [u8; 3],
}

fn axis_format(bytes: &mut &[u8]) -> Option<AxisFormat> {
    let (&flags, rest) = bytes.split_first()?;
    let &length = rest.get(12)?;
    let (label, rest) = rest.get(13..)?.split_at_checked(usize::from(length) * 2)?;
    let (colors, tail) = rest.split_at_checked(7)?;
    *bytes = tail;
    Some(AxisFormat {
        flags,
        label: utf16(label)?,
        grid_color: colors.get(..3)?.try_into().ok()?,
        marker_color: colors.get(3..6)?.try_into().ok()?,
    })
}

fn trace_format(bytes: &mut &[u8], next_index: usize, style: &mut ChartTraceStyle) -> Option<()> {
    let [0x1b, line, r, g, b, flags, tail @ ..] = *bytes else {
        return None;
    };
    // Bits 0–3 omit the marker, trace type, line width and marker width.
    // An unknown layout ends the scan before the next record can be misread.
    if flags & 0xf0 != 0x10 {
        return None;
    }
    let mut tail = tail;
    let mut field = |mask, default| {
        if flags & mask != 0 {
            return Some(default);
        }
        let (&value, rest) = tail.split_first()?;
        tail = rest;
        Some(value)
    };
    let marker = match field(1, 0)? {
        0 => ChartMarker::None,
        1 => ChartMarker::Cross,
        5 => ChartMarker::CircleOutline,
        _ => ChartMarker::Auto,
    };
    let trace_type = field(2, 0)?;
    let line_width = field(4, 0)?;
    let width = field(8, 1)?;
    let [frequency, index, 1, rest @ ..] = tail else {
        return None;
    };
    if usize::from(*index) != next_index {
        return None;
    }
    *bytes = rest;
    style.color = Some([*r, *g, *b]);
    style.line = match (trace_type, line) {
        (4, _) => ChartLine::Steps,
        (6, _) => ChartLine::Stems,
        (_, 3) => ChartLine::Dashed,
        _ => ChartLine::Solid,
    };
    style.width = line_width.min(8);
    style.marker = marker;
    style.marker_every = u16::from(*frequency);
    if (1..=9).contains(&width) {
        // The size control is a native scale, while List stores a diameter.
        style.marker_size = (5 + 2 * width).min(16);
    }
    Some(())
}

pub(super) fn decode(decoded: &[u8]) -> Option<(ChartSpec, ChartOptions)> {
    let tree = decoded.get(offset(decoded, b"\x04tree")? + 5..)?;
    let end = offset(tree, FORMAT)?;
    let nodes = nodes(&tree[..end])?;
    let root = nodes.first().filter(|node| node.tag == PLOT)?;
    let mut root_children = children(&nodes, root.id);
    let vertical = root_children.next().filter(|node| node.tag == GROUP)?;
    let x = root_children.next().filter(|node| node.tag == GROUP)?;
    let mut vertical_children = children(&nodes, vertical.id);
    let y = vertical_children.next().filter(|node| node.tag == GROUP)?;
    let y2 = vertical_children.next().filter(|node| node.tag == GROUP)?;
    if root_children.next().is_some() || vertical_children.next().is_some() {
        return None;
    }
    let x_names = expressions(&nodes, x)?;
    let mut y_names = expressions(&nodes, y)?;
    let secondary_names = expressions(&nodes, y2)?;
    let primary_count = y_names.len();
    y_names.extend(secondary_names);
    if x_names.is_empty() || y_names.is_empty() {
        return None;
    }

    let formatting = &tree[end..];
    let trace = offset(formatting, b"\x07trace2D")?;
    let y2_enabled = match formatting.get(trace.checked_sub(8)?)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    if (!y2_enabled && primary_count != y_names.len())
        || y_names.len() > ChartOptions::default().appearance.traces.len()
    {
        return None;
    }

    let axis_start = offset(formatting, b"\x0aaxisFormat")? + 11;
    let mut axes = formatting.get(axis_start..trace)?.get(10..)?;
    let x_format = axis_format(&mut axes)?;
    let mut axes = axes.strip_prefix(&[0x1c])?;
    let y_format = axis_format(&mut axes)?;
    let mut axes = axes.strip_prefix(&[0x1c])?;
    let right = axis_format(&mut axes)?;
    let [x_min, x_max] = if x_format.flags & 8 == 0 {
        limits(&nodes, x)
    } else {
        [None; 2]
    };
    let [y_min, y_max] = if y_format.flags & 8 == 0 {
        limits(&nodes, y)
    } else {
        [None; 2]
    };
    let [min, max] = if right.flags & 8 == 0 {
        limits(&nodes, y2)
    } else {
        [None; 2]
    };
    let mut options = ChartOptions {
        log_x: x_format.flags & 1 != 0,
        log_y: y_format.flags & 1 != 0,
        x_min,
        x_max,
        y_min,
        y_max,
        x_label: x_format.label,
        y_label: y_format.label,
        y2_enabled,
        y2: Some(SecondaryAxis {
            min,
            max,
            logarithmic: right.flags & 1 != 0,
            grid: right.flags & 2 != 0,
            grid_color: right.grid_color,
            marker_color: right.marker_color,
            numbers: right.flags & 4 != 0,
            label: right.label,
            ..SecondaryAxis::default()
        }),
        ..ChartOptions::default()
    };
    options.appearance.grid = [x_format.flags & 2 != 0, y_format.flags & 2 != 0];
    options.appearance.numbers = [x_format.flags & 4 != 0, y_format.flags & 4 != 0];
    for trace in &mut options.appearance.traces[primary_count..y_names.len()] {
        trace.secondary_y = true;
    }
    if let Some(graph) = offset(formatting, b"\x09graphData") {
        match formatting.get(graph + 24..graph + 26) {
            Some([2, 0x20]) => options.show_legend = false,
            Some([0, 0x21]) => options.appearance.legend_placement = LegendPlacement::Below,
            Some([0, 0x05]) => options.appearance.legend_placement = LegendPlacement::UpperRight,
            _ => {}
        }
    }
    if let Some(mut rows) = formatting.get(trace + 8 + 19..) {
        for (index, style) in options
            .appearance
            .traces
            .iter_mut()
            .take(y_names.len())
            .enumerate()
        {
            if trace_format(&mut rows, index + 1, style).is_none() {
                break;
            }
        }
    }
    let spec = ChartSpec::Vectors {
        x: x_names.join("; "),
        y: y_names.join("; "),
    };
    Some((spec, options))
}
