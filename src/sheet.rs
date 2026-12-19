use crate::eval::{
    CachedValue, ConstraintKind, Datum, Expr, Function, NameRef, OdeBlock, OdeMethod,
    SolveBlockExpr, SolveMode,
};
use crate::parse::{self, elements, identifier, kind, named, Compiler, WorksheetDefaults, Xml, ML};
#[cfg(feature = "mcp")]
pub use crate::presentation::{RegionProperties, RegionVisual};
use crate::value::{
    Calc, NumberDisplay, ResultFormat, ResultNotation, ResultRadix, ResultThreshold, UnitDisplay,
    UnitSystem, Value,
};
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const WS: &str = "http://schemas.mathsoft.com/worksheet30";
const DISABLED_CALCULATION: &str = "вычисление отключено";
#[cfg(feature = "mcp")]
pub const DISABLED_PLOT: &str = "Вычисление графика отключено";

pub struct Region {
    pub source_id: String,
    pub label: String,
    pub text: Option<String>,
    pub imported: bool,
    linked_result_display: Option<NumberDisplay>,
    pub result_format: Option<ResultFormat>,
    pub result_radix: Option<ResultRadix>,
    pub result_precision: Option<usize>,
    pub native_result_decimal_places: Option<usize>,
    native_result_notation: Option<ResultNotation>,
    pub result_expand_nested: Option<bool>,
    pub result_fractional_unit_exponents: Option<bool>,
    pub result_format_units: Option<bool>,
    pub result_simplify_units: Option<bool>,
    pub result_trailing_zeros: Option<bool>,
    pub result_exponent_threshold: Option<u8>,
    pub result_imaginary_unit: Option<char>,
    pub result_zero_threshold: Option<ResultThreshold>,
    pub result_complex_threshold: Option<ResultThreshold>,
    #[cfg(feature = "mcp")]
    pub reference_region: Option<usize>,
    #[cfg(feature = "mcp")]
    pub source_path: Option<std::sync::Arc<Path>>,
    page_break: bool,
    disabled: bool,
    #[cfg(feature = "mcp")]
    pub visual: RegionVisual,
    #[cfg(feature = "mcp")]
    defines_name: bool,
    #[cfg(feature = "mcp")]
    named_outputs: Vec<(String, Option<usize>)>,
    #[cfg(feature = "mcp")]
    sets_solver_error: bool,
    #[cfg(feature = "mcp")]
    inline_math: Vec<InlineCalculation>,
    input_unit: Option<Value>,
    #[cfg(feature = "mcp")]
    original_input: Option<f64>,
    formula: Option<Calc<Expr>>,
    snapshot: Option<Calc<Datum>>,
    display_unit: Option<(String, Expr)>,
}

#[cfg(feature = "mcp")]
struct InlineCalculation {
    source: std::ops::Range<usize>,
    expression: Calc<Expr>,
    result: Option<Calc<Value>>,
}

#[cfg(feature = "mcp")]
fn inline_calculations(text: &str, compiler: &mut Compiler<'_>) -> Vec<InlineCalculation> {
    use crate::editing::FormulaSource;

    crate::rich_text::inline_expression_ranges(text)
        .map(|source| {
            let expression = (|| {
                let body = &text[source.start + 2..source.end - 2];
                let xml = FormulaSource::default().replacement("", body.trim())?;
                let document = Document::parse(&xml).map_err(|error| error.to_string())?;
                let statement = document.root_element();
                if !named(statement, ML, "eval") {
                    return Err("требуется численное выражение".into());
                }
                compiler.expression(parse::eval_operand(statement))
            })();
            InlineCalculation {
                source,
                expression,
                result: None,
            }
        })
        .collect()
}

impl Region {
    pub fn has_formula(&self) -> bool {
        self.formula.is_some()
    }

    #[cfg(feature = "mcp")]
    pub fn has_calculation(&self) -> bool {
        !self.disabled && (self.has_formula() || !self.inline_math.is_empty())
    }

    #[cfg(feature = "mcp")]
    pub fn calculation_disabled(&self) -> bool {
        self.disabled
    }

    pub fn is_page_break(&self) -> bool {
        !self.imported && self.page_break
    }
}

#[cfg(feature = "mcp")]
#[derive(Clone, Debug)]
pub struct SurfaceGrid {
    pub rows: usize,
    pub cols: usize,
    pub x_from: f64,
    pub x_to: f64,
    pub y_from: f64,
    pub y_to: f64,
    pub z_min: f64,
    pub z_max: f64,
    pub values: Vec<Option<f64>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotReport {
    pub ok: bool,
    pub matched: usize,
    pub failed: usize,
    pub skipped: usize,
    pub mismatches: Vec<String>,
}

pub struct Sheet {
    pub regions: Vec<Region>,
    pub result_format: ResultFormat,
    pub result_radix: Option<ResultRadix>,
    stored_result_precision: Option<usize>,
    native_result_decimal_places: Option<usize>,
    native_result_notation: Option<ResultNotation>,
    pub result_expand_nested: Option<bool>,
    pub result_fractional_unit_exponents: Option<bool>,
    pub result_format_units: Option<bool>,
    pub result_simplify_units: Option<bool>,
    unit_display: UnitDisplay,
    pub unit_system: UnitSystem,
    pub derivative_partial: bool,
    pub result_trailing_zeros: Option<bool>,
    pub result_exponent_threshold: Option<u8>,
    pub result_imaginary_unit: Option<char>,
    pub result_zero_threshold: Option<ResultThreshold>,
    pub result_complex_threshold: Option<ResultThreshold>,
    cache: Vec<Option<Calc<CachedValue>>>,
    defaults: WorksheetDefaults,
    overrides: Vec<Option<Value>>,
    dependents: Vec<Vec<usize>>,
    dirty: Vec<usize>,
    queued: Vec<bool>,
    eval_order: Vec<usize>,
    eval_rank: Vec<usize>,
    exported_names: HashMap<String, NameRef>,
    #[cfg(feature = "mcp")]
    redefinitions: Vec<(usize, usize)>,
    #[cfg(feature = "desktop")]
    calculation_trace: Option<Vec<CalculationStep>>,
}

#[cfg(feature = "desktop")]
pub struct CalculationStep {
    pub index: usize,
    pub duration: std::time::Duration,
    pub failed: bool,
}

fn is_global_define_region(node: Xml<'_, '_>) -> bool {
    let Some(math) = elements(node)
        .find(|child| !named(*child, WS, "rendering"))
        .filter(|&child| kind(child) == "math")
    else {
        return false;
    };
    let mut statement = math;
    while let Some(next) =
        elements(statement).find(|child| child.tag_name().namespace() == Some(ML))
    {
        statement = next;
        if !named(statement, ML, "provenance") {
            return named(statement, ML, "globalDefine");
        }
    }
    false
}

fn component_outputs(component: Xml<'_, '_>) -> Calc<Vec<String>> {
    let mut outputs = elements(component).filter(|&node| named(node, WS, "outputs"));
    let output = outputs.next().ok_or("отсутствует блок выходов")?;
    if outputs.next().is_some() {
        return Err("несколько блоков выходов".into());
    }
    let mut targets = elements(output);
    match (targets.next(), targets.next()) {
        (None, None) => Ok(Vec::new()),
        (Some(node), None) if named(node, ML, "placeholder") => Ok(Vec::new()),
        (Some(node), None) if named(node, ML, "matrix") => parse::vector_names(node),
        (Some(node), None) => Ok(vec![identifier(node)?]),
        _ => Err("неизвестная структура выходов".into()),
    }
}

fn resolve_reference_path(href: &str, base_dir: Option<&Path>) -> Calc<PathBuf> {
    let cleaned = href
        .trim()
        .strip_prefix("file:///")
        .or_else(|| href.trim().strip_prefix("file://"))
        .unwrap_or(href.trim());
    if cleaned.is_empty() {
        return Err("пустой путь в подключении листа".into());
    }
    let raw = PathBuf::from(cleaned);
    let candidate = if raw.is_absolute() {
        raw
    } else if let Some(dir) = base_dir {
        dir.join(raw)
    } else {
        return Err(format!(
            "невозможно разрешить относительный путь «{cleaned}» без сохранения исходного листа"
        ));
    };
    std::fs::canonicalize(&candidate)
        .map_err(|_| format!("подключаемый лист не найден: {}", candidate.display()))
}

fn unit_label(node: Xml<'_, '_>) -> String {
    if let Ok(name) = identifier(node) {
        return name;
    }
    if named(node, ML, "apply") {
        let items: Vec<_> = elements(node).collect();
        if let [op, a, b] = items.as_slice() {
            let sym = match kind(*op) {
                "div" => "/",
                "mult" | "scale" => "·",
                "pow" => "^",
                _ => "",
            };
            if !sym.is_empty() {
                let left = unit_label(*a);
                let right = if named(*b, ML, "real") {
                    b.text().unwrap_or_default().trim().to_owned()
                } else {
                    unit_label(*b)
                };
                return if sym == "^" {
                    format!("{left}^{right}")
                } else {
                    format!("{left}{sym}{right}")
                };
            }
        }
    }
    "ед. листа".into()
}

fn input_literal(
    node: Xml<'_, '_>,
    names: &HashMap<String, NameRef>,
    defaults: &WorksheetDefaults,
) -> Option<(Value, f64)> {
    if named(node, ML, "real") {
        return Some((Value::scalar(1.).ok()?, parse::real(node).ok()?));
    }
    let children: Vec<_> = elements(node).collect();
    if let [op, number, unit] = children.as_slice() {
        if named(node, ML, "apply")
            && (named(*op, ML, "scale") || named(*op, ML, "mult"))
            && named(*number, ML, "real")
        {
            let mut deps = Vec::new();
            let unit = Compiler {
                names,
                deps: &mut deps,
                defaults,
            }
            .expression(*unit)
            .ok()?;
            if deps.is_empty() {
                let unit = unit
                    .eval(&[])
                    .ok()?
                    .scalar()
                    .ok()
                    .filter(|unit| unit.number != 0. && unit.imaginary == 0.)?;
                return Some((unit, parse::real(*number).ok()?));
            }
        }
    }
    None
}

fn position(region: Xml<'_, '_>, key: &str, fallback: &str) -> Calc<f64> {
    let number = region
        .attribute(key)
        .or_else(|| region.attribute(fallback))
        .unwrap_or("0");
    number
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("некорректная координата {key}={number}"))
}

type PendingConstraint<'a, 'input> = (ConstraintKind, Xml<'a, 'input>, Xml<'a, 'input>);

fn is_given_statement(statement: Xml<'_, '_>) -> bool {
    let target = parse::eval_operand(statement);
    identifier(target)
        .ok()
        .is_some_and(|name| name.eq_ignore_ascii_case("given"))
}

fn extract_constraint<'a, 'input>(
    statement: Xml<'a, 'input>,
) -> Option<PendingConstraint<'a, 'input>> {
    let body = parse::eval_operand(statement);
    if !named(body, ML, "apply") {
        return None;
    }
    let items: Vec<_> = elements(body).collect();
    let [op, lhs, rhs] = items.as_slice() else {
        return None;
    };
    let ckind = match kind(*op) {
        "equal" => ConstraintKind::Eq,
        "lessOrEqual" | "lessThan" => ConstraintKind::Le,
        "greaterOrEqual" | "greaterThan" => ConstraintKind::Ge,
        _ => return None,
    };
    Some((ckind, *lhs, *rhs))
}

fn extract_solve_call<'a, 'input>(
    expr: Xml<'a, 'input>,
) -> Option<(SolveMode, Xml<'a, 'input>, Vec<Xml<'a, 'input>>)> {
    let body = parse::eval_operand(expr);
    if !named(body, ML, "apply") {
        return None;
    }
    let mut items = elements(body);
    let op = items.next()?;
    if op.tag_name().namespace() != Some(ML) {
        return None;
    }
    // Mathcad stores built-in solvers as operators. Text-authored worksheets
    // can also contain a solver represented as a plain function identifier.
    let name = match kind(op) {
        "id" => identifier(op).ok()?,
        name @ ("Find" | "Minerr" | "Minimize" | "Maximize") => name.to_owned(),
        _ => return None,
    };
    let mode = match name.to_ascii_lowercase().as_str() {
        "find" => SolveMode::Find,
        "minerr" => SolveMode::Minerr,
        "minimize" => SolveMode::Minimize,
        "maximize" => SolveMode::Maximize,
        _ => return None,
    };
    let mut args = Vec::new();
    for item in items {
        if named(item, ML, "sequence") {
            args.extend(elements(item));
        } else {
            args.push(item);
        }
    }
    Some((mode, op, args))
}

struct OdeEquation<'a, 'i> {
    name: String,
    order: usize,
    left_sign: bool,
    coefficient: Option<Xml<'a, 'i>>,
    remaining: Vec<(bool, Xml<'a, 'i>)>,
    right: Xml<'a, 'i>,
}

fn ode_additive_terms<'a, 'i>(
    node: Xml<'a, 'i>,
    positive: bool,
    depth: usize,
    terms: &mut Vec<(bool, Xml<'a, 'i>)>,
) -> Calc<()> {
    if depth > 64 || terms.len() >= 128 {
        return Err("Odesolve: слишком длинная левая часть уравнения".into());
    }
    let mut parts = elements(node);
    if named(node, ML, "parens") {
        if let Some(inner) = parts.next().filter(|_| parts.next().is_none()) {
            return ode_additive_terms(inner, positive, depth + 1, terms);
        }
    }
    if named(node, ML, "apply") {
        if let Some(op) = parts.next() {
            let args = parse::expand_sequence(parts);
            match (kind(op), args.as_slice()) {
                ("plus", [_, _, ..]) => {
                    for term in args {
                        ode_additive_terms(term, positive, depth + 1, terms)?;
                    }
                    return Ok(());
                }
                ("minus", [a, b]) => {
                    ode_additive_terms(*a, positive, depth + 1, terms)?;
                    return ode_additive_terms(*b, !positive, depth + 1, terms);
                }
                ("neg" | "minus", [term]) => {
                    return ode_additive_terms(*term, !positive, depth + 1, terms);
                }
                _ => {}
            }
        }
    }
    terms.push((positive, node));
    Ok(())
}

fn ode_derivative_factor<'a, 'i>(
    node: Xml<'a, 'i>,
) -> Option<(parse::OdeTerm<'a, 'i>, Option<Xml<'a, 'i>>)> {
    let derivative = |node| parse::ode_term(node).filter(|term| term.order > 0);
    if let Some(term) = derivative(node) {
        return Some((term, None));
    }
    if !named(node, ML, "apply") {
        return None;
    }
    let mut parts = elements(node);
    parts.next().filter(|&n| named(n, ML, "mult"))?;
    let args = parse::expand_sequence(parts);
    let [a, b] = args.as_slice() else { return None };
    match (derivative(*a), derivative(*b)) {
        (Some(term), None) => Some((term, Some(*b))),
        (None, Some(term)) => Some((term, Some(*a))),
        _ => None,
    }
}

fn ode_equation<'a, 'i>(
    left: Xml<'a, 'i>,
    right: Xml<'a, 'i>,
    independent: &str,
) -> Calc<Option<OdeEquation<'a, 'i>>> {
    let mut terms = Vec::new();
    ode_additive_terms(left, true, 0, &mut terms)?;
    let mut highest: Option<(usize, usize, String, Option<Xml<'a, 'i>>)> = None;
    let mut ambiguous = false;
    for (index, &(_, term)) in terms.iter().enumerate() {
        let Some((derivative, coefficient)) = ode_derivative_factor(term) else {
            continue;
        };
        if identifier(derivative.point).as_deref() != Ok(independent) {
            continue;
        }
        let order = derivative.order;
        if highest.as_ref().is_none_or(|(best, ..)| order > *best) {
            highest = Some((order, index, derivative.name, coefficient));
            ambiguous = false;
        } else if highest.as_ref().is_some_and(|(best, ..)| order == *best) {
            ambiguous = true;
        }
    }
    let Some((order, index, name, coefficient)) = highest else {
        return Ok(None);
    };
    if ambiguous {
        return Err("Odesolve: несколько слагаемых со старшей производной".into());
    }
    if order > 5 {
        return Err("Odesolve: поддерживаются уравнения до пятого порядка".into());
    }
    let (left_sign, _) = terms.remove(index);
    Ok(Some(OdeEquation {
        name,
        order,
        left_sign,
        coefficient,
        remaining: terms,
        right,
    }))
}

mod pde;

fn native_differential_call<'a, 'i>(expr: Xml<'a, 'i>) -> Option<(Xml<'a, 'i>, Vec<Xml<'a, 'i>>)> {
    let body = parse::eval_operand(expr);
    if !named(body, ML, "apply") {
        return None;
    }
    let mut items = elements(body);
    let op = items
        .next()
        .filter(|&node| named(node, ML, "Odesolve") || named(node, ML, "Pdesolve"))?;
    Some((op, parse::expand_sequence(items)))
}

fn compile_ode_block<'a, 'i>(
    op: Xml<'a, 'i>,
    args: &[Xml<'a, 'i>],
    constraints: &[PendingConstraint<'a, 'i>],
    target: &parse::Target<'_, '_>,
    compiler: &mut Compiler<'_>,
) -> Calc<Expr> {
    let ([form, second], tail) = args
        .split_first_chunk::<2>()
        .ok_or("Odesolve: отсутствуют аргументы")?;
    let (output_states, independent, end, optional_steps) = if named(*form, ML, "matrix") {
        let [end, steps @ ..] = tail else {
            return Err("Odesolve: отсутствует конец интервала".into());
        };
        (
            Some(parse::vector_names(*form)?),
            identifier(*second)?,
            *end,
            steps,
        )
    } else {
        (None, identifier(*form)?, *second, tail)
    };
    if optional_steps.len() > 1 {
        return Err("Odesolve: неверное число аргументов".into());
    }
    let mut algebraic = Vec::new();
    let mut equations = HashMap::new();
    let mut initial_conditions = HashMap::new();
    let mut second_value = None;
    let mut order_in_sheet = Vec::new();
    for &(kind, left, right) in constraints {
        if kind != ConstraintKind::Eq {
            return Err("Odesolve: ожидаются уравнения и начальные условия".into());
        }
        if let Some(term) = parse::ode_term(left) {
            // In a vector block only declared states can carry initial
            // data. A constraint such as sin(2*t) = x(t) is a trajectory.
            if output_states
                .as_ref()
                .is_none_or(|names| names.contains(&term.name))
                && identifier(term.point).as_deref() != Ok(independent.as_str())
            {
                let key = (term.name, term.order);
                if let Some(first) = initial_conditions.insert(key.clone(), (term.point, right)) {
                    // Resolve the actual endpoints at evaluation time. Both
                    // coordinates can be worksheet inputs or function arguments.
                    if key.1 == 0 && second_value.is_none() {
                        second_value = Some((key.0, first));
                        continue;
                    }
                    return Err(format!(
                        "Odesolve: повтор начального условия для {} порядка {}",
                        key.0, key.1
                    ));
                }
                continue;
            }
        }
        let Some(equation) = ode_equation(left, right, &independent)? else {
            algebraic.push((left, right));
            continue;
        };
        let name = equation.name.clone();
        if equations.insert(name.clone(), equation).is_some() {
            return Err(format!("Odesolve: повтор уравнения для {name}"));
        }
        order_in_sheet.push(name);
    }
    let output_count = target.names().len();
    let output_names = output_states.unwrap_or_else(|| {
        if output_count == 1 {
            order_in_sheet
        } else {
            Vec::new()
        }
    });
    let params = match target {
        parse::Target::Function(_, params) => {
            let params = params.clone()?;
            if !algebraic.is_empty() {
                return Err(
                    "Odesolve: параметры для алгебраических ограничений пока не поддерживаются"
                        .into(),
                );
            }
            if params.is_empty()
                || params.len() > 32
                || params.iter().enumerate().any(|(i, name)| {
                    params[..i].contains(name)
                        || name == &independent
                        || output_names.contains(name)
                })
            {
                return Err("Odesolve: ожидаются от 1 до 32 разных параметров, отличных от времени и функций состояния".into());
            }
            params
        }
        parse::Target::Variable(_) | parse::Target::Vector(_) => Vec::new(),
        parse::Target::Indexed(..) => {
            return Err("Odesolve: нельзя присвоить решение элементу массива".into())
        }
    };
    let mut rhs_params = vec![independent.clone(), crate::eval::ODE_STATE_ARG.into()];
    rhs_params.extend_from_slice(&params);
    if output_count != output_names.len()
        || output_count != equations.len() + algebraic.len()
        || equations.is_empty()
    {
        return Err("Odesolve: число имён результата должно совпадать с числом уравнений, включая ограничения".into());
    }
    let method = if algebraic.is_empty() {
        match op.attribute("method").unwrap_or("adams/bdf (auto)") {
            "adams/bdf (auto)" => OdeMethod::Auto(compiler.expression_tolerance()?),
            "adaptive" => OdeMethod::Adaptive(compiler.expression_tolerance()?),
            "radau" => OdeMethod::Radau(compiler.expression_tolerance()?),
            "fixed" => OdeMethod::Fixed,
            method => return Err(format!("Odesolve: метод «{method}» пока не поддерживается")),
        }
    } else {
        OdeMethod::Radau(compiler.expression_tolerance()?)
    };
    let states: Vec<_> = output_names
        .iter()
        .map(|name| (name.clone(), equations.get(name).map_or(1, |eq| eq.order)))
        .collect();
    let boundary_value = match second_value {
        Some((name, (point, value))) => {
            if states.len() != 1
                || states[0].0 != name
                || states[0].1 != 2
                || initial_conditions.len() != 1
            {
                return Err("Odesolve: два значения на границах требуют одного уравнения второго порядка без лишних условий".into());
            }
            Some((
                compiler.expression_with_params(point, &params)?,
                compiler.expression_with_params(value, &params)?,
            ))
        }
        None => None,
    };
    let mut algebraic = algebraic.into_iter();
    let count: usize = states.iter().map(|(_, order)| *order).sum();
    if count > 32 {
        return Err("Odesolve: система после приведения содержит больше 32 компонент".into());
    }
    let mut rhs = Vec::with_capacity(count);
    let mut initials = Vec::with_capacity(count);
    let mut result_slots = Vec::with_capacity(output_count);
    let mut algebraic_slots = Vec::new();
    let mut missing_initial = None;
    for (name, count) in &states {
        result_slots.push(rhs.len());
        let equation = equations.remove(name);
        for order in 0..*count {
            initials.push(match initial_conditions.remove(&(name.clone(), order)) {
                Some((x, y)) => Some((
                    compiler.expression_with_params(x, &params)?,
                    compiler.expression_with_params(y, &params)?,
                )),
                None if equation.is_none() || (order == 1 && boundary_value.is_some()) => None,
                None => {
                    // A prescribed path may determine this coordinate.
                    // Decide after the complete constraint has been compiled.
                    missing_initial.get_or_insert((name, order));
                    None
                }
            });
            if order + 1 < *count {
                rhs.push(parse::ode_slot(rhs.len() + 1)?);
            }
        }
        let Some(equation) = equation else {
            let (left, right) = algebraic
                .next()
                .ok_or("Odesolve: отсутствует алгебраическое ограничение")?;
            algebraic_slots.push(rhs.len());
            rhs.push(Expr::Builtin(
                "minus".into(),
                vec![
                    compiler.ode_rhs(left, &rhs_params, &states)?,
                    compiler.ode_rhs(right, &rhs_params, &states)?,
                ],
            ));
            continue;
        };
        let mut highest = compiler.ode_rhs(equation.right, &rhs_params, &states)?;
        for (positive, term) in equation.remaining {
            let op = if positive { "minus" } else { "plus" };
            highest = Expr::Builtin(
                op.into(),
                vec![highest, compiler.ode_rhs(term, &rhs_params, &states)?],
            );
        }
        if !equation.left_sign {
            highest = Expr::Builtin("neg".into(), vec![highest]);
        }
        if let Some(coefficient) = equation.coefficient {
            highest = Expr::Builtin(
                "div".into(),
                vec![
                    highest,
                    compiler.ode_rhs(coefficient, &rhs_params, &states)?,
                ],
            );
        }
        rhs.push(highest);
    }
    if !equations.is_empty() || algebraic.next().is_some() {
        return Err("Odesolve: уравнения должны соответствовать указанным именам функций".into());
    }
    let intervals = optional_steps
        .first()
        .map(|&steps| compiler.expression_with_params(steps, &params))
        .transpose()?
        .unwrap_or(Expr::Literal(Value::scalar(1000.)?));
    let prescribed = crate::eval::Prescribed::detect(&rhs, &algebraic_slots, &result_slots);
    if let Some((name, order)) = missing_initial {
        if prescribed.is_none() {
            let extra = if initial_conditions.is_empty() {
                ""
            } else {
                ", также есть лишнее начальное условие"
            };
            return Err(format!(
                "Odesolve: нет начального условия для {name} порядка {order}{extra}"
            ));
        }
    }
    if !initial_conditions.is_empty() {
        return Err("Odesolve: лишнее начальное условие".into());
    }
    let body = Expr::OdeBlock(std::sync::Arc::new(OdeBlock {
        prescribed,
        variable: independent,
        rhs: Function {
            params: rhs_params,
            body: Expr::Matrix(count, 1, rhs),
        },
        initials,
        boundary_value,
        result_slots,
        algebraic_slots,
        end: compiler.expression_with_params(end, &params)?,
        intervals,
        method,
    }));
    if params.is_empty() {
        Ok(body)
    } else {
        Ok(Expr::Function(std::sync::Arc::new(Function {
            params,
            body,
        })))
    }
}

fn compile_solve_block<'a, 'input>(
    mode: SolveMode,
    operator: Xml<'a, 'input>,
    args: &[Xml<'a, 'input>],
    raw_constraints: &[PendingConstraint<'a, 'input>],
    params: &[String],
    names: &HashMap<String, NameRef>,
    deps: &mut Vec<usize>,
    defaults: &WorksheetDefaults,
) -> Calc<Expr> {
    let conjugate = matches!(operator.attribute("auto-method"), Some("false" | "0"));
    if conjugate
        && !(matches!(mode, SolveMode::Minimize | SolveMode::Maximize)
            && operator.attribute("method") == Some("conjugate"))
    {
        let method = operator.attribute("method").unwrap_or("?");
        return Err(format!(
            "не поддерживается явно выбранный метод решателя Mathcad: {method}"
        ));
    }
    for option in ["linear-check", "multistart", "evolutionary"] {
        if matches!(operator.attribute(option), Some("true" | "1")) {
            return Err(format!(
                "не поддерживается параметр решателя Mathcad: {option}"
            ));
        }
    }
    for (option, supported) in [
        ("derivative-estimation", "central"),
        ("variable-estimation", "tangent"),
    ] {
        if let Some(value) = operator
            .attribute(option)
            .filter(|&value| value != supported)
        {
            return Err(format!(
                "не поддерживается параметр решателя Mathcad: {option}={value}"
            ));
        }
    }
    let (obj_node, var_nodes) = match mode {
        SolveMode::Find | SolveMode::Minerr => (None, args),
        SolveMode::Minimize | SolveMode::Maximize => {
            let (first, rest) = args
                .split_first()
                .ok_or("Minimize / Maximize требует целевую функцию и переменные")?;
            (Some(*first), rest)
        }
    };
    if var_nodes.is_empty() {
        return Err("укажите хотя бы одну искомую переменную".into());
    }
    let mut vars = Vec::with_capacity(var_nodes.len());
    let mut var_names = Vec::with_capacity(var_nodes.len());
    for &vn in var_nodes {
        let name = identifier(vn)?;
        if var_names.contains(&name) {
            return Err(format!("повторяющаяся неизвестная {name}"));
        }
        let guess = if let Some(i) = params.iter().position(|p| p == &name) {
            Expr::Param(i)
        } else if let Some(&NameRef::Value(index)) = names.get(&name) {
            deps.push(index);
            Expr::Ref(index)
        } else {
            return Err(format!(
                "задайте начальное приближение {name} выше блока Given"
            ));
        };
        vars.push((name.clone(), guess));
        var_names.push(name);
    }
    let mut compiler = Compiler {
        names,
        deps,
        defaults,
    };
    let objective = if let Some(node) = obj_node {
        if let Ok(fn_name) = identifier(node) {
            if let Some(&NameRef::Value(fn_idx)) = names.get(&fn_name) {
                compiler.deps.push(fn_idx);
                let call_args = var_names.iter().map(|v| Expr::Local(v.clone())).collect();
                Some(Expr::Call(NameRef::Value(fn_idx), call_args))
            } else {
                Some(compiler.expression_with_locals(node, &var_names, params)?)
            }
        } else {
            Some(compiler.expression_with_locals(node, &var_names, params)?)
        }
    } else {
        None
    };
    let mut constraints = Vec::with_capacity(raw_constraints.len());
    for &(ckind, lhs, rhs) in raw_constraints {
        let l = compiler.expression_with_locals(lhs, &var_names, params)?;
        let r = compiler.expression_with_locals(rhs, &var_names, params)?;
        constraints.push((ckind, Expr::Builtin("minus".into(), vec![l, r])));
    }
    let constraint_tolerance = (mode == SolveMode::Find
        || (matches!(mode, SolveMode::Minimize | SolveMode::Maximize) && !constraints.is_empty()))
    .then(|| compiler.constraint_tolerance());
    Ok(Expr::SolveBlock(Box::new(SolveBlockExpr {
        mode,
        conjugate,
        constraint_tolerance,
        vars,
        objective,
        constraints,
    })))
}

#[cfg(feature = "mcp")]
fn vector_trace_pairs<'a>(
    x: &'a str,
    y: &'a str,
    options: &crate::editing::ChartOptions,
) -> Calc<Vec<(&'a str, &'a str)>> {
    fn names(axis: &str) -> Vec<&str> {
        axis.split(';')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .collect()
    }
    let xs = names(x);
    let ys = names(y);
    if xs.is_empty() || ys.is_empty() {
        return Err("укажите массивы X и Y для графика".into());
    }
    if ys.len() == 1 {
        return Ok(xs.into_iter().take(8).map(|x| (x, ys[0])).collect());
    }
    if xs.len() > ys.len() {
        return Err("число серий по X и Y должно совпадать".into());
    }
    let count = ys.len().min(8);
    // Primary-axis traces consume their X slots before secondary-axis traces.
    let mut next_x = [
        0,
        (0..count)
            .filter(|&i| !options.trace_uses_y2(i, false))
            .count(),
    ];
    Ok(ys
        .into_iter()
        .take(count)
        .enumerate()
        .map(|(i, y)| {
            let slot = &mut next_x[usize::from(options.trace_uses_y2(i, false))];
            let x = xs[(*slot).min(xs.len() - 1)];
            *slot += 1;
            (x, y)
        })
        .collect())
}

impl Sheet {
    pub fn import(xml: &str) -> Calc<Self> {
        Self::import_with_base(xml, None)
    }

    pub fn import_from_path(path: &Path) -> Calc<Self> {
        let canonical =
            std::fs::canonicalize(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let xml = crate::read_xml(&canonical)?;
        let mut visiting = vec![canonical.clone()];
        Self::import_internal(&xml, canonical.parent(), &mut visiting)
    }

    pub fn import_with_base(xml: &str, base_dir: Option<&Path>) -> Calc<Self> {
        let mut visiting = Vec::new();
        Self::import_internal(xml, base_dir, &mut visiting)
    }

    fn import_internal(
        xml: &str,
        base_dir: Option<&Path>,
        visiting: &mut Vec<PathBuf>,
    ) -> Calc<Self> {
        if visiting.len() > 16 {
            return Err("слишком большая глубина подключения листов XMCD".into());
        }
        let document = Document::parse_with_options(
            xml,
            ParsingOptions {
                nodes_limit: 500_000,
                ..ParsingOptions::default()
            },
        )
        .map_err(|error| error.to_string())?;
        let root = document.root_element();
        if !named(root, WS, "worksheet") {
            return Err("ожидается лист XMCD Mathcad с пространством имён worksheet30".into());
        }
        let container = elements(root)
            .find(|node| named(*node, WS, "regions"))
            .ok_or("лист не содержит блока regions")?;
        let mut ordered = Vec::new();
        fn collect_regions<'a, 'i>(
            parent: Xml<'a, 'i>,
            out: &mut Vec<(f64, f64, Xml<'a, 'i>)>,
        ) -> Calc<()> {
            for child in elements(parent) {
                if named(child, WS, "region") {
                    if let Some(area) = elements(child).find(|&n| named(n, WS, "area")) {
                        if let Some(inner_regions) =
                            elements(area).find(|&n| named(n, WS, "regions"))
                        {
                            collect_regions(inner_regions, out)?;
                        } else {
                            collect_regions(area, out)?;
                        }
                    } else {
                        out.push((
                            position(child, "align-y", "top")?,
                            position(child, "left", "left")?,
                            child,
                        ));
                    }
                } else if named(child, WS, "area") {
                    if let Some(inner_regions) = elements(child).find(|&n| named(n, WS, "regions"))
                    {
                        collect_regions(inner_regions, out)?;
                    } else {
                        collect_regions(child, out)?;
                    }
                } else {
                    return Err(format!("неподдерживаемый элемент листа <{}>", kind(child)));
                }
            }
            Ok(())
        }
        collect_regions(container, &mut ordered)?;
        let component_regions: HashSet<_> = ordered
            .iter()
            .filter_map(|&(_, _, region)| {
                elements(region).find(|&node| !named(node, WS, "rendering"))
            })
            .filter(|&node| named(node, WS, "component"))
            .map(|node| node.id())
            .collect();
        if let Some(node) = container
            .descendants()
            .find(|&node| named(node, WS, "component") && !component_regions.contains(&node.id()))
        {
            let id = node
                .ancestors()
                .find(|&node| named(node, WS, "region"))
                .and_then(|node| node.attribute("region-id"))
                .unwrap_or("?");
            return Err(format!("регион #{id} содержит вложенный <component>"));
        }
        ordered.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let settings = elements(root).find(|&node| named(node, WS, "settings"));
        let builtin = settings.and_then(|node| {
            node.descendants()
                .find(|&item| named(item, WS, "builtInVariables"))
        });
        let origin = builtin
            .and_then(|node| node.attribute("array-origin"))
            .or_else(|| {
                settings?
                    .descendants()
                    .find(|&node| named(node, WS, "calculationBehavior"))?
                    .attribute("array-origin")
            })
            .unwrap_or("0")
            .parse::<i32>()
            .map_err(|_| "некорректное значение array-origin")?;
        let read_number = |name, default| -> Calc<Value> {
            let value = builtin
                .and_then(|node| node.attribute(name))
                .unwrap_or(default)
                .parse::<f64>()
                .map_err(|_| format!("некорректное значение {name}"))?;
            Value::scalar(value)
        };
        let unit_settings = settings
            .and_then(|settings| ws_child(settings, "calculation"))
            .and_then(|calculation| ws_child(calculation, "units"));
        let current_units = unit_settings.and_then(|units| ws_child(units, "currentUnitSystem"));
        let unit_system = current_units
            .and_then(|node| node.attribute("name"))
            .and_then(UnitSystem::from_key)
            .unwrap_or_default();
        let mut unit_display = UnitDisplay::new(unit_system);
        if current_units.is_some_and(|node| xml_bool(node.attribute("customized")) == Some(true)) {
            if let Some(custom) = unit_settings.and_then(|node| ws_child(node, "customUnitSystem"))
            {
                if let Some(base) = custom
                    .attribute("base-unit-system")
                    .and_then(UnitSystem::from_key)
                {
                    unit_display = UnitDisplay::new(base);
                }
                for (branch, derived) in [("baseUnits", false), ("derivedUnits", true)] {
                    for unit in ws_child(custom, branch).into_iter().flat_map(elements) {
                        if let (Some(quantity), Some(name)) =
                            (unit.attribute("quantity-name"), unit.attribute("unit-name"))
                        {
                            unit_display.customize(quantity, name, derived);
                        }
                    }
                }
            }
        }
        let math_rendering = settings
            .and_then(|settings| ws_child(settings, "presentation"))
            .and_then(|presentation| ws_child(presentation, "mathRendering"));
        let derivative_partial = math_rendering
            .and_then(|rendering| ws_child(rendering, "operators"))
            .is_some_and(|operators| operators.attribute("derivative") == Some("partial"));
        let defaults = WorksheetDefaults {
            origin: Value::scalar(f64::from(origin))?,
            tol: read_number("convergence-tolerance", "0.001")?,
            ctol: read_number("constraint-tolerance", "0.001")?,
            unit_system,
            directory: base_dir.map(std::sync::Arc::from),
            prn_precision: read_number("prn-precision", "4").unwrap_or(Value::scalar(4.)?),
            prn_width: read_number("prn-col-width", "8").unwrap_or(Value::scalar(8.)?),
        };
        let size = ordered.len();
        let created_in_list = elements(root)
            .find(|&node| named(node, WS, "metadata"))
            .and_then(|metadata| elements(metadata).find(|&node| named(node, WS, "generator")))
            .and_then(|generator| generator.text())
            .is_some_and(|generator| generator.trim() == "List-rs");
        let result_container = math_rendering.and_then(|rendering| ws_child(rendering, "results"));
        let worksheet_results = if created_in_list {
            // The blank template carries Mathcad defaults for interchange.
            None
        } else {
            result_container.and_then(native_result_format)
        };
        let worksheet_attribute =
            |extension, native| display_attribute(root, worksheet_results, extension, native);
        let mut sheet = Self {
            regions: (0..size)
                .map(|_| Region {
                    source_id: String::new(),
                    label: String::new(),
                    text: None,
                    imported: false,
                    linked_result_display: None,
                    result_format: None,
                    result_radix: None,
                    result_precision: None,
                    native_result_decimal_places: None,
                    native_result_notation: None,
                    result_expand_nested: None,
                    result_fractional_unit_exponents: None,
                    result_format_units: None,
                    result_simplify_units: None,
                    result_trailing_zeros: None,
                    result_exponent_threshold: None,
                    result_imaginary_unit: None,
                    result_zero_threshold: None,
                    result_complex_threshold: None,
                    #[cfg(feature = "mcp")]
                    reference_region: None,
                    #[cfg(feature = "mcp")]
                    source_path: None,
                    page_break: false,
                    disabled: false,
                    #[cfg(feature = "mcp")]
                    visual: RegionVisual::default(),
                    #[cfg(feature = "mcp")]
                    defines_name: false,
                    #[cfg(feature = "mcp")]
                    named_outputs: Vec::new(),
                    #[cfg(feature = "mcp")]
                    sets_solver_error: false,
                    #[cfg(feature = "mcp")]
                    inline_math: Vec::new(),
                    input_unit: None,
                    #[cfg(feature = "mcp")]
                    original_input: None,
                    formula: None,
                    snapshot: None,
                    display_unit: None,
                })
                .collect(),
            result_format: result_format(root, worksheet_results).unwrap_or_default(),
            result_radix: worksheet_attribute(RESULT_RADIX_ATTRIBUTE, "radix")
                .and_then(ResultRadix::from_key),
            stored_result_precision: stored_result_precision(root),
            native_result_decimal_places: native_decimal_places(worksheet_results),
            native_result_notation: native_result_notation(worksheet_results),
            result_expand_nested: result_flag(
                root,
                result_container,
                "matrix",
                "expand-nested-arrays",
            ),
            result_fractional_unit_exponents: result_flag(
                root,
                result_container,
                "unit",
                "fractional-unit-exponent",
            ),
            result_format_units: result_flag(root, result_container, "unit", "format-units"),
            result_simplify_units: result_flag(root, result_container, "unit", "simplify-units"),
            unit_display,
            unit_system,
            derivative_partial,
            result_trailing_zeros: worksheet_attribute(
                RESULT_ZEROS_ATTRIBUTE,
                "show-trailing-zeros",
            )
            .and_then(|value| value.parse().ok()),
            result_exponent_threshold: worksheet_attribute(
                RESULT_EXPONENT_ATTRIBUTE,
                "exponential-threshold",
            )
            .and_then(parse_exponent_threshold),
            result_imaginary_unit: worksheet_attribute(
                RESULT_IMAGINARY_ATTRIBUTE,
                "imaginary-value",
            )
            .and_then(parse_imaginary_unit),
            result_zero_threshold: worksheet_attribute(
                RESULT_ZERO_THRESHOLD_ATTRIBUTE,
                "zero-threshold",
            )
            .and_then(parse_result_threshold),
            result_complex_threshold: worksheet_attribute(
                RESULT_COMPLEX_THRESHOLD_ATTRIBUTE,
                "complex-threshold",
            )
            .and_then(parse_result_threshold),
            cache: vec![None; size],
            defaults,
            overrides: vec![None; size],
            dependents: vec![Vec::new(); size],
            dirty: Vec::new(),
            queued: vec![false; size],
            eval_order: Vec::with_capacity(size),
            eval_rank: Vec::new(),
            exported_names: HashMap::new(),
            #[cfg(feature = "mcp")]
            redefinitions: Vec::new(),
            #[cfg(feature = "desktop")]
            calculation_trace: None,
        };
        let mut names = HashMap::new();
        let is_global: Vec<bool> = ordered
            .iter()
            .map(|(_, _, node)| is_global_define_region(*node))
            .collect();

        let mut pending_solve: Option<Vec<PendingConstraint<'_, '_>>> = None;
        // Pass 1: global definitions (<ml:globalDefine>) in visual order
        for (index, (_, _, node)) in ordered.iter().enumerate() {
            if is_global[index] {
                sheet.import_region_at(
                    index,
                    *node,
                    &mut names,
                    base_dir,
                    visiting,
                    &mut pending_solve,
                )?;
                sheet.eval_order.push(index);
            }
        }
        // Pass 2: normal regions (including <reference>/<include>) in visual order
        for (index, (_, _, node)) in ordered.iter().enumerate() {
            if !is_global[index] {
                sheet.import_region_at(
                    index,
                    *node,
                    &mut names,
                    base_dir,
                    visiting,
                    &mut pending_solve,
                )?;
                sheet.eval_order.push(index);
            }
        }
        let total = sheet.regions.len();
        sheet.eval_rank = vec![total; total];
        for (rank, &idx) in sheet.eval_order.iter().enumerate() {
            sheet.eval_rank[idx] = rank;
        }
        sheet.exported_names = names;
        Ok(sheet)
    }

    fn import_region_at<'a, 'input>(
        &mut self,
        index: usize,
        node: Xml<'a, 'input>,
        names: &mut HashMap<String, NameRef>,
        base_dir: Option<&Path>,
        visiting: &mut Vec<PathBuf>,
        pending_solve: &mut Option<Vec<PendingConstraint<'a, 'input>>>,
    ) -> Calc<()> {
        let content = elements(node).find(|child| !named(*child, WS, "rendering"));
        let result_container = content
            .filter(|&child| named(child, WS, "math"))
            .and_then(|math| ws_child(math, "resultFormat"));
        let native_format = result_container.and_then(native_result_format);
        let region_attribute =
            |extension, native| display_attribute(node, native_format, extension, native);
        let mut region = Region {
            source_id: node.attribute("region-id").unwrap_or("?").into(),
            label: String::new(),
            text: None,
            imported: false,
            linked_result_display: None,
            result_format: result_format(node, native_format),
            result_radix: region_attribute(RESULT_RADIX_ATTRIBUTE, "radix")
                .and_then(ResultRadix::from_key),
            result_precision: node
                .attribute((WORKSHEET_EXTENSION_NS, RESULT_PRECISION_ATTRIBUTE))
                .and_then(|value| value.parse::<usize>().ok())
                .filter(|value| (1..=15).contains(value)),
            native_result_decimal_places: if node
                .has_attribute((WORKSHEET_EXTENSION_NS, RESULT_PRECISION_ATTRIBUTE))
            {
                None
            } else {
                native_decimal_places(native_format)
            },
            result_trailing_zeros: region_attribute(RESULT_ZEROS_ATTRIBUTE, "show-trailing-zeros")
                .and_then(|value| value.parse().ok()),
            native_result_notation: native_result_notation(native_format),
            result_expand_nested: result_flag(
                node,
                result_container,
                "matrix",
                "expand-nested-arrays",
            ),
            result_fractional_unit_exponents: result_flag(
                node,
                result_container,
                "unit",
                "fractional-unit-exponent",
            ),
            result_format_units: result_flag(node, result_container, "unit", "format-units"),
            result_simplify_units: result_flag(node, result_container, "unit", "simplify-units"),
            result_exponent_threshold: region_attribute(
                RESULT_EXPONENT_ATTRIBUTE,
                "exponential-threshold",
            )
            .and_then(parse_exponent_threshold),
            result_imaginary_unit: region_attribute(RESULT_IMAGINARY_ATTRIBUTE, "imaginary-value")
                .and_then(parse_imaginary_unit),
            result_zero_threshold: region_attribute(
                RESULT_ZERO_THRESHOLD_ATTRIBUTE,
                "zero-threshold",
            )
            .and_then(parse_result_threshold),
            result_complex_threshold: region_attribute(
                RESULT_COMPLEX_THRESHOLD_ATTRIBUTE,
                "complex-threshold",
            )
            .and_then(parse_result_threshold),
            #[cfg(feature = "mcp")]
            reference_region: None,
            #[cfg(feature = "mcp")]
            source_path: None,
            page_break: false,
            disabled: false,
            #[cfg(feature = "mcp")]
            visual: RegionVisual::new(node),
            #[cfg(feature = "mcp")]
            defines_name: false,
            #[cfg(feature = "mcp")]
            named_outputs: Vec::new(),
            #[cfg(feature = "mcp")]
            sets_solver_error: false,
            #[cfg(feature = "mcp")]
            inline_math: Vec::new(),
            input_unit: None,
            #[cfg(feature = "mcp")]
            original_input: None,
            formula: None,
            snapshot: None,
            display_unit: None,
        };
        let mut deps = Vec::new();
        let mut sets_solver_error = false;
        #[cfg(feature = "mcp")]
        {
            region.visual.native_output_table = result_container
                .and_then(|format| ws_child(format, "matrix"))
                .is_some_and(|matrix| matrix.attribute("display-style") == Some("table"));
        }
        match content.map(kind) {
            Some("reference" | "include") => {
                let ref_node = content.ok_or("нет ссылки")?;
                let href = ref_node
                    .attribute("href")
                    .or_else(|| ref_node.attribute("file"))
                    .or_else(|| ref_node.attribute("path"))
                    .ok_or("подключение листа без атрибута href")?;
                let target_path = resolve_reference_path(href, base_dir)?;
                if visiting.iter().any(|p| p == &target_path) {
                    return Err(format!(
                        "обнаружен цикл подключения листов: {}",
                        target_path.display()
                    ));
                }
                let ref_xml = crate::read_xml(&target_path)?;
                visiting.push(target_path.clone());
                let imported = Self::import_internal(&ref_xml, target_path.parent(), visiting);
                visiting.pop();
                let mut child = imported.map_err(|error| {
                    format!(
                        "Подключение #{}, {}: {error}",
                        region.source_id,
                        target_path.display()
                    )
                })?;
                let offset = self.regions.len();
                #[cfg(feature = "mcp")]
                let source_path: std::sync::Arc<Path> = target_path.into();
                for mut child_region in std::mem::take(&mut child.regions) {
                    child_region.linked_result_display =
                        Some(child.effective_number_display(&child_region, None));
                    child_region.imported = true;
                    #[cfg(feature = "mcp")]
                    {
                        child_region.reference_region = Some(index);
                        child_region
                            .source_path
                            .get_or_insert_with(|| source_path.clone());
                    }
                    if let Some(Ok(expr)) = &mut child_region.formula {
                        expr.shift_refs(offset);
                    }
                    if let Some((_, unit_expr)) = &mut child_region.display_unit {
                        unit_expr.shift_refs(offset);
                    }
                    #[cfg(feature = "mcp")]
                    for calculation in &mut child_region.inline_math {
                        if let Ok(expression) = &mut calculation.expression {
                            expression.shift_refs(offset);
                        }
                    }
                    self.regions.push(child_region);
                }
                let added = self.regions.len() - offset;
                self.cache.resize(self.regions.len(), None);
                self.overrides.resize(self.regions.len(), None);
                self.queued.resize(self.regions.len(), false);
                for mut child_deps in child.dependents.drain(..) {
                    for d in &mut child_deps {
                        *d += offset;
                    }
                    self.dependents.push(child_deps);
                }
                debug_assert_eq!(self.dependents.len(), offset + added);
                for idx in child.eval_order {
                    self.eval_order.push(idx + offset);
                }
                for (name, idx) in child.exported_names {
                    names.insert(name, idx.shifted(offset));
                }
                region.label = "Ссылка".into();
                region.text = Some(format!("Ссылка: {href}"));
            }
            Some("text") => {
                let text = content
                    .ok_or("нет текста")?
                    .descendants()
                    .filter(Node::is_text)
                    .filter_map(|part| part.text())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                region.text = Some(text);
                #[cfg(feature = "mcp")]
                {
                    region.text = content.map(|node| region.visual.set_text(node));
                    if let Some(rich) = region
                        .visual
                        .rich_text
                        .as_ref()
                        .filter(|rich| rich.inline_math)
                    {
                        let mut compiler = Compiler {
                            names,
                            deps: &mut deps,
                            defaults: &self.defaults,
                        };
                        let native: Vec<_> = content
                            .into_iter()
                            .flat_map(|text| text.descendants())
                            .filter(|&node| {
                                named(node, ML, "eval")
                                    && node.parent().is_some_and(|p| named(p, WS, "math"))
                            })
                            .collect();
                        if native.is_empty() {
                            region.inline_math = inline_calculations(&rich.body, &mut compiler);
                        } else {
                            // Compile the actual MathML, never cached results or literal
                            // brace pairs in surrounding prose.
                            let ranges: Vec<_> =
                                crate::rich_text::inline_expression_ranges(&rich.body).collect();
                            if ranges.len() == native.len() {
                                region.inline_math = ranges
                                    .into_iter()
                                    .zip(native)
                                    .map(|(source, eval)| InlineCalculation {
                                        source,
                                        expression: compiler.expression(parse::eval_operand(eval)),
                                        result: None,
                                    })
                                    .collect();
                            }
                        }
                    }
                }
            }
            Some("component") if content.is_some_and(|node| named(node, WS, "component")) => {
                let component = content.ok_or("нет компонента")?;
                let output_names = component_outputs(component).map_err(|error| {
                    format!("регион #{} содержит <component>: {error}", region.source_id)
                })?;
                region.label = if output_names.is_empty() {
                    "Компонент".into()
                } else {
                    output_names.join(", ")
                };
                let table = crate::native_table::is_input(component);
                let has_output = output_names.len() == 1;
                for name in output_names {
                    let _previous = names.insert(name.clone(), NameRef::Value(index));
                    #[cfg(feature = "mcp")]
                    {
                        region.named_outputs.push((name, None));
                        if let Some(previous) = _previous {
                            self.redefinitions.push((index, previous.index()));
                        }
                    }
                }
                region.formula = Some(if table {
                    region.disabled = component.attribute("disable-calc") == Some("true");
                    if region.disabled {
                        Err(DISABLED_CALCULATION.into())
                    } else if !has_output {
                        Err("задайте имя выхода входной таблицы Mathcad".into())
                    } else {
                        crate::native_table::parse_values(component).and_then(
                            |(rows, cols, values)| {
                                let values = values
                                    .into_iter()
                                    .map(Value::scalar)
                                    .map(|value| value.map(Expr::Literal))
                                    .collect::<Calc<Vec<_>>>()?;
                                Ok(Expr::Matrix(rows, cols, values))
                            },
                        )
                    }
                } else {
                    Err(format!(
                        "регион #{} содержит внешний компонент. Его выходные значения недоступны",
                        region.source_id,
                    ))
                });
                #[cfg(feature = "mcp")]
                {
                    region.visual.native_input_table =
                        table && region.formula.as_ref().is_some_and(Result::is_ok);
                }
            }
            Some("math") => {
                let math = content.ok_or("нет формулы")?;
                let mut statement = math;
                loop {
                    let Some(next) =
                        elements(statement).find(|child| child.tag_name().namespace() == Some(ML))
                    else {
                        region.label = "Формула".into();
                        region.formula = Some(Err(format!(
                            "регион #{} не содержит формулы math30",
                            region.source_id
                        )));
                        self.regions[index] = region;
                        return Ok(());
                    };
                    statement = next;
                    if !named(statement, ML, "provenance") {
                        break;
                    }
                }
                let children: Vec<_> = elements(statement).collect();
                let disabled = math.attribute("disable-calc") == Some("true");
                region.disabled = disabled;
                if is_given_statement(statement) {
                    *pending_solve = (!disabled).then(Vec::new);
                    region.label = "Given".into();
                    region.formula = Some(if disabled {
                        Err(DISABLED_CALCULATION.into())
                    } else {
                        Ok(Expr::Literal(Value::scalar(1.)?))
                    });
                    #[cfg(feature = "mcp")]
                    {
                        region.visual.set_formula(statement, false);
                        region.visual.function = true;
                    }
                    self.regions[index] = region;
                    return Ok(());
                }
                if let Some(list) = pending_solve {
                    if let Some(constraint) = extract_constraint(statement) {
                        if !disabled {
                            list.push(constraint);
                        }
                        region.label = "Ограничение".into();
                        region.formula = Some(if disabled {
                            Err(DISABLED_CALCULATION.into())
                        } else {
                            Ok(Expr::Literal(Value::scalar(1.)?))
                        });
                        #[cfg(feature = "mcp")]
                        {
                            region.visual.set_formula(statement, false);
                            region.visual.function = true;
                        }
                        self.regions[index] = region;
                        return Ok(());
                    }
                }
                match (kind(statement), children.as_slice()) {
                    ("define" | "globalDefine", [left, expr, ..]) => {
                        #[cfg(feature = "mcp")]
                        {
                            region.defines_name = true;
                        }
                        let target = match parse::target(*left) {
                            Ok(target) => target,
                            Err(error) => {
                                if native_differential_call(*expr).is_some() {
                                    pending_solve.take();
                                }
                                region.label = "Определение".into();
                                region.formula = Some(Err(error));
                                #[cfg(feature = "mcp")]
                                {
                                    region.defines_name = false;
                                    region.visual.set_formula(statement, false);
                                }
                                self.regions[index] = region;
                                return Ok(());
                            }
                        };
                        let output_names = target.names().to_vec();
                        let projection = matches!(target, parse::Target::Vector(_));
                        region.label = output_names.join(", ");
                        #[cfg(feature = "mcp")]
                        if projection {
                            region.named_outputs = output_names
                                .iter()
                                .cloned()
                                .enumerate()
                                .map(|(slot, name)| (name, Some(slot)))
                                .collect();
                        }
                        region.snapshot = parse::snapshot(*expr);
                        let ode = native_differential_call(*expr)
                            .map(|(op, args)| (op, args, pending_solve.take()));
                        region.formula = Some(if disabled {
                            Err(DISABLED_CALCULATION.into())
                        } else if let Some((op, args, constraints)) = ode {
                            if let Some(constraints) = constraints {
                                let compile = if named(op, ML, "Pdesolve") {
                                    pde::compile
                                } else {
                                    compile_ode_block
                                };
                                compile(
                                    op,
                                    &args,
                                    &constraints,
                                    &target,
                                    &mut Compiler {
                                        names,
                                        deps: &mut deps,
                                        defaults: &self.defaults,
                                    },
                                )
                            } else {
                                Err(format!("{} требует блок Given", kind(op)))
                            }
                        } else {
                            if matches!(target, parse::Target::Variable(_)) {
                                let input = input_literal(
                                    parse::eval_operand(*expr),
                                    names,
                                    &self.defaults,
                                );
                                region.input_unit = input.map(|(unit, _)| unit);
                                #[cfg(feature = "mcp")]
                                {
                                    region.original_input = input.map(|(_, number)| number);
                                }
                            }
                            if pending_solve.is_some() {
                                if let Some((mode, op, args)) = extract_solve_call(*expr) {
                                    let raw_c = pending_solve.take().unwrap_or_default();
                                    sets_solver_error =
                                        matches!(target, parse::Target::Variable(_))
                                            && matches!(mode, SolveMode::Find | SolveMode::Minerr);
                                    let mut compile = |params: &[String]| {
                                        compile_solve_block(
                                            mode,
                                            op,
                                            &args,
                                            &raw_c,
                                            params,
                                            names,
                                            &mut deps,
                                            &self.defaults,
                                        )
                                    };
                                    match target {
                                        parse::Target::Variable(_)=>compile(&[]),
                                        parse::Target::Function(_,params)=>params.and_then(|params|{
                                            if params.len()>32 || params.iter().enumerate().any(|(i,p)|params[..i].contains(p)) {
                                                return Err("слишком много или повторяющиеся аргументы функции".into());
                                            }
                                            let body=compile(&params)?;
                                            Ok(Expr::Function(std::sync::Arc::new(Function{params,body})))
                                        }),
                                        _=>Err("не поддерживается индексированный результат блока Given".into())
                                    }
                                } else {
                                    let mut compiler = Compiler {
                                        names,
                                        deps: &mut deps,
                                        defaults: &self.defaults,
                                    };
                                    let result = compiler.definition(target, *expr);
                                    region.display_unit = parse::display_unit(*expr)
                                        .map(|unit| {
                                            compiler.expression(unit).map(|e| (unit_label(unit), e))
                                        })
                                        .transpose()?;
                                    result
                                }
                            } else {
                                let mut compiler = Compiler {
                                    names,
                                    deps: &mut deps,
                                    defaults: &self.defaults,
                                };
                                let result = compiler.definition(target, *expr);
                                region.display_unit = parse::display_unit(*expr)
                                    .map(|unit| {
                                        compiler.expression(unit).map(|e| (unit_label(unit), e))
                                    })
                                    .transpose()?;
                                result
                            }
                        });
                        for (slot, name) in output_names.into_iter().enumerate() {
                            let reference = if projection {
                                NameRef::Projected(index, slot)
                            } else {
                                NameRef::Value(index)
                            };
                            let _previous = names.insert(name, reference);
                            #[cfg(feature = "mcp")]
                            if let Some(previous) = _previous {
                                self.redefinitions.push((index, previous.index()));
                            }
                        }
                    }
                    ("eval", [expr, ..]) => {
                        region.label = identifier(*expr).unwrap_or_else(|_| "Результат".into());
                        region.snapshot = parse::snapshot(statement);
                        region.formula = Some(if disabled {
                            Err(DISABLED_CALCULATION.into())
                        } else {
                            if pending_solve.is_some() {
                                if let Some((mode, op, args)) = extract_solve_call(*expr) {
                                    let raw_c = pending_solve.take().unwrap_or_default();
                                    sets_solver_error =
                                        matches!(mode, SolveMode::Find | SolveMode::Minerr);
                                    compile_solve_block(
                                        mode,
                                        op,
                                        &args,
                                        &raw_c,
                                        &[],
                                        names,
                                        &mut deps,
                                        &self.defaults,
                                    )
                                } else {
                                    let mut compiler = Compiler {
                                        names,
                                        deps: &mut deps,
                                        defaults: &self.defaults,
                                    };
                                    compiler.expression(*expr).and_then(|expr| {
                                        region.display_unit = parse::display_unit(statement)
                                            .map(|unit| {
                                                compiler
                                                    .expression(unit)
                                                    .map(|e| (unit_label(unit), e))
                                            })
                                            .transpose()?;
                                        Ok(expr)
                                    })
                                }
                            } else {
                                let mut compiler = Compiler {
                                    names,
                                    deps: &mut deps,
                                    defaults: &self.defaults,
                                };
                                compiler.expression(*expr).and_then(|expr| {
                                    region.display_unit = parse::display_unit(statement)
                                        .map(|unit| {
                                            compiler.expression(unit).map(|e| (unit_label(unit), e))
                                        })
                                        .transpose()?;
                                    Ok(expr)
                                })
                            }
                        });
                    }
                    ("symEval", _) => {
                        region.label = "Символьное вычисление".into();
                        region.formula = Some(if disabled {
                            Err(DISABLED_CALCULATION.into())
                        } else {
                            Compiler {
                                names,
                                deps: &mut deps,
                                defaults: &self.defaults,
                            }
                            .symbolic(statement, &[], &[], false)
                        });
                    }
                    (
                        "apply" | "parens" | "id" | "real" | "str" | "imag" | "complex" | "matrix"
                        | "range" | "program",
                        _,
                    ) => {
                        region.label = "Выражение".into();
                        region.formula = Some(if disabled {
                            Err(DISABLED_CALCULATION.into())
                        } else {
                            Compiler {
                                names,
                                deps: &mut deps,
                                defaults: &self.defaults,
                            }
                            .expression(statement)
                        });
                    }
                    (tag, _) => {
                        region.label = format!("<{tag}>");
                        region.formula = Some(Err(format!(
                            "регион #{} содержит неподдерживаемую операцию <{tag}>",
                            region.source_id,
                        )));
                    }
                }
                #[cfg(feature = "mcp")]
                region
                    .visual
                    .set_formula(statement, region.input_unit.is_some());
            }
            Some(tag @ ("graph" | "plot" | "xyPlot" | "image" | "picture")) => {
                region.text = Some(format!("Блок <{tag}> пропущен"));
                #[cfg(feature = "mcp")]
                {
                    region.visual.graphical = true;
                }
            }
            Some("pageBreak") => {
                region.page_break = true;
                region.text = Some("Разрыв страницы".into());
            }
            Some("solveBlock") => region.text = Some("Блок решения".into()),
            Some(tag) => {
                region.label = format!("<{tag}>");
                region.formula = Some(Err(format!(
                    "регион #{} содержит неподдерживаемый блок <{tag}>",
                    region.source_id,
                )));
            }
            None => region.text = Some("Пустой регион".into()),
        }
        if sets_solver_error {
            names.insert("ERR".into(), NameRef::SolverError(index));
            #[cfg(feature = "mcp")]
            {
                region.sets_solver_error = true;
            }
        }
        deps.sort_unstable();
        deps.dedup();
        for dep in deps {
            self.dependents[dep].push(index);
        }
        self.regions[index] = region;
        Ok(())
    }

    fn evaluate(&mut self, index: usize, write_files: bool) -> bool {
        #[cfg(feature = "desktop")]
        let started = (self.calculation_trace.is_some() && self.regions[index].has_calculation())
            .then(std::time::Instant::now);
        let formula = self.evaluate_region(index, write_files);
        #[cfg(feature = "desktop")]
        if let (Some(started), Some(trace)) = (started, &mut self.calculation_trace) {
            let failed = matches!(self.cache[index], Some(Err(_)))
                || self.regions[index]
                    .inline_math
                    .iter()
                    .any(|entry| matches!(entry.result, Some(Err(_))));
            trace.push(CalculationStep {
                index,
                duration: started.elapsed(),
                failed,
            });
        }
        formula
    }

    fn evaluate_region(&mut self, index: usize, write_files: bool) -> bool {
        #[cfg(feature = "mcp")]
        for calculation in &mut self.regions[index].inline_math {
            let result = calculation
                .expression
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|expression| expression.eval(&self.cache))
                .and_then(|datum| datum.scalar());
            calculation.result = Some(result);
        }
        if let Some(formula) = &self.regions[index].formula {
            let result = match (self.overrides[index], formula) {
                (Some(value), _) => Ok(CachedValue::from(Datum::from(value))),
                (None, Ok(expr)) => expr.eval_cached_with_file_writes(&self.cache, write_files),
                (None, Err(reason)) => Err(reason.clone()),
            };
            self.cache[index] = Some(result);
            return !self.regions[index].disabled;
        }
        false
    }

    #[cfg(feature = "desktop")]
    pub fn trace_calculation<T>(
        &mut self,
        calculate: impl FnOnce(&mut Self) -> T,
    ) -> (T, Vec<CalculationStep>) {
        self.calculation_trace = Some(Vec::new());
        let result = calculate(self);
        (result, self.calculation_trace.take().unwrap_or_default())
    }

    #[cfg(feature = "mcp")]
    pub fn rendered_rich_text(
        &self,
        index: usize,
        precision: Option<usize>,
    ) -> Option<std::borrow::Cow<'_, crate::rich_text::RichText>> {
        use std::borrow::Cow;

        let region = self.regions.get(index)?;
        let rich = region.visual.rich_text.as_ref()?;
        if region.inline_math.is_empty() {
            return Some(Cow::Borrowed(rich));
        }
        let display = self.region_number_display(index, precision);
        let pending = self.calculation_pending(index);
        let rendered = rich.with_inline_results(region.inline_math.iter().map(|calculation| {
            let expression =
                rich.body[calculation.source.start + 2..calculation.source.end - 2].trim();
            let value = match &calculation.result {
                _ if pending => "[ожидает пересчёта]".into(),
                Some(Ok(value)) => value.format_result(display),
                Some(Err(error)) => format!(
                    "[ошибка: {}]",
                    error.split_whitespace().collect::<Vec<_>>().join(" ")
                ),
                None => "[нет результата]".into(),
            };
            (&calculation.source, format!("{expression} = {value}"))
        }));
        Some(Cow::Owned(rendered))
    }

    pub fn full(&mut self) -> usize {
        self.full_calculation(false)
    }

    pub fn full_with_file_writes(&mut self) -> usize {
        self.full_calculation(true)
    }

    fn full_calculation(&mut self, write_files: bool) -> usize {
        for index in self.dirty.drain(..) {
            self.queued[index] = false;
        }
        let mut count = 0;
        for i in 0..self.eval_order.len() {
            let index = self.eval_order[i];
            if self.evaluate(index, write_files) {
                count += 1;
            }
        }
        count
    }

    pub fn incremental(&mut self) -> usize {
        let ranks = &self.eval_rank;
        self.dirty.sort_unstable_by_key(|&idx| ranks[idx]);
        let count = self.dirty.len();
        for cursor in 0..count {
            let index = self.dirty[cursor];
            self.evaluate(index, false);
            self.queued[index] = false;
        }
        self.dirty.clear();
        count
    }

    #[cfg(feature = "mcp")]
    pub fn defer_all(&mut self) {
        for &index in &self.eval_order {
            let region = &self.regions[index];
            if !self.queued[index] && (region.has_formula() || !region.inline_math.is_empty()) {
                self.queued[index] = true;
                self.dirty.push(index);
            }
        }
    }

    #[cfg(feature = "mcp")]
    pub fn calculation_pending(&self, index: usize) -> bool {
        self.queued.get(index).copied().unwrap_or(false)
    }

    #[cfg(feature = "mcp")]
    pub fn has_pending_calculations(&self) -> bool {
        !self.dirty.is_empty()
    }

    #[cfg(feature = "mcp")]
    pub fn recalculate_from(&mut self, index: usize) -> usize {
        if !self.regions.get(index).is_some_and(Region::has_calculation) {
            return 0;
        }
        if self.dirty.is_empty() {
            self.queue_dependents(index);
            return self.incremental();
        }
        let mut selected = vec![false; self.regions.len()];
        let mut work = vec![index];
        selected[index] = true;
        let mut cursor = 0;
        while cursor < work.len() {
            for &dependent in &self.dependents[work[cursor]] {
                if !std::mem::replace(&mut selected[dependent], true) {
                    work.push(dependent);
                }
            }
            cursor += 1;
        }
        // A selected consumer can also need a queued input from another branch.
        for &index in self.eval_order.iter().rev() {
            if self.queued[index] && self.dependents[index].iter().any(|&next| selected[next]) {
                selected[index] = true;
            }
        }
        let mut count = 0;
        for rank in 0..self.eval_order.len() {
            let index = self.eval_order[rank];
            if selected[index] {
                self.evaluate(index, false);
                self.queued[index] = false;
                count += 1;
            }
        }
        self.dirty.retain(|&index| self.queued[index]);
        count
    }

    fn replace(&mut self, index: usize, number: Option<f64>, unit: Option<&str>) -> Calc<bool> {
        let original = self
            .regions
            .get(index)
            .and_then(|region| region.input_unit)
            .ok_or("выберите номер изменяемого входа (*)")?;
        let replacement = if let Some(number) = number {
            let scale = match unit {
                Some(name) => {
                    Value::constant(name).ok_or_else(|| format!("неизвестная единица {name}"))?
                }
                None => original,
            };
            if !original.compatible(scale) {
                return Err("единица не совпадает с размерностью входа".into());
            }
            Some(scale.multiply_number(number)?)
        } else {
            None
        };
        let changed = replacement != self.overrides[index];
        self.overrides[index] = replacement;
        Ok(changed)
    }

    pub fn set(&mut self, index: usize, number: Option<f64>, unit: Option<&str>) -> Calc<()> {
        self.set_input(index, number, unit).map(|_| ())
    }

    pub fn set_input(
        &mut self,
        index: usize,
        number: Option<f64>,
        unit: Option<&str>,
    ) -> Calc<bool> {
        let changed = self.replace(index, number, unit)?;
        if changed {
            self.queue_dependents(index);
        }
        Ok(changed)
    }

    fn queue_dependents(&mut self, index: usize) {
        if self.queued[index] {
            return;
        }
        self.queued[index] = true;
        let mut cursor = self.dirty.len();
        self.dirty.push(index);
        while cursor < self.dirty.len() {
            let region = self.dirty[cursor];
            cursor += 1;
            for &dependent in &self.dependents[region] {
                if !self.queued[dependent] {
                    self.queued[dependent] = true;
                    self.dirty.push(dependent);
                }
            }
        }
    }

    #[cfg(feature = "mcp")]
    pub fn calculation_error(&self, index: usize) -> Option<&str> {
        if self.calculation_pending(index) {
            return None;
        }
        self.cache
            .get(index)?
            .as_ref()?
            .as_ref()
            .err()
            .map(String::as_str)
    }

    #[cfg(feature = "mcp")]
    pub fn calculation_error_origin(&self, index: usize) -> Option<(usize, &str)> {
        let mut current = index;
        let mut reason = self.calculation_error(current)?;
        while let Some(dependency) = reason
            .strip_prefix(crate::eval::DEPENDENCY_ERROR_PREFIX)
            .and_then(|number| number.parse::<usize>().ok())
            .and_then(|number| number.checked_sub(1))
        {
            let Some(dependency_reason) = self.calculation_error(dependency) else {
                break;
            };
            if self.eval_rank[dependency] >= self.eval_rank[current] {
                break;
            }
            current = dependency;
            reason = dependency_reason;
        }
        Some((current, reason))
    }

    pub fn set_and_recalculate_all(&mut self, index: usize, number: f64) -> Calc<usize> {
        self.replace(index, Some(number), None)?;
        Ok(self.full())
    }

    pub fn editable(&self, index: usize) -> bool {
        !self.regions[index].imported && self.regions[index].input_unit.is_some()
    }

    #[cfg(feature = "mcp")]
    pub fn input_value(&self, index: usize) -> Option<f64> {
        let region = self.regions.get(index)?;
        match self.overrides[index] {
            Some(value) => value.in_units(region.input_unit?).ok()?.real_scalar().ok(),
            None => region.original_input,
        }
    }

    #[cfg(feature = "mcp")]
    pub fn edited(&self, index: usize) -> bool {
        self.overrides.get(index).is_some_and(Option::is_some)
    }

    #[cfg(feature = "mcp")]
    pub fn counts(&self) -> (usize, usize, usize) {
        let inputs = self
            .regions
            .iter()
            .filter(|region| !region.imported && region.input_unit.is_some())
            .count();
        let formulas = self
            .regions
            .iter()
            .filter(|region| !region.imported && !region.disabled && region.formula.is_some())
            .count();
        let errors = self
            .regions
            .iter()
            .zip(&self.cache)
            .zip(&self.queued)
            .filter(|((region, result), queued)| {
                !**queued && !region.imported && !region.disabled && matches!(result, Some(Err(_)))
            })
            .count();
        (inputs, formulas, errors)
    }

    #[cfg(feature = "mcp")]
    pub fn skipped_visual_count(&self) -> usize {
        self.regions
            .iter()
            .filter(|region| !region.imported && region.visual.graphical)
            .count()
    }

    #[cfg(feature = "mcp")]
    fn chart_names(&self, before: usize) -> Calc<HashMap<String, NameRef>> {
        let chart_rank = *self
            .eval_rank
            .get(before)
            .ok_or("неверная позиция графика")?;
        let mut names = HashMap::new();
        for &idx in &self.eval_order[..chart_rank] {
            let r = &self.regions[idx];
            if r.defines_name && r.named_outputs.is_empty() {
                names.insert(r.label.clone(), NameRef::Value(idx));
            }
            for (name, slot) in &r.named_outputs {
                let reference =
                    slot.map_or(NameRef::Value(idx), |slot| NameRef::Projected(idx, slot));
                names.insert(name.clone(), reference);
            }
            if r.sets_solver_error {
                names.insert("ERR".into(), NameRef::SolverError(idx));
            }
        }
        Ok(names)
    }

    #[cfg(feature = "mcp")]
    fn resolve_chart_markers(
        &self,
        before: usize,
        options: &crate::editing::ChartOptions,
        polar: bool,
        secondary_unit: Option<Value>,
    ) -> crate::editing::ChartOptions {
        let mut resolved = options.clone();
        let Some(axis) = resolved.y2.as_mut().filter(|axis| {
            options.y2_enabled
                && !polar
                && axis.show_markers
                && axis.marker_expressions.iter().any(|text| !text.is_empty())
        }) else {
            return resolved;
        };
        let names = self.chart_names(before);
        for (marker, expression) in axis.marker_values.iter_mut().zip(&axis.marker_expressions) {
            if expression.is_empty() {
                continue;
            }
            *marker = (|| {
                let source = crate::editing::FormulaSource::default()
                    .replacement("", expression)
                    .ok()?;
                let xml = Document::parse(&source).ok()?;
                let statement = xml.root_element();
                if !named(statement, ML, "eval") {
                    return None;
                }
                let operand = elements(statement).next()?;
                let expression = Compiler {
                    names: names.as_ref().ok()?,
                    deps: &mut Vec::new(),
                    defaults: &self.defaults,
                }
                .expression(operand)
                .ok()?;
                let value = expression.eval(&self.cache).ok()?.scalar().ok()?;
                let value = if value.dimensionless() {
                    value
                } else if let Some(unit) = secondary_unit {
                    value.in_units(unit).ok()?
                } else {
                    // Without a known common axis unit there is no safe conversion.
                    return None;
                };
                (value.imaginary == 0. && value.number.is_finite()).then_some(value.number)
            })();
        }
        resolved
    }

    #[cfg(feature = "mcp")]
    fn chart_vector_units(
        &self,
        before: usize,
        pairs: &[(&str, &str)],
        options: &crate::editing::ChartOptions,
    ) -> [Option<(Value, String)>; 3] {
        let Ok(names) = self.chart_names(before) else {
            return [None, None, None];
        };
        let mut sample = [None::<Value>; 3];
        let mut mixed = [false; 3];
        for (i, &(x, y)) in pairs.iter().enumerate() {
            for (axis, name) in [
                (0, x),
                (1 + usize::from(options.trace_uses_y2(i, false)), y),
            ] {
                let value = (|| {
                    let reference = *names.get(name)?;
                    let cached = self.cache[reference.index()].as_ref()?.as_ref().ok()?;
                    reference.read(cached).ok()?.first_vector_value()
                })();
                if let Some(value) = value {
                    if sample[axis].is_some_and(|prev| !prev.compatible(value)) {
                        mixed[axis] = true;
                    }
                    sample[axis] = Some(value);
                }
            }
        }
        let display = self.region_number_display(before, None);
        std::array::from_fn(|axis| {
            let first = sample[axis].filter(|_| !mixed[axis])?;
            let (scale, label) = self.unit_display.result_units(&first, display);
            Some((first.with_number(scale).ok()?, label))
        })
    }

    #[cfg(feature = "mcp")]
    pub fn chart_render_options(
        &self,
        before: usize,
        options: &crate::editing::ChartOptions,
        chart: &crate::editing::ChartSpec,
    ) -> crate::editing::ChartOptions {
        let [x, y, secondary] = match chart {
            crate::editing::ChartSpec::Vectors { x, y } => vector_trace_pairs(x, y, options)
                .map(|pairs| self.chart_vector_units(before, &pairs, options))
                .unwrap_or_default(),
            _ => [None, None, None],
        };
        let mut display = self.resolve_chart_markers(
            before,
            options,
            chart.is_polar(),
            secondary.as_ref().map(|(unit, _)| *unit),
        );
        for (label, units) in [(&mut display.x_label, x), (&mut display.y_label, y)] {
            if let Some((_, unit)) = units.filter(|_| label.is_empty()) {
                *label = unit.trim().to_owned();
            }
        }
        if let (Some(axis), Some((_, unit))) = (&mut display.y2, secondary) {
            if axis.label.is_empty() {
                axis.label = unit.trim().to_owned();
            }
        }
        display
    }

    #[cfg(feature = "mcp")]
    pub fn chart_curves(
        &self,
        before: usize,
        chart: &crate::editing::ChartSpec,
    ) -> Calc<Vec<(String, Vec<Option<[f64; 2]>>)>> {
        self.chart_curves_with_options(before, chart, &crate::editing::ChartOptions::default())
    }

    #[cfg(feature = "mcp")]
    pub fn chart_curves_with_options(
        &self,
        before: usize,
        chart: &crate::editing::ChartSpec,
        options: &crate::editing::ChartOptions,
    ) -> Calc<Vec<(String, Vec<Option<[f64; 2]>>)>> {
        self.compute_chart_curves(before, chart, options, &mut Default::default())
    }

    #[cfg(feature = "mcp")]
    pub fn chart_data(
        &self,
        before: usize,
        chart: &crate::editing::ChartSpec,
        options: &crate::editing::ChartOptions,
    ) -> (
        Calc<Vec<(String, Vec<Option<[f64; 2]>>)>>,
        crate::editing::ChartOptions,
    ) {
        let mut display = self.chart_render_options(before, options, chart);
        let curves = self.compute_chart_curves(before, chart, options, &mut display.error_margins);
        (curves, display)
    }

    #[cfg(feature = "mcp")]
    fn compute_chart_curves(
        &self,
        before: usize,
        chart: &crate::editing::ChartSpec,
        options: &crate::editing::ChartOptions,
        error_margins: &mut [Vec<f64>; 4],
    ) -> Calc<Vec<(String, Vec<Option<[f64; 2]>>)>> {
        use crate::editing::{ChartSpec, FormulaSource};
        if self
            .regions
            .get(before)
            .is_some_and(|region| region.visual.plot_calculation_disabled)
        {
            return Err(DISABLED_PLOT.into());
        }
        let names = self.chart_names(before)?;
        let series_datum = |name: &str| -> Calc<Datum> {
            let trimmed = name.trim();
            let index = names
                .get(trimmed)
                .ok_or_else(|| format!("Определите {trimmed} выше графика"))?;
            index.read(
                self.cache[index.index()]
                    .as_ref()
                    .ok_or("нет значения для графика")?
                    .as_ref()
                    .map_err(Clone::clone)?,
            )
        };
        match chart {
            ChartSpec::Vectors { x, y } => {
                let pairs = vector_trace_pairs(x, y, options)?;
                let validate = |values: &[Option<Value>]| {
                    let first = values
                        .iter()
                        .flatten()
                        .copied()
                        .next()
                        .ok_or("ось не содержит чисел")?;
                    if values.iter().flatten().any(|v| {
                        v.imaginary != 0. || !v.compatible(first) || v.number.abs() >= 1e100
                    }) {
                        return Err("ось требует действительных значений одной размерности");
                    }
                    Ok(first)
                };
                let units = self.chart_vector_units(before, &pairs, options);
                let scale = |axis: usize| units[axis].as_ref().map_or(1., |(unit, _)| unit.number);
                let mut curves = Vec::with_capacity(pairs.len());
                for (i, (x_name, y_name)) in pairs.into_iter().enumerate() {
                    let y_axis = 1 + usize::from(options.trace_uses_y2(i, false));
                    let (x_scale, y_scale) = (scale(0), scale(y_axis));
                    let x_values = series_datum(x_name)?.chart_vector_values()?;
                    let y_values = series_datum(y_name)?.chart_vector_values()?;
                    if x_values.len() != y_values.len() || x_values.is_empty() {
                        return Err("массивы X и Y должны иметь одинаковую ненулевую длину".into());
                    }
                    validate(&x_values)?;
                    let y_unit = validate(&y_values)?;
                    if let Some(style) = options.appearance.traces.get(i) {
                        let error = style.y_error.trim();
                        if !error.is_empty() {
                            let values = match series_datum(error)? {
                                Datum::Scalar(value) => vec![value; y_values.len()],
                                datum => datum.vector_values()?,
                            };
                            if values.len() != y_values.len() {
                                return Err(format!(
                                    "Длина {error} должна совпадать с длиной {y_name}"
                                ));
                            }
                            let margins = values.into_iter().map(|value| {
                                let scaled = value.number / y_scale;
                                (value.compatible(y_unit) && value.imaginary == 0.
                                    && scaled.is_finite() && scaled >= 0. && scaled < 1e100)
                                    .then_some(scaled)
                                    .ok_or_else(|| format!("{error} требует неотрицательных действительных значений в размерности {y_name}"))
                            }).collect::<Calc<Vec<_>>>()?;
                            error_margins[i] = margins;
                        }
                    }
                    let points: Vec<_> = x_values
                        .into_iter()
                        .zip(y_values)
                        .map(|(a, b)| Some([a?.number / x_scale, b?.number / y_scale]))
                        .collect();
                    if points.iter().all(Option::is_none) {
                        return Err(format!(
                            "У рядов {x_name} и {y_name} нет общих числовых точек"
                        ));
                    }
                    curves.push((y_name.into(), points));
                }
                Ok(curves)
            }
            ChartSpec::Function {
                expression,
                from,
                to,
            } => {
                if !from.is_finite()
                    || !to.is_finite()
                    || from >= to
                    || from.abs() >= 1e100
                    || to.abs() >= 1e100
                {
                    return Err("начало диапазона должно быть меньше конца".into());
                }
                let parts: Vec<_> = expression
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                if parts.is_empty() || parts.len() > 4 {
                    return Err("введите от одной до четырёх функций".into());
                }
                let mut curves = Vec::new();
                for part in parts {
                    let xml = FormulaSource::default()
                        .replacement("", &format!("plot_fn(x) := {part}"))?;
                    let doc = Document::parse(&xml).map_err(|error| error.to_string())?;
                    let mut children = elements(doc.root_element());
                    let target =
                        parse::target(children.next().ok_or("не найдена функция для графика")?)?;
                    let body = children.next().ok_or("пустая функция для графика")?;
                    let mut deps = Vec::new();
                    let function = Compiler {
                        names: &names,
                        deps: &mut deps,
                        defaults: &self.defaults,
                    }
                    .definition(target, body)?;
                    let Datum::Function(function) = function.eval(&self.cache)? else {
                        return Err("не удалось подготовить функцию".into());
                    };
                    let mut points = Vec::new();
                    for step in 0..=320 {
                        let x = from + (to - from) * (f64::from(step) / 320.);
                        let y = function
                            .sample(&self.cache, Value::scalar(x)?)
                            .ok()
                            .filter(|y| y.imaginary == 0. && y.number.abs() < 1e100);
                        points.push(y.map(|y| [x, y.number]));
                    }
                    if points.iter().all(Option::is_none) {
                        return Err(format!(
                            "У {part} нет действительных значений на этом интервале"
                        ));
                    }
                    curves.push((part.into(), points));
                }
                Ok(curves)
            }
            ChartSpec::Parametric {
                x_expr,
                y_expr,
                from,
                to,
            } => {
                if !from.is_finite()
                    || !to.is_finite()
                    || from >= to
                    || from.abs() >= 1e100
                    || to.abs() >= 1e100
                {
                    return Err("начало диапазона параметра должно быть меньше конца".into());
                }
                let x_parts: Vec<_> = x_expr
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                let y_parts: Vec<_> = y_expr
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                if x_parts.is_empty()
                    || y_parts.is_empty()
                    || x_parts.len() != y_parts.len()
                    || x_parts.len() > 4
                {
                    return Err("укажите от одной до четырёх пар выражений x(t) и y(t)".into());
                }
                let compile_param =
                    |expr: &str, param: &str| -> Calc<std::sync::Arc<crate::eval::Function>> {
                        let xml = FormulaSource::default()
                            .replacement("", &format!("plot_p({param}) := {expr}"))?;
                        let doc = Document::parse(&xml).map_err(|error| error.to_string())?;
                        let mut children = elements(doc.root_element());
                        let target = parse::target(
                            children.next().ok_or("не найдена функция для графика")?,
                        )?;
                        let body = children.next().ok_or("пустая функция для графика")?;
                        let mut deps = Vec::new();
                        let function = Compiler {
                            names: &names,
                            deps: &mut deps,
                            defaults: &self.defaults,
                        }
                        .definition(target, body)?;
                        match function.eval(&self.cache)? {
                            Datum::Function(f) => Ok(f),
                            _ => Err("не удалось подготовить параметрическую функцию".into()),
                        }
                    };
                let mut curves = Vec::with_capacity(x_parts.len());
                for (xp, yp) in x_parts.into_iter().zip(y_parts) {
                    let param = if xp.contains('θ') || yp.contains('θ') {
                        "θ"
                    } else {
                        "t"
                    };
                    let fx = compile_param(xp, param)?;
                    let fy = compile_param(yp, param)?;
                    let mut points = Vec::with_capacity(321);
                    for step in 0..=320 {
                        let t = from + (to - from) * (f64::from(step) / 320.);
                        let tv = Value::scalar(t)?;
                        let x_val = fx
                            .sample(&self.cache, tv)
                            .ok()
                            .filter(|v| v.imaginary == 0. && v.number.abs() < 1e100);
                        let y_val = fy
                            .sample(&self.cache, tv)
                            .ok()
                            .filter(|v| v.imaginary == 0. && v.number.abs() < 1e100);
                        points.push(match (x_val, y_val) {
                            (Some(xv), Some(yv)) => Some([xv.number, yv.number]),
                            _ => None,
                        });
                    }
                    if points.iter().all(Option::is_none) {
                        return Err(format!(
                            "У кривой ({xp}; {yp}) нет действительных значений на этом интервале"
                        ));
                    }
                    curves.push((format!("({xp}; {yp})"), points));
                }
                Ok(curves)
            }
            ChartSpec::Polar {
                expression,
                from,
                to,
            } => {
                if !from.is_finite()
                    || !to.is_finite()
                    || from >= to
                    || from.abs() >= 1e100
                    || to.abs() >= 1e100
                {
                    return Err("начало диапазона угла должно быть меньше конца".into());
                }
                let parts: Vec<_> = expression
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                if parts.is_empty() || parts.len() > 4 {
                    return Err("введите от одной до четырёх полярных функций".into());
                }
                let mut curves = Vec::with_capacity(parts.len());
                for part in parts {
                    let param = if part.contains('θ') { "θ" } else { "t" };
                    let xml = FormulaSource::default()
                        .replacement("", &format!("plot_r({param}) := {part}"))?;
                    let doc = Document::parse(&xml).map_err(|error| error.to_string())?;
                    let mut children = elements(doc.root_element());
                    let target =
                        parse::target(children.next().ok_or("не найдена функция для графика")?)?;
                    let body = children.next().ok_or("пустая функция для графика")?;
                    let mut deps = Vec::new();
                    let function = Compiler {
                        names: &names,
                        deps: &mut deps,
                        defaults: &self.defaults,
                    }
                    .definition(target, body)?;
                    let Datum::Function(function) = function.eval(&self.cache)? else {
                        return Err("не удалось подготовить полярную функцию".into());
                    };
                    let mut points = Vec::with_capacity(321);
                    for step in 0..=320 {
                        let angle = from + (to - from) * (f64::from(step) / 320.);
                        let r = function
                            .sample(&self.cache, Value::scalar(angle)?)
                            .ok()
                            .filter(|v| v.imaginary == 0. && v.number.abs() < 1e100);
                        let radians = if options.polar_degrees {
                            angle.to_radians()
                        } else {
                            angle
                        };
                        let radians = if options.polar_clockwise {
                            -radians
                        } else {
                            radians
                        };
                        points.push(
                            r.map(|rv| [rv.number * radians.cos(), rv.number * radians.sin()]),
                        );
                    }
                    if points.iter().all(Option::is_none) {
                        return Err(format!(
                            "У r = {part} нет действительных значений на этом интервале"
                        ));
                    }
                    curves.push((format!("r = {part}"), points));
                }
                Ok(curves)
            }
        }
    }

    #[cfg(feature = "mcp")]
    pub fn surface_grid(
        &self,
        before: usize,
        spec: &crate::editing::Plot3dSpec,
    ) -> Calc<SurfaceGrid> {
        use crate::editing::{FormulaSource, Plot3dSource};
        if self
            .regions
            .get(before)
            .is_some_and(|region| region.visual.plot_calculation_disabled)
        {
            return Err(DISABLED_PLOT.into());
        }
        let chart_rank = *self
            .eval_rank
            .get(before)
            .ok_or("неверная позиция 3D-графика")?;
        let mut names = HashMap::new();
        for &idx in &self.eval_order[..chart_rank] {
            let r = &self.regions[idx];
            if r.defines_name && r.named_outputs.is_empty() {
                names.insert(r.label.clone(), NameRef::Value(idx));
            }
            for (name, slot) in &r.named_outputs {
                let reference =
                    slot.map_or(NameRef::Value(idx), |slot| NameRef::Projected(idx, slot));
                names.insert(name.clone(), reference);
            }
            if r.sets_solver_error {
                names.insert("ERR".into(), NameRef::SolverError(idx));
            }
        }
        match &spec.source {
            Plot3dSource::Matrix { name } => {
                let trimmed = name.trim();
                let index = *names
                    .get(trimmed)
                    .ok_or_else(|| format!("Определите матрицу {trimmed} выше графика"))?;
                let datum = index.read(
                    self.cache[index.index()]
                        .as_ref()
                        .ok_or("нет вычисленной матрицы для 3D-графика")?
                        .as_ref()
                        .map_err(Clone::clone)?,
                )?;
                let (rows, cols, nums) = datum.as_surface_matrix()?;
                let mut z_min = f64::INFINITY;
                let mut z_max = f64::NEG_INFINITY;
                let mut values = Vec::with_capacity(nums.len());
                for v in nums {
                    if v.is_finite() && v.abs() < 1e100 {
                        z_min = z_min.min(v);
                        z_max = z_max.max(v);
                        values.push(Some(v));
                    } else {
                        values.push(None);
                    }
                }
                if !z_min.is_finite() {
                    return Err("матрица не содержит конечных значений".into());
                }
                Ok(SurfaceGrid {
                    rows,
                    cols,
                    x_from: 0.0,
                    x_to: (cols - 1) as f64,
                    y_from: 0.0,
                    y_to: (rows - 1) as f64,
                    z_min,
                    z_max,
                    values,
                })
            }
            Plot3dSource::Function {
                expression,
                x_from,
                x_to,
                y_from,
                y_to,
            } => {
                if !x_from.is_finite()
                    || !x_to.is_finite()
                    || !y_from.is_finite()
                    || !y_to.is_finite()
                    || x_from >= x_to
                    || y_from >= y_to
                    || x_from.abs() >= 1e100
                    || x_to.abs() >= 1e100
                    || y_from.abs() >= 1e100
                    || y_to.abs() >= 1e100
                {
                    return Err("начала диапазонов X и Y должны быть меньше концов".into());
                }
                let expr = expression.trim();
                if expr.is_empty() {
                    return Err("введите выражение z(x, y)".into());
                }
                let xml = FormulaSource::default()
                    .replacement("", &format!("plot3d_fn(x, y) := {expr}"))?;
                let doc = Document::parse(&xml).map_err(|error| error.to_string())?;
                let mut children = elements(doc.root_element());
                let target = parse::target(children.next().ok_or("не найдена функция z(x, y)")?)?;
                let body = children.next().ok_or("пустая функция z(x, y)")?;
                let mut deps = Vec::new();
                let function = Compiler {
                    names: &names,
                    deps: &mut deps,
                    defaults: &self.defaults,
                }
                .definition(target, body)?;
                let Datum::Function(function) = function.eval(&self.cache)? else {
                    return Err("не удалось подготовить функцию z(x, y)".into());
                };
                let n = spec.grid.clamp(6, 40);
                let mut values = Vec::with_capacity(n * n);
                let mut z_min = f64::INFINITY;
                let mut z_max = f64::NEG_INFINITY;
                for r in 0..n {
                    let y = y_from + (y_to - y_from) * (r as f64 / (n - 1) as f64);
                    let yv = Value::scalar(y)?;
                    for c in 0..n {
                        let x = x_from + (x_to - x_from) * (c as f64 / (n - 1) as f64);
                        let z = function
                            .sample2(&self.cache, Value::scalar(x)?, yv)
                            .ok()
                            .filter(|v| {
                                v.imaginary == 0. && v.number.is_finite() && v.number.abs() < 1e100
                            })
                            .map(|v| v.number);
                        if let Some(zv) = z {
                            z_min = z_min.min(zv);
                            z_max = z_max.max(zv);
                        }
                        values.push(z);
                    }
                }
                if !z_min.is_finite() {
                    return Err(format!(
                        "У {expr} нет действительных значений на заданной области"
                    ));
                }
                Ok(SurfaceGrid {
                    rows: n,
                    cols: n,
                    x_from: *x_from,
                    x_to: *x_to,
                    y_from: *y_from,
                    y_to: *y_to,
                    z_min,
                    z_max,
                    values,
                })
            }
        }
    }

    pub fn first_difference(&self, other: &Self) -> Option<usize> {
        self.cache
            .iter()
            .zip(&other.cache)
            .position(|(left, right)| left != right)
    }

    #[cfg(feature = "mcp")]
    pub fn redefinitions(&self) -> &[(usize, usize)] {
        &self.redefinitions
    }

    pub fn details(&self, index: usize) -> Calc<String> {
        self.details_with_precision(index, None)
    }

    pub fn details_with_precision(&self, index: usize, precision: Option<usize>) -> Calc<String> {
        let value = self
            .cache
            .get(index)
            .and_then(Option::as_ref)
            .ok_or("нет численного результата")?
            .as_ref()
            .map_err(Clone::clone)?;
        match &value.datum {
            Datum::Matrix(_) => Ok(value
                .datum
                .details_result(self.region_number_display(index, precision))),
            _ => self.display_with_precision(index, precision),
        }
    }

    pub fn display_unit_label(&self, index: usize) -> Option<&str> {
        self.regions
            .get(index)?
            .display_unit
            .as_ref()
            .map(|(label, _)| label.as_str())
    }

    pub fn export_csv(
        &self,
        index: usize,
        delimiter: char,
        precision: Option<usize>,
    ) -> Calc<String> {
        self.datum_for_export(index)?
            .to_csv(delimiter, precision.unwrap_or(12))
    }

    #[cfg(feature = "mcp")]
    pub fn export_csv_with_headers(
        &self,
        index: usize,
        delimiter: char,
        precision: Option<usize>,
    ) -> Calc<String> {
        let datum = self.datum_for_export(index)?;
        let values = datum.to_csv(delimiter, precision.unwrap_or(12))?;
        let headers = &self.regions[index].visual.table_headers;
        if headers.is_empty() || datum.matrix_columns() != Some(headers.len()) {
            return Ok(values);
        }
        let mut csv = crate::data_io::csv_header_record(headers, delimiter);
        csv.push('\n');
        csv.push_str(&values);
        Ok(csv)
    }

    pub fn export_prn(&self, index: usize) -> Calc<String> {
        self.datum_for_export(index)?.to_prn()
    }

    fn datum_for_export(&self, index: usize) -> Calc<&Datum> {
        let value = self
            .cache
            .get(index)
            .and_then(Option::as_ref)
            .ok_or("нет численного результата для экспорта")?
            .as_ref()
            .map_err(Clone::clone)?;
        Ok(&value.datum)
    }

    #[cfg(feature = "mcp")]
    pub fn region_real_matrix(&self, index: usize) -> Option<(usize, usize, Vec<f64>)> {
        self.cache
            .get(index)?
            .as_ref()?
            .as_ref()
            .ok()?
            .datum
            .as_real_matrix()
    }

    #[cfg(feature = "mcp")]
    pub fn region_table(
        &self,
        index: usize,
    ) -> Option<(usize, usize, bool, Vec<crate::data_io::TableCell>)> {
        self.datum_for_export(index).ok()?.as_table()
    }

    #[cfg(feature = "mcp")]
    pub fn output_table_preview(
        &self,
        index: usize,
        precision: Option<usize>,
        rows: usize,
        cols: usize,
    ) -> Option<(usize, usize, Vec<Vec<String>>)> {
        if !self.regions.get(index)?.visual.native_output_table || self.calculation_pending(index) {
            return None;
        }
        let datum = self.datum_for_export(index).ok()?;
        let display = self.region_number_display(index, precision);
        datum.table_preview(display, rows, cols)
    }

    pub fn plot_series(&self, token: &str) -> Calc<(&str, Vec<Value>)> {
        let index = match token.trim_start_matches('#').parse::<usize>() {
            Ok(index) => index
                .checked_sub(1)
                .ok_or("номера регионов начинаются с 1")?,
            Err(_) => self
                .regions
                .iter()
                .rposition(|region| region.label == token)
                .ok_or_else(|| format!("неизвестное имя региона {token}"))?,
        };
        let value = self
            .cache
            .get(index)
            .and_then(Option::as_ref)
            .ok_or("нет численного результата для графика")?
            .as_ref()
            .map_err(Clone::clone)?;
        Ok((&self.regions[index].label, value.datum.vector_values()?))
    }

    pub fn verify_snapshots_report(&self) -> SnapshotReport {
        let mut matched = 0;
        let mut failed = 0;
        let mut skipped = 0;
        let mut mismatches = Vec::new();
        for (index, region) in self.regions.iter().enumerate() {
            if region.imported {
                continue;
            }
            let Some(snapshot) = &region.snapshot else {
                continue;
            };
            let Ok(expected) = snapshot else {
                skipped += 1;
                continue;
            };
            let actual = self.cache[index]
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .map(|entry| &entry.datum);
            match actual {
                Some(actual) if actual.near_with_units(expected, self.unit_system) => matched += 1,
                Some(actual) => {
                    failed += 1;
                    mismatches.push(format!(
                        "Расхождение в #{} [{}]: {actual} вместо {expected}",
                        index + 1,
                        region.source_id
                    ));
                }
                None => {
                    failed += 1;
                    mismatches.push(format!(
                        "Нет вычисленного значения для сверки в #{} [{}]",
                        index + 1,
                        region.source_id
                    ));
                }
            }
        }
        SnapshotReport {
            ok: matched > 0 && failed == 0 && skipped == 0,
            matched,
            failed,
            skipped,
            mismatches,
        }
    }

    pub fn verify_snapshots(&self) -> bool {
        let report = self.verify_snapshots_report();
        for line in &report.mismatches {
            println!("{line}");
        }
        println!(
            "Сохранённые результаты XMCD. Совпало: {}. Расхождений или пропусков расчёта: {}. Неподдерживаемых эталонов: {}.",
            report.matched, report.failed, report.skipped
        );
        report.ok
    }

    pub fn display(&self, index: usize) -> Calc<String> {
        self.display_with_precision(index, None)
    }

    fn region_number_display(&self, index: usize, precision: Option<usize>) -> NumberDisplay {
        let region = &self.regions[index];
        self.effective_number_display(region, precision)
    }

    fn effective_number_display(&self, region: &Region, precision: Option<usize>) -> NumberDisplay {
        if let Some(display) = region.linked_result_display {
            return display;
        }
        let precision = region
            .result_precision
            .or(precision)
            .or(self.stored_result_precision);
        NumberDisplay {
            mode: region.result_format.unwrap_or(self.result_format),
            notation: region
                .native_result_notation
                .or(self.native_result_notation)
                .unwrap_or_default(),
            radix: region
                .result_radix
                .or(self.result_radix)
                .unwrap_or_default(),
            digits: precision.unwrap_or(12),
            native_decimal_places: region.native_result_decimal_places.or_else(|| {
                if precision.is_none() {
                    self.native_result_decimal_places
                } else {
                    None
                }
            }),
            trailing_zeros: region.result_trailing_zeros.or(self.result_trailing_zeros),
            exponent_threshold: region
                .result_exponent_threshold
                .or(self.result_exponent_threshold),
            imaginary_unit: region.result_imaginary_unit.or(self.result_imaginary_unit),
            zero_threshold: region.result_zero_threshold.or(self.result_zero_threshold),
            complex_threshold: region
                .result_complex_threshold
                .or(self.result_complex_threshold),
            fractional_unit_exponents: region
                .result_fractional_unit_exponents
                .or(self.result_fractional_unit_exponents)
                .unwrap_or_default(),
            expand_nested_arrays: region
                .result_expand_nested
                .or(self.result_expand_nested)
                .unwrap_or_default(),
            format_units: region
                .result_format_units
                .or(self.result_format_units)
                .unwrap_or_default(),
            simplify_units: region
                .result_simplify_units
                .or(self.result_simplify_units)
                .unwrap_or_default(),
            unit_display: self.unit_display,
        }
    }

    pub fn display_with_precision(&self, index: usize, precision: Option<usize>) -> Calc<String> {
        let value = self.cache[index]
            .as_ref()
            .ok_or("нет численного результата")?
            .as_ref()
            .map_err(Clone::clone)?;
        let display = self.region_number_display(index, precision);
        if let Some((label, unit)) = &self.regions[index].display_unit {
            let scalar = value.datum.scalar()?;
            if matches!(label.as_str(), "°C" | "degC") {
                let c = crate::engineering::kelvin_to_celsius(scalar)?;
                return Ok(format!("{} {label}", c.format_result(display)));
            }
            if matches!(label.as_str(), "°F" | "degF") {
                let f = crate::engineering::kelvin_to_fahrenheit(scalar)?;
                return Ok(format!("{} {label}", f.format_result(display)));
            }
            let number = scalar.in_units(unit.eval(&self.cache)?.scalar()?)?;
            return Ok(format!("{} {label}", number.format_result(display)));
        }
        Ok(value.datum.format_result(display))
    }
}

pub(crate) const RESULT_FORMAT_ATTRIBUTE: &str = "result-display";
pub(crate) const RESULT_RADIX_ATTRIBUTE: &str = "result-radix";
pub(crate) const RESULT_PRECISION_ATTRIBUTE: &str = "result-precision";
pub(crate) const RESULT_ZEROS_ATTRIBUTE: &str = "result-trailing-zeros";
pub(crate) const RESULT_EXPONENT_ATTRIBUTE: &str = "result-exponent-threshold";
pub(crate) const RESULT_IMAGINARY_ATTRIBUTE: &str = "result-imaginary-unit";
pub(crate) const RESULT_ZERO_THRESHOLD_ATTRIBUTE: &str = "result-zero-threshold";
pub(crate) const RESULT_COMPLEX_THRESHOLD_ATTRIBUTE: &str = "result-complex-threshold";
pub(crate) const WORKSHEET_EXTENSION_NS: &str = "urn:list-rs:worksheet";

pub(crate) fn stored_result_precision(root: Xml<'_, '_>) -> Option<usize> {
    let point = elements(root).find(|&node| named(node, WS, "pointReleaseData"))?;
    elements(point)
        .find(|&node| named(node, WORKSHEET_EXTENSION_NS, "format"))
        .and_then(|node| node.attribute("precision"))
        .and_then(|value| value.parse::<usize>().ok())
        .map(|digits| digits.clamp(1, 15))
}

type NativeResultFormat<'a, 'input> = (ResultFormat, Xml<'a, 'input>);

fn result_format(
    node: Xml<'_, '_>,
    native: Option<NativeResultFormat<'_, '_>>,
) -> Option<ResultFormat> {
    match node.attribute((WORKSHEET_EXTENSION_NS, RESULT_FORMAT_ATTRIBUTE)) {
        Some(value) => ResultFormat::from_key(value),
        None => native.map(|(mode, _)| mode),
    }
}

fn display_attribute<'a, 'input>(
    node: Xml<'a, 'input>,
    native: Option<NativeResultFormat<'a, 'input>>,
    extension_key: &str,
    native_key: &str,
) -> Option<&'a str> {
    node.attribute((WORKSHEET_EXTENSION_NS, extension_key))
        .or_else(|| native.and_then(|(_, format)| format.attribute(native_key)))
}

fn ws_child<'a, 'i>(parent: Xml<'a, 'i>, tag: &str) -> Option<Xml<'a, 'i>> {
    elements(parent).find(|&node| named(node, WS, tag))
}

fn xml_bool(value: Option<&str>) -> Option<bool> {
    match value? {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

fn result_flag(
    region: Xml<'_, '_>,
    settings: Option<Xml<'_, '_>>,
    group: &str,
    key: &str,
) -> Option<bool> {
    if let Some(override_value) = region.attribute((WORKSHEET_EXTENSION_NS, key)) {
        return xml_bool(Some(override_value));
    }
    xml_bool(
        settings
            .and_then(|node| ws_child(node, group))
            .and_then(|node| node.attribute(key)),
    )
}

fn native_decimal_places(native: Option<NativeResultFormat<'_, '_>>) -> Option<usize> {
    native
        .and_then(|(_, format)| format.attribute("precision"))
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|&value| value <= 15)
}

fn native_result_notation(native: Option<NativeResultFormat<'_, '_>>) -> Option<ResultNotation> {
    let (mode, node) = native?;
    let enabled = |name| matches!(node.attribute(name), Some("true" | "1"));
    Some(match mode {
        ResultFormat::Scientific | ResultFormat::Engineering => {
            if enabled("use-e-notation") {
                ResultNotation::PaddedExponent
            } else {
                ResultNotation::PowerOfTen
            }
        }
        ResultFormat::Fraction if enabled("use-mixed-numbers") => ResultNotation::MixedFraction,
        _ => ResultNotation::Plain,
    })
}

fn native_result_format<'a, 'input>(
    container: Xml<'a, 'input>,
) -> Option<NativeResultFormat<'a, 'input>> {
    elements(container).find_map(|node| {
        if node
            .attribute("radix")
            .is_some_and(|key| ResultRadix::from_key(key).is_none())
        {
            return None;
        }
        let mode = if named(node, WS, "decimal") {
            ResultFormat::Fixed
        } else if named(node, WS, "general") {
            ResultFormat::General
        } else if named(node, WS, "scientific") {
            ResultFormat::Scientific
        } else if named(node, WS, "engineering") {
            ResultFormat::Engineering
        } else if named(node, WS, "fraction") {
            ResultFormat::Fraction
        } else {
            return None;
        };
        Some((mode, node))
    })
}

fn parse_exponent_threshold(value: &str) -> Option<u8> {
    value.parse().ok().filter(|&value| value <= 15)
}

fn parse_imaginary_unit(value: &str) -> Option<char> {
    match value {
        "i" => Some('i'),
        "j" => Some('j'),
        _ => None,
    }
}

fn parse_result_threshold(value: &str) -> Option<ResultThreshold> {
    match value {
        "off" => Some(ResultThreshold::Off),
        value => value
            .parse::<u16>()
            .ok()
            .filter(|&value| value <= ResultThreshold::MAX_EXPONENT)
            .map(ResultThreshold::Exponent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worksheet_table_files_readcsv_selects_ranges_and_fills_missing_cells() {
        let directory = tempfile::tempdir().unwrap();
        let linked = directory.path().join("linked");
        std::fs::create_dir(&linked).unwrap();
        let csv = "name;sample;notes\r\nA;1,25;\"\"\r\nB;;\"a; b\r\nc\"\r\nC;3\r\n";
        std::fs::write(linked.join("data.csv"), csv).unwrap();
        let wrap = |regions: &str| {
            crate::BLANK.replace("<regions/>", &format!("<regions>{regions}</regions>"))
        };
        let child = wrap(
            r#"
            <region region-id="1" top="10"><math><ml:define><ml:id>count</ml:id><ml:real>3</ml:real></ml:define></math></region>
            <region region-id="2" top="20"><math><ml:define><ml:id>T</ml:id><ml:apply><ml:id>READCSV</ml:id><ml:sequence>
                <ml:str>data.csv</ml:str>
                <ml:matrix rows="2" cols="1"><ml:real>2</ml:real><ml:real>4</ml:real></ml:matrix>
                <ml:id>count</ml:id><ml:real>-99</ml:real><ml:str>;</ml:str>
            </ml:sequence></ml:apply></ml:define></math></region>
            <region region-id="3" top="30"><math><ml:define><ml:id>U</ml:id><ml:apply><ml:id>READCSV</ml:id><ml:sequence>
                <ml:str>data.csv</ml:str><ml:placeholder/><ml:placeholder/><ml:str>missing</ml:str><ml:str>;</ml:str>
            </ml:sequence></ml:apply></ml:define></math></region>
            <region region-id="4" top="40"><math><ml:eval><ml:apply><ml:id>READCSV</ml:id><ml:sequence>
                <ml:str>data.csv</ml:str><ml:real>6</ml:real>
            </ml:sequence></ml:apply></ml:eval></math></region>
            <region region-id="5" top="50"><math><ml:eval><ml:apply><ml:id>READCSV</ml:id><ml:sequence>
                <ml:str>data.csv</ml:str><ml:placeholder/><ml:placeholder/><ml:placeholder/><ml:str>;</ml:str>
            </ml:sequence></ml:apply></ml:eval></math></region>"#,
        );
        std::fs::write(linked.join("source.xmcd"), child).unwrap();
        let parent = wrap(
            r#"
            <region region-id="1" top="10"><math><ml:define><ml:id>ORIGIN</ml:id><ml:real>10</ml:real></ml:define></math></region>
            <region region-id="2" top="20"><reference href="linked/source.xmcd"/></region>"#,
        );
        let mut sheet = Sheet::import_with_base(&parent, Some(directory.path())).unwrap();
        sheet.full();
        let by_name = |name| {
            sheet
                .regions
                .iter()
                .position(|region| region.label == name)
                .unwrap()
        };
        assert_eq!(
            sheet.export_csv(by_name("T"), ';', None).unwrap(),
            "\"A\";1.25;\"\"\n\"B\";-99;\"a; b\r\nc\"\n\"C\";3;-99\n"
        );
        assert!(sheet
            .export_csv(by_name("U"), ';', None)
            .unwrap()
            .ends_with("\"C\";3;\"missing\"\n"));
        let errors = (0..sheet.regions.len())
            .filter_map(|index| sheet.display(index).err())
            .collect::<Vec<_>>();
        assert!(errors
            .iter()
            .any(|error| error.contains("диапазон строк выходит")));
        assert!(errors
            .iter()
            .any(|error| error.contains("в строке 5 найдено 2 столбцов вместо 3")));
        assert_eq!(
            std::fs::read_to_string(linked.join("data.csv")).unwrap(),
            csv
        );
    }

    #[test]
    fn worksheet_table_files_appendprn_preserves_invalid_file_and_returns_combined_matrix() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("data.prn");
        let xml = crate::BLANK.replace("<regions/>", r#"<regions>
            <region region-id="1" top="10"><math><ml:eval><ml:apply><ml:id>APPENDPRN</ml:id><ml:sequence><ml:str>data.prn</ml:str><ml:matrix rows="1" cols="2"><ml:real>3</ml:real><ml:str>007</ml:str></ml:matrix></ml:sequence></ml:apply></ml:eval></math></region>
        </regions>"#);
        std::fs::write(&path, "1 2\r\n").unwrap();
        let mut sheet = Sheet::import_with_base(&xml, Some(directory.path())).unwrap();
        sheet.full();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "1 2\r\n");
        sheet.full_with_file_writes();
        assert_eq!(sheet.display(0).unwrap(), r#"2×2 [1, 2; 3, "007"]"#);
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .ends_with("       1       2       3 \"007\""));
        sheet.full_with_file_writes();
        assert_eq!(
            sheet.display(0).unwrap(),
            r#"3×2 [1, 2; 3, "007"; 3, "007"]"#
        );

        for contents in ["", "damaged\r\n", "5\r\n"] {
            std::fs::write(&path, contents).unwrap();
            sheet.full_with_file_writes();
            assert!(sheet.display(0).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
        }
        std::fs::remove_file(&path).unwrap();
        let lock = directory.path().join("data.prn.list-rs-write.lock");
        std::fs::write(&lock, "").unwrap();
        sheet.full_with_file_writes();
        assert!(sheet
            .display(0)
            .unwrap_err()
            .contains(".list-rs-write.lock"));
        assert!(!path.exists());
        std::fs::remove_file(lock).unwrap();
        sheet.full_with_file_writes();
        assert_eq!(sheet.display(0).unwrap(), r#"1×2 [3, "007"]"#);
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn native_output_table_updates_preview_and_exports_full_result() {
        let xml = include_str!("../fixtures/mathcad15-output-table.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert_eq!(sheet.verify_snapshots_report().matched, 1);
        assert!(sheet.output_table_preview(0, None, 2, 1).is_none());
        let (rows, cols, preview) = sheet.output_table_preview(1, None, 2, 1).unwrap();
        assert_eq!((rows, cols), (3, 2));
        assert_eq!(preview, [["2.000"], ["3.000"]]);

        assert!(sheet.set_input(0, Some(11.), None).unwrap());
        assert!(sheet.output_table_preview(1, None, 2, 1).is_none());
        sheet.incremental();
        assert_eq!(
            sheet.output_table_preview(1, None, 1, 2).unwrap().2,
            [["11.000", "5.000"]]
        );
        assert_eq!(sheet.export_csv(1, ',', None).unwrap(), "11,5\n3,6\n4,7\n");
        let report = crate::report::render_html_report(
            "Table",
            &sheet,
            &HashMap::new(),
            &crate::editing::PageSettings::default(),
            None,
        );
        assert!(report.contains("class=\"matrix-result\""));
        assert!(report.contains(">11.000</td>"));

        let copy = crate::editing::export_xml(xml, true).unwrap();
        assert!(copy.contains("display-style=\"table\""));
        assert!(copy.contains("<table item-idref=\"2\""));
        let mut reopened = Sheet::import(&copy).unwrap();
        reopened.full();
        assert_eq!(
            reopened.output_table_preview(1, None, 1, 2).unwrap().2,
            [["2.000", "5.000"]]
        );
    }

    #[test]
    fn worksheet_table_files_write_only_in_explicit_calculation() {
        let directory = tempfile::tempdir().unwrap();
        let csv = directory.path().join("mixed.csv");
        let prn = directory.path().join("numeric.prn");
        let protected = directory.path().join("original.xmcd");
        for path in [&csv, &prn, &protected] {
            std::fs::write(path, "previous").unwrap();
        }
        let regions = r#"<regions>
            <region region-id="1" top="10"><math><ml:define><ml:id>PRNPRECISION</ml:id><ml:real>3</ml:real></ml:define></math></region>
            <region region-id="2" top="20"><math><ml:define><ml:id>PRNCOLWIDTH</ml:id><ml:real>5</ml:real></ml:define></math></region>
            <region region-id="3" top="30"><math><ml:eval><ml:apply><ml:id>WRITECSV</ml:id><ml:sequence><ml:matrix rows="1" cols="2"><ml:str>007</ml:str><ml:str>a,"b"</ml:str></ml:matrix><ml:str>mixed.csv</ml:str></ml:sequence></ml:apply></ml:eval></math></region>
            <region region-id="4" top="40"><math><ml:eval><ml:apply><ml:id>WRITEPRN</ml:id><ml:sequence><ml:str>numeric.prn</ml:str><ml:matrix rows="1" cols="2"><ml:real>1.23456</ml:real><ml:real>2000</ml:real></ml:matrix></ml:sequence></ml:apply></ml:eval></math></region>
            <region region-id="5" top="50"><math><ml:eval><ml:apply><ml:id>WRITEPRN</ml:id><ml:sequence><ml:str>original.xmcd</ml:str><ml:matrix rows="1" cols="1"><ml:real>12</ml:real></ml:matrix></ml:sequence></ml:apply></ml:eval></math></region>
        </regions>"#;
        let xml = crate::BLANK.replace("<regions/>", regions);
        let mut sheet = Sheet::import_with_base(&xml, Some(directory.path())).unwrap();
        sheet.full();
        assert!(sheet.display(2).unwrap_err().contains("пересчёт с записью"));
        assert_eq!(std::fs::read_to_string(&csv).unwrap(), "previous");
        assert_eq!(std::fs::read_to_string(&prn).unwrap(), "previous");
        sheet.full_with_file_writes();
        assert_eq!(sheet.display(2).unwrap(), r#"1×2 ["007", "a,""b"""]"#);
        assert_eq!(
            std::fs::read_to_string(&csv).unwrap(),
            "\u{feff}\"007\",\"a,\"\"b\"\"\"\r\n"
        );
        assert_eq!(std::fs::read_to_string(&prn).unwrap(), " 1.23 2e+003\r\n");
        assert_eq!(std::fs::read_to_string(&protected).unwrap(), "previous");
        assert!(sheet.display(4).unwrap_err().contains("XMCD"));
    }

    #[test]
    fn worksheet_table_files_use_the_formula_sheet_directory_and_reload() {
        let directory = std::env::temp_dir().join(format!(
            "list-table-files-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let linked = directory.join("linked");
        std::fs::create_dir_all(&linked).unwrap();
        let wrap = |regions: &str| {
            crate::BLANK.replace("<regions/>", &format!("<regions>{regions}</regions>"))
        };
        let table_path = linked.join("sample.csv");
        std::fs::write(&table_path, "Name,Value\r\n\"007\",2\r\n").unwrap();
        std::fs::write(directory.join("sample.csv"), "999\n").unwrap();
        std::fs::write(directory.join("sample.txt"), "3 4\r\n5 6\r\n").unwrap();
        std::fs::write(
            linked.join("definitions.xmcd"),
            wrap(
                r#"<region region-id="1" top="10"><math><ml:define><ml:id>filename</ml:id><ml:str>sample.csv</ml:str></ml:define></math></region>
                   <region region-id="2" top="20"><math><ml:define><ml:id>T</ml:id><ml:apply><ml:id>READCSV</ml:id><ml:id>filename</ml:id></ml:apply></ml:define></math></region>"#,
            ),
        )
        .unwrap();
        let xml = wrap(
            r#"<region region-id="1" top="10"><reference href="linked/definitions.xmcd"/></region>
               <region region-id="2" top="20"><math><ml:eval><ml:id>T</ml:id></ml:eval></math></region>
               <region region-id="3" top="30"><math><ml:eval><ml:apply><ml:id>READPRN</ml:id><ml:str>sample.txt</ml:str></ml:apply></ml:eval></math></region>
               <region region-id="4" top="40"><math><ml:eval><ml:apply><ml:id>READCSV</ml:id><ml:str>missing.csv</ml:str></ml:apply></ml:eval></math></region>"#,
        );
        let mut sheet = Sheet::import_with_base(&xml, Some(&directory)).unwrap();
        sheet.full();
        let table = |sheet: &Sheet| {
            sheet.cache[1]
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .datum
                .clone()
        };
        let expected = |number| {
            Datum::array(
                2,
                2,
                vec![
                    Datum::Text("Name".into()),
                    Datum::Text("Value".into()),
                    Datum::Text("007".into()),
                    Datum::from(Value::scalar(number).unwrap()),
                ],
            )
            .unwrap()
        };
        assert_eq!(table(&sheet), expected(2.));
        assert_eq!(sheet.display(2).unwrap(), "2×2 [3, 4; 5, 6]");
        assert!(sheet.display(3).unwrap_err().contains("missing.csv"));
        std::fs::write(table_path, "Name,Value\n\"007\",8\n").unwrap();
        sheet.full();
        assert_eq!(table(&sheet), expected(8.));
        std::fs::remove_file(linked.join("sample.csv")).unwrap();
        std::fs::remove_file(linked.join("definitions.xmcd")).unwrap();
        std::fs::remove_file(directory.join("sample.csv")).unwrap();
        std::fs::remove_file(directory.join("sample.txt")).unwrap();
        std::fs::remove_dir(linked).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn native_lists_import_edit_and_reopen_with_legacy_and_inherited_styles() {
        use crate::editing::{replace_rich_text_region, TextStyle, LIST_NS};
        use crate::rich_text::ParagraphList;
        for (source, kind, old, expected) in [
            (
                include_str!("../fixtures/mathcad15-list-disc.xmcd"),
                "disc",
                "bulleted",
                ParagraphList::Bulleted,
            ),
            (
                include_str!("../fixtures/mathcad15-list-decimal.xmcd"),
                "decimal",
                "numbered",
                ParagraphList::Numbered,
            ),
        ] {
            let attr = format!("list-style-type=\"{kind}\"");
            let legacy =
                source.replace(&attr, &format!("xmlns:ls=\"{LIST_NS}\" ls:list=\"{old}\""));
            let inherited = source
                .replace(&attr, "list-style-type=\"inherit\"")
                .replacen("list-style-type=\"none\"", &attr, 1);
            for xml in [source, &legacy, &inherited] {
                let sheet = Sheet::import(xml).unwrap();
                let mut rich = sheet.regions[0].visual.rich_text.clone().unwrap();
                assert_eq!(rich.body, "Mercury\nVenus\nEarth");
                assert!(rich.paragraphs().all(|p| p.format.list == expected));
                rich.sync("Mercury\nVenus\nEarth\nMars");
                let copy = replace_rich_text_region(xml, "1", &rich, TextStyle::Normal).unwrap();
                assert_eq!(
                    copy.split("<regions>")
                        .last()
                        .unwrap()
                        .matches(&attr)
                        .count(),
                    4
                );
                let reopened = Sheet::import(&copy).unwrap();
                let text = reopened.regions[0].visual.rich_text.as_ref().unwrap();
                assert_eq!(text.body, rich.body);
                for (i, p) in text.paragraphs().enumerate() {
                    assert_eq!(p.format.list, expected);
                    assert_eq!(p.number, if kind == "decimal" { i + 1 } else { 0 });
                }
            }
        }
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn inline_calculations_native_math_ignores_stale_cache_and_follows_input() {
        let xml = include_str!("../fixtures/mathcad15-inline-eval.xmcd")
            .replace("<ml:real>9</ml:real>", "<ml:real>777</ml:real>");
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let body = sheet.rendered_rich_text(1, None).unwrap().body.clone();
        assert!(
            body.starts_with("Square: ") && body.ends_with(" = 9 units."),
            "{body}"
        );
        sheet.set(0, Some(4.), None).unwrap();
        assert_eq!(sheet.incremental(), 2);
        assert!(sheet
            .rendered_rich_text(1, None)
            .unwrap()
            .body
            .ends_with(" = 16 units."));
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn inline_calculations_respect_scope_and_follow_incremental_input_changes() {
        use crate::editing::{
            insert_region, replace_rich_text_region, NewRegion, TextFormat, TextStyle,
        };
        use crate::rich_text::RichText;

        let (xml, _) = insert_region(crate::BLANK, 20., 20., NewRegion::Formula("x := 2")).unwrap();
        let source = "Площадь: {{ x^2 }}. Длина: {{ x*m }}. {{ y }}\n{{ x := 9 }}";
        let (xml, first) = insert_region(&xml, 20., 70., NewRegion::Text(source)).unwrap();
        let (xml, _) = insert_region(&xml, 20., 170., NewRegion::Formula("x := 4")).unwrap();
        let (xml, second) = insert_region(&xml, 20., 200., NewRegion::Text("{{ x }}")).unwrap();
        let (xml, _) = insert_region(&xml, 20., 260., NewRegion::Formula("y := 7")).unwrap();

        let mut early = RichText::plain(source, TextFormat::for_heading(0));
        early.inline_math = true;
        let xml = replace_rich_text_region(&xml, &first, &early, TextStyle::Normal).unwrap();
        let mut late = RichText::plain("{{ x }}", TextFormat::for_heading(0));
        late.inline_math = true;
        let xml = replace_rich_text_region(&xml, &second, &late, TextStyle::Normal).unwrap();
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let rendered = sheet.rendered_rich_text(1, None).unwrap();
        assert!(rendered.body.contains("Площадь: x^2 = 4."));
        assert!(rendered.body.contains("Длина: x*m = 2 m."));
        assert!(rendered.body.contains("y = [ошибка:"));
        assert!(rendered
            .body
            .contains("x := 9 = [ошибка: требуется численное выражение]"));
        assert_eq!(sheet.rendered_rich_text(3, None).unwrap().body, "x = 4");

        sheet.set(0, Some(5.), None).unwrap();
        assert_eq!(sheet.incremental(), 2);
        let rendered = sheet.rendered_rich_text(1, None).unwrap();
        assert!(rendered.body.contains("Площадь: x^2 = 25."));
        assert!(rendered.body.contains("Длина: x*m = 5 m."));
        assert_eq!(sheet.rendered_rich_text(3, None).unwrap().body, "x = 4");
        assert_eq!(sheet.regions[1].text.as_deref(), Some(source));

        early.inline_math = false;
        let xml = replace_rich_text_region(&xml, &first, &early, TextStyle::Normal).unwrap();
        let mut disabled = Sheet::import(&xml).unwrap();
        disabled.full();
        assert_eq!(disabled.rendered_rich_text(1, None).unwrap().body, source);
    }

    #[test]
    fn symbolic_numeric_boundary_rejects_unresolved_and_stale_answers() {
        let xml = r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30" xmlns:m="http://schemas.mathsoft.com/math30"><regions>
            <region top="1"><math><m:define><m:id>v</m:id><m:symEval><m:id>unbound</m:id><m:symResult><m:real>99</m:real></m:symResult></m:symEval></m:define></math></region>
            <region top="2"><math><m:eval><m:id>v</m:id></m:eval></math></region>
            <region top="3"><math><m:eval><m:symEval><m:apply><m:div/><m:id>x</m:id><m:id>x</m:id></m:apply></m:symEval></m:eval></math></region>
            <region top="4"><math><m:eval><m:symEval><m:real>7</m:real><m:symResult><m:real>99</m:real></m:symResult></m:symEval></m:eval></math></region>
        </regions></worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert!(sheet.display(0).unwrap_err().contains("unbound"));
        assert!(sheet.display(1).is_err());
        assert!(sheet.display(2).unwrap_err().contains("x ≠ 0"));
        assert_eq!(sheet.display(3).unwrap(), "7");
    }

    #[test]
    fn symbolic_native_scalar_shape_and_assumption_fallback() {
        let mut scalar =
            Sheet::import(include_str!("../fixtures/mathcad15-sym-092/scalar.xmcd")).unwrap();
        scalar.full();
        for i in 0..4 {
            assert_eq!(scalar.display(i).unwrap(), "0");
        }
        for i in 4..6 {
            assert!(scalar.display(i).unwrap_err().contains("вектор"));
        }
        let mut s =
            Sheet::import(include_str!("../fixtures/mathcad15-sym-092/empty.xmcd")).unwrap();
        s.full();
        for (i, n) in [2, 2, 2, -2, -2, -2, 0, 0, 0].into_iter().enumerate() {
            assert_eq!(s.display(i).unwrap(), format!("x = {n}"));
        }
    }

    #[test]
    fn symbolic_mathcad_bindings_and_system_orientation() {
        let native = |xml: &str| {
            let xml = xml.replace(
                "<regions>",
                "<metadata><generator>Mathcad Professional 14.1</generator></metadata><regions>",
            );
            let mut s = Sheet::import(&xml).unwrap();
            s.full();
            s
        };
        let mut s = native(include_str!("../fixtures/symbolic-mixed.xmcd"));
        assert_eq!(s.display(2).unwrap(), "51");
        assert_eq!(s.display(3).unwrap(), "34");
        s.set(1, Some(9.), None).unwrap();
        s.incremental();
        assert_eq!(s.display(2).unwrap(), "27");
        let s = native(include_str!("../fixtures/symbolic-large-systems.xmcd"));
        assert_eq!(s.display(11).unwrap(), "1");
        assert_eq!(s.display(13).unwrap(), "48");
        let s = native(include_str!("../fixtures/symbolic-vectors.xmcd"));
        assert!(s.display(7).is_err());
        assert!(s.display(4).is_err());
        let free = include_str!("../fixtures/symbolic-vectors.xmcd").replace(
            "<m:id>x</m:id><m:real>17</m:real>",
            "<m:id>other</m:id><m:real>17</m:real>",
        );
        let mut v = native(&free);
        assert_eq!(v.display(9).unwrap(), "-2");
        v.set(0, Some(0.), None).unwrap();
        v.incremental();
        assert_eq!(v.display(9).unwrap(), "0");
        assert_eq!(v.display(17).unwrap(), "2");
        assert!(v.display(4).is_err());
        let s = native(include_str!("../fixtures/symbolic-parameters.xmcd"));
        assert_eq!(s.display(19).unwrap(), "634");
    }

    #[test]
    fn symbolic_vectors_follow_inputs_and_clear_invalid_indices() {
        let xml = include_str!("../fixtures/symbolic-vectors.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        for (a, degree_count, root_count) in [
            (2., "3", "2"),
            (0., "1", "1"),
            (-4., "3", "2"),
            (5., "3", "2"),
        ] {
            sheet.set(0, Some(a), None).unwrap();
            sheet.incremental();
            assert_eq!(sheet.display(3).unwrap(), degree_count);
            assert_eq!(sheet.display(17).unwrap(), root_count);
            assert_eq!(sheet.display(13).unwrap(), a.to_string());
            assert_eq!(sheet.display(14).unwrap(), format!("[1; {}]", a - 1.));
            assert_eq!(sheet.display(16).unwrap(), "5");
            assert_eq!(sheet.display(18).unwrap(), "1");
            if a == 0. {
                assert!(sheet.display(5).is_err());
                assert!(sheet.display(9).is_err());
            } else {
                assert_eq!(sheet.display(5).unwrap(), a.to_string());
                assert_eq!(sheet.display(9).unwrap(), (-a).to_string());
            }
            let before: Vec<_> = (0..20).map(|i| sheet.display(i)).collect();
            sheet.full();
            for (i, result) in before.into_iter().enumerate() {
                assert_eq!(sheet.display(i), result, "region {}", i + 1);
            }
        }
    }

    #[test]
    fn user_function_range_and_array_follow_input_changes() {
        let xml = r#"
            <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                       xmlns:m="http://schemas.mathsoft.com/math30">
              <settings><calculation><calculationBehavior array-origin="1"/></calculation></settings>
              <regions>
                <region top="1"><math><m:define><m:id>a</m:id><m:real>2</m:real></m:define></math></region>
                <region top="2"><math><m:define>
                  <m:function><m:id>f</m:id><m:boundVars><m:id>x</m:id><m:id>y</m:id></m:boundVars></m:function>
                  <m:apply><m:plus/><m:apply><m:mult/><m:id>a</m:id><m:id>x</m:id></m:apply><m:id>y</m:id></m:apply>
                </m:define></math></region>
                <region top="3"><math><m:define><m:id>k</m:id>
                  <m:range><m:sequence><m:real>1</m:real><m:real>3</m:real></m:sequence><m:real>5</m:real></m:range>
                </m:define></math></region>
                <region top="4"><math><m:define>
                  <m:apply><m:indexer/><m:id>z</m:id><m:id>k</m:id></m:apply>
                  <m:apply><m:id>f</m:id><m:sequence><m:id>k</m:id><m:imag>1</m:imag></m:sequence></m:apply>
                </m:define></math></region>
                <region top="5"><math><m:eval>
                  <m:apply><m:indexer/><m:id>z</m:id><m:real>3</m:real></m:apply>
                  <m:result><m:complex><m:real>6</m:real><m:imag>1</m:imag></m:complex></m:result>
                </m:eval></math></region>
              </regions>
            </worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        assert_eq!(sheet.full(), 5);
        assert_eq!(sheet.display(4).unwrap(), "6 + 1i");
        assert!(sheet.verify_snapshots());
        sheet.set(0, Some(4.), None).unwrap();
        assert_eq!(sheet.incremental(), 4);
        assert_eq!(sheet.display(4).unwrap(), "12 + 1i");
        assert_eq!(sheet.details(3).unwrap().lines().count(), 5);
        assert!(!sheet.verify_snapshots());
    }

    #[test]
    fn recalculates_only_dependent_regions_and_matches_full_calculation() {
        let mut incremental = Sheet::import(crate::DEMO).unwrap();
        let mut full = Sheet::import(crate::DEMO).unwrap();
        assert_eq!(incremental.full(), 7);
        assert_eq!(full.full(), 7);
        for pressure in [60000., 32000., 13000.] {
            assert!(incremental.set(1, Some(pressure), Some("mm")).is_err());
            incremental.set(1, Some(pressure), Some("N")).unwrap();
            full.set(1, Some(pressure), Some("N")).unwrap();
            assert_eq!(incremental.incremental(), 3);
            assert_eq!(full.full(), 7);
            assert_eq!(incremental.cache, full.cache);
            let result = incremental.display(5).unwrap();
            let (number, unit) = result.split_once(' ').unwrap();
            assert!((number.parse::<f64>().unwrap() - pressure / 40000.).abs() < 1e-12);
            assert_eq!(unit, "MPa");
        }
        incremental.set(1, None, None).unwrap();
        assert_eq!(incremental.incremental(), 3);
        assert_eq!(incremental.incremental(), 0);
        let result = &incremental.cache[1]
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .datum;
        assert_eq!(result.scalar().unwrap().number, 40000.);
    }

    #[test]
    fn native_calculus_preserves_outer_bindings() {
        let xml = r#"
            <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                       xmlns:m="http://schemas.mathsoft.com/math30">
              <regions>
                <region top="1"><math><m:define><m:id>j</m:id><m:real>3</m:real></m:define></math></region>
                <region top="2"><math><m:define>
                  <m:function><m:id>f</m:id><m:boundVars><m:id>p</m:id></m:boundVars></m:function>
                  <m:apply><m:summation/>
                    <m:lambda><m:boundVars><m:id>j</m:id></m:boundVars>
                      <m:apply><m:derivative/>
                        <m:lambda><m:boundVars><m:id>j</m:id></m:boundVars>
                          <m:apply><m:mult/><m:id>p</m:id>
                            <m:apply><m:pow/><m:id>j</m:id><m:real>2</m:real></m:apply>
                          </m:apply>
                        </m:lambda>
                      </m:apply>
                    </m:lambda>
                    <m:bounds><m:real>1</m:real><m:id>j</m:id></m:bounds>
                  </m:apply>
                </m:define></math></region>
                <region top="3"><math><m:eval>
                  <m:apply><m:id>f</m:id><m:real>2</m:real></m:apply>
                </m:eval></math></region>
                <region top="4"><math><m:eval><m:real>42</m:real></m:eval></math></region>
              </regions>
            </worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        assert_eq!(sheet.full(), 4);
        assert_eq!(sheet.display_with_precision(2, Some(8)).unwrap(), "24");
        sheet.set(0, Some(4.), None).unwrap();
        assert_eq!(sheet.incremental(), 3);
        assert_eq!(sheet.display_with_precision(2, Some(8)).unwrap(), "40");
    }

    #[test]
    fn native_calculus_higher_derivative_and_range_operators() {
        let xml = r#"
          <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
              xmlns:m="http://schemas.mathsoft.com/math30"><regions>
            <region top="1"><math><m:define><m:id>x</m:id><m:real>2</m:real></m:define></math></region>
            <region top="2"><math><m:define><m:id>n</m:id><m:real>3</m:real></m:define></math></region>
            <region top="3"><math><m:eval><m:apply><m:derivative/>
              <m:lambda><m:boundVars><m:id>x</m:id></m:boundVars>
                <m:apply><m:pow/><m:id>x</m:id><m:real>5</m:real></m:apply>
              </m:lambda><m:degree><m:id>n</m:id></m:degree>
            </m:apply></m:eval></math></region>
            <region top="4"><math><m:define><m:id>j</m:id>
              <m:range><m:real>2</m:real><m:real>1.5</m:real><m:real>1</m:real></m:range>
            </m:define></math></region>
            <region top="5"><math><m:eval><m:apply><m:summation/>
              <m:lambda><m:boundVars><m:id>j</m:id></m:boundVars>
                <m:apply><m:mult/><m:id>j</m:id><m:id>x</m:id></m:apply>
              </m:lambda>
            </m:apply></m:eval></math></region>
            <region top="6"><math><m:eval><m:apply><m:product/>
              <m:lambda><m:boundVars><m:id>j</m:id></m:boundVars><m:id>j</m:id></m:lambda>
            </m:apply></m:eval></math></region>
            <region top="7"><math><m:eval><m:apply><m:summation/>
              <m:lambda><m:boundVars><m:id>x</m:id></m:boundVars><m:id>x</m:id></m:lambda>
            </m:apply></m:eval></math></region>
          </regions></worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let derivative =
            |sheet: &Sheet| sheet.datum_for_export(2).unwrap().scalar().unwrap().number;
        assert!((derivative(&sheet) - 240.).abs() < 1e-4);
        assert_eq!(sheet.display(4).unwrap(), "9");
        assert_eq!(sheet.display(5).unwrap(), "3");
        assert!(sheet
            .display(6)
            .unwrap_err()
            .contains("переменной диапазона"));
        sheet.set(0, Some(1.), None).unwrap();
        assert_eq!(sheet.incremental(), 4);
        assert!((derivative(&sheet) - 60.).abs() < 1e-4);
        assert_eq!(sheet.display(4).unwrap(), "4.5");
        sheet.set(1, Some(2.), None).unwrap();
        assert_eq!(sheet.incremental(), 2);
        assert!((derivative(&sheet) - 20.).abs() < 1e-6);
    }

    #[test]
    fn vector_product_without_bound_variable_tracks_changed_input() {
        let xml = r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
            xmlns:m="http://schemas.mathsoft.com/math30"><regions>
          <region region-id="1" top="1"><math><m:define><m:id>x</m:id><m:real>2</m:real></m:define></math></region>
          <region region-id="2" top="2"><math><m:define><m:id>v</m:id><m:matrix rows="3" cols="1">
            <m:id>x</m:id><m:real>3</m:real><m:real>4</m:real></m:matrix></m:define></math></region>
          <region region-id="3" top="3"><math><m:eval><m:apply><m:product/><m:id>v</m:id></m:apply></m:eval></math></region>
          <region region-id="4" top="4"><math><m:eval><m:apply><m:id>prod</m:id><m:id>v</m:id></m:apply></m:eval></math></region>
        </regions></worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        for index in [2, 3] {
            assert_eq!(sheet.display(index).unwrap(), "24");
        }
        sheet.set_input(0, Some(-5.), None).unwrap();
        sheet.incremental();
        for index in [2, 3] {
            assert_eq!(sheet.display(index).unwrap(), "-60");
        }
    }

    #[test]
    fn native_calculus_vector_sum_preserves_units() {
        let xml = r#"
          <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
              xmlns:m="http://schemas.mathsoft.com/math30"><regions>
            <region top="1"><math><m:eval><m:apply><m:vectorSum/>
              <m:matrix rows="2" cols="1">
                <m:apply><m:mult/><m:real>2</m:real><m:id>m</m:id></m:apply>
                <m:apply><m:mult/><m:real>3</m:real><m:id>m</m:id></m:apply>
              </m:matrix>
            </m:apply></m:eval></math></region>
            <region top="2"><math><m:eval><m:apply><m:vectorSum/>
              <m:matrix rows="2" cols="2"><m:real>1</m:real><m:real>2</m:real>
                <m:real>3</m:real><m:real>4</m:real></m:matrix>
            </m:apply></m:eval></math></region>
          </regions></worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert_eq!(sheet.display(0).unwrap(), "5 m");
        assert!(sheet.display(1).unwrap_err().contains("требует вектор"));
    }

    #[test]
    fn oscillating_tail_distinguishes_conditional_convergence_from_divergence() {
        let xml = include_str!("../fixtures/calculus-oscillating-tail.xmcd");
        for tolerance in ["0.001", "0.000001", "0.000000001"] {
            let source = xml.replace("<regions>", &format!(
                r#"<regions><region region-id="10" top="1"><math><m:define><m:id>TOL</m:id><m:real>{tolerance}</m:real></m:define></math></region>"#
            ));
            let mut sheet = Sheet::import(&source).unwrap();
            sheet.full();
            let value = |index| {
                sheet
                    .datum_for_export(index)
                    .unwrap()
                    .scalar()
                    .unwrap()
                    .number
            };
            assert!((value(4) - std::f64::consts::FRAC_PI_2).abs() < 1e-8);
            assert!(sheet.display(5).unwrap_err().contains("не сошёлся"));
            assert!((value(6) - 0.5).abs() < tolerance.parse::<f64>().unwrap());
        }
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn oscillating_tail_handles_frequency_orientation_and_nondecaying_envelopes() {
        let sheet = integral_test_sheet(&[
            "f(x) := sin(2*x)/x",
            "g(x) := sin(x)*(1+1/x)",
            "a := integ(f, 0, inf)",
            "b := integ(f, inf, 0)",
            "c := integ(f, -inf, 0)",
            "d := integ(f, -inf, inf)",
            "bad := integ(g, 0, inf)",
            "q := integ_estimate(f, 0, inf)",
            "residual(x) := sin(x)*(0.01+1/x)",
            "alsoBad := integ(residual, 0, inf)",
        ]);
        for (index, sign) in [(2, 1.), (3, -1.), (4, 1.), (5, 2.)] {
            let value = sheet.datum_for_export(index).unwrap().scalar().unwrap();
            assert!((value.number - sign * std::f64::consts::FRAC_PI_2).abs() < 1e-8);
        }
        assert!(sheet.display(6).unwrap_err().contains("не сошёлся"));
        assert!(sheet.display(9).unwrap_err().contains("не сошёлся"));
        let pair = sheet.datum_for_export(7).unwrap().vector_values().unwrap();
        assert!((pair[0].number - std::f64::consts::FRAC_PI_2).abs() < 1e-8);
        assert!(pair[1].number >= 0. && pair[1].number < 1e-8);
    }

    #[test]
    fn native_calculus_explicit_quadrature_methods() {
        // Mathcad 15, TOL=0.001. Check the forced method separately from
        // the cached algorithm hint that accompanies automatic selection.
        let evaluate = |method: &str, body: &str, end: &str, auto: bool| {
            let xml = format!(
                r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
              xmlns:m="http://schemas.mathsoft.com/math30"><regions>
              <region region-id="1" top="1"><math><m:eval><m:apply>
                <m:integral auto-algorithm="{auto}" algorithm="{method}"/>
                <m:lambda><m:boundVars><m:id>x</m:id></m:boundVars>{body}</m:lambda>
                <m:bounds><m:real>0</m:real>{end}</m:bounds>
              </m:apply></m:eval></math></region></regions></worksheet>"#
            );
            let mut sheet = Sheet::import(&xml).unwrap();
            sheet.full();
            sheet
                .datum_for_export(0)?
                .scalar()
                .map(|value| value.number)
        };
        let one = "<m:real>1</m:real>";
        let square = "<m:apply><m:pow/><m:id>x</m:id><m:real>2</m:real></m:apply>";
        let sine = "<m:apply><m:id>sin</m:id><m:id>x</m:id></m:apply>";
        let sinc = format!("<m:apply><m:div/>{sine}<m:id>x</m:id></m:apply>");
        let decay = "<m:apply><m:id>exp</m:id><m:apply><m:neg/><m:id>x</m:id></m:apply></m:apply>";
        for (method, body, end, expected) in [
            ("equal-interval", square, one, 1. / 3.),
            ("oscillating", sine, "<m:real>2</m:real>", 1.41614683654715),
            (
                "oscillating",
                sinc.as_str(),
                "<m:real>100</m:real>",
                1.56222546501198,
            ),
            ("infinite", decay, "<m:id>∞</m:id>", 0.999999999701826),
        ] {
            let got = evaluate(method, body, end, false).unwrap();
            assert!((got - expected).abs() < 1e-5, "{method} {got}");
        }
        assert!(evaluate("infinite", square, one, false)
            .unwrap_err()
            .contains("бесконечного"));
        assert!(evaluate("unsupported", square, one, false).is_err());
        assert!((evaluate("infinite", square, one, true).unwrap() - 1. / 3.).abs() < 1e-10);
    }

    #[test]
    fn interior_singularities_in_worksheet_operator_use_outer_bounds() {
        let xml = r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
            xmlns:m="http://schemas.mathsoft.com/math30"><regions>
          <region region-id="1" top="1"><math><m:define><m:id>upper</m:id><m:real>1</m:real></m:define></math></region>
          <region region-id="2" top="2"><math><m:eval><m:apply><m:integral algorithm="limit-end-points"/>
            <m:lambda><m:boundVars><m:id>x</m:id></m:boundVars>
              <m:apply><m:div/><m:real>1</m:real><m:apply><m:id>sqrt</m:id>
                <m:apply><m:id>abs</m:id><m:id>x</m:id></m:apply>
              </m:apply></m:apply>
            </m:lambda><m:bounds><m:real>-1</m:real><m:id>upper</m:id></m:bounds>
          </m:apply></m:eval></math></region>
        </regions></worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert_eq!(sheet.display(1).unwrap(), "4");
        sheet.set_input(0, Some(4.), None).unwrap();
        sheet.incremental();
        assert_eq!(sheet.display(1).unwrap(), "6");
    }

    #[test]
    fn interior_singularities_converge_independently_on_both_sides() {
        let xml = include_str!("../fixtures/calculus-interior-singularity.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        for index in [2, 4, 8] {
            let value = sheet.datum_for_export(index).unwrap().scalar().unwrap();
            assert!((value.number - 4.).abs() < 1e-10, "{index}: {value}");
        }
        for index in [3, 5] {
            assert!(sheet.display(index).unwrap_err().contains("не сошёлся"));
        }
    }

    #[cfg(feature = "mcp")]
    fn integral_test_sheet(formulas: &[&str]) -> Sheet {
        let mut xml = crate::BLANK.to_owned();
        for (index, formula) in formulas.iter().enumerate() {
            xml = crate::editing::insert_region(
                &xml,
                12.,
                index as f32 * 25.,
                crate::editing::NewRegion::Formula(formula),
            )
            .unwrap()
            .0;
        }
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        sheet
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn interior_singularities_offset_reversed_bounds_and_divergence() {
        let sheet = integral_test_sheet(&[
            "f(x) := 1/sqrt(abs(x))",
            "pole(x) := 1/x",
            "shifted(x) := 1/sqrt(abs(x-0.25))",
            "a := integ_singular(f, -1, 2)",
            "b := integ(f, 2, -1)",
            "c := integ_singular(shifted, 0, 1)",
            "d := integ(pole, -1, 1)",
            "e := integ_singular(pole, 1, -1)",
        ]);
        let expected = 2. * (1. + 2_f64.sqrt());
        for (i, want) in [(3, expected), (4, -expected), (5, 1. + 3_f64.sqrt())] {
            let got = sheet.datum_for_export(i).unwrap().scalar().unwrap();
            assert!((got.number - want).abs() < 1e-8, "{i}: {got}");
        }
        for index in [6, 7] {
            assert!(sheet.display(index).unwrap_err().contains("не сошёлся"));
        }
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn integral_breakpoints_follow_edits_and_reject_invalid_bounds() {
        let mut sheet = integral_test_sheet(&[
            "split := 0.3",
            "weak(x) := 1/sqrt(abs(x-split))",
            "area := integ_singular(weak, 0, 1, split)",
            "back := integ_singular(weak, 1, 0, split)",
            "outside := integ_singular(weak, 0, 1, 1.2)",
            "wrong := integ_singular(weak, 0, 1, 0.3*m)",
            "edge := integ_singular(weak, 0, 1, 0)",
            "bad := integ_singular(weak, 0, inf, split)",
        ]);
        for point in [0.3_f64, 0.61] {
            if point != 0.3 {
                sheet.set(0, Some(point), None).unwrap();
                sheet.incremental();
            }
            let expected = 2. * (point.sqrt() + (1. - point).sqrt());
            for (index, want) in [(2, expected), (3, -expected)] {
                let got = sheet.datum_for_export(index).unwrap().scalar().unwrap();
                assert!((got.number - want).abs() < 1e-8, "{index}: {got}");
            }
        }
        for index in 4..=7 {
            let error = sheet.display(index).unwrap_err();
            assert!(error.contains("разбиени"), "{index}: {error}");
        }
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn integral_breakpoints_accept_vectors_and_preserve_units() {
        let sheet = integral_test_sheet(&[
            "peaks(x) := 1/sqrt(abs(x-0.2))+1/sqrt(abs(x-0.7))",
            "points := [0.7; 0.2; 0.7]",
            "forward := integ_singular(peaks, 0, 1, points)",
            "backward := integ_singular(peaks, 1, 0, [0.2, 0.7])",
            "length(x) := 1/sqrt(abs(x/m-0.3))",
            "area := integ_singular(length, 0*m, 1*m, 30*cm)",
            "invalid := integ_singular(peaks, 0, 1, [0.1, 0.2; 0.3, 0.4])",
            "imaginary := integ_singular(peaks, 0, 1, 0.3*i)",
        ]);
        let expected = 2. * (0.2_f64.sqrt() + 0.8_f64.sqrt() + 0.7_f64.sqrt() + 0.3_f64.sqrt());
        for (index, want) in [(2, expected), (3, -expected)] {
            let got = sheet.datum_for_export(index).unwrap().scalar().unwrap();
            assert!((got.number - want).abs() < 1e-6, "{index}: {got} != {want}");
        }
        let length = sheet.datum_for_export(5).unwrap().scalar().unwrap();
        assert!(length.compatible(Value::constant("m").unwrap()));
        assert!((length.number - 2. * (0.3_f64.sqrt() + 0.7_f64.sqrt())).abs() < 1e-8);
        for index in [6, 7] {
            let error = sheet.display(index).unwrap_err();
            assert!(error.contains("разбиени"), "{index}: {error}");
        }
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn interior_singularities_reject_poles_even_with_loose_tolerance() {
        let sheet = integral_test_sheet(&[
            "TOL := 0.2",
            "odd(x) := 1/(x-0.3)",
            "pole(x) := 1/abs(x)",
            "a := integ_singular(odd, 0, 1, 0.3)",
            "b := integ(pole, -1, 2)",
            "c := integ_singular(pole, -1, 1)",
            "constant(x) := 1/0",
            "d := integ(constant, -1, 1)",
        ]);
        for index in 3..=5 {
            assert!(sheet.display(index).unwrap_err().contains("не сошёлся"));
        }
        let error = sheet.display(7).unwrap_err();
        assert!(error.contains("деление на ноль"), "{error}");
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn integral_estimate_recalculates_both_entries_with_tol() {
        let mut sheet = integral_test_sheet(&[
            "TOL := 0.1",
            "peak(x) := 1/(1+1000000*(x-0.134)^2)",
            "result := integ_estimate(peak, 0, 1)",
            "area := integ(peak, 0, 1)",
            "delta := result[1]",
        ]);
        let expected = (866_f64.atan() + 134_f64.atan()) / 1000.;
        let mut loose = None;
        for tol in [0.1, 1e-10] {
            if tol != 0.1 {
                sheet.set(0, Some(tol), None).unwrap();
                sheet.incremental();
            }
            let result = sheet.datum_for_export(2).unwrap().vector_values().unwrap();
            assert_eq!(result.len(), 2);
            assert_eq!(
                result[0],
                sheet.datum_for_export(3).unwrap().scalar().unwrap()
            );
            assert_eq!(
                result[1],
                sheet.datum_for_export(4).unwrap().scalar().unwrap()
            );
            let estimate = result[1].real_scalar().unwrap();
            assert!(estimate > 0. && estimate.is_finite());
            let actual = (result[0].number - expected).abs();
            if let Some((old_delta, old_error)) = loose {
                assert!(estimate < old_delta && actual < old_error, "{result:?}");
                assert!(actual < 1e-11);
            }
            loose = Some((estimate, actual));
        }
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn integral_estimate_tracks_units_reversal_and_improper_limits() {
        let sheet = integral_test_sheet(&[
            "f(x) := x",
            "g(x) := 1/(1+x^2)",
            "h(x) := 1/sqrt(abs(x-0.3))",
            "forward := integ_estimate(f, 0*m, 3*m)",
            "reverse := integ_estimate(f, 3*m, 0*m)",
            "whole := integ_estimate(g, -inf, inf)",
            "half := integ_estimate(g, inf, 0)",
            "singular := integ_estimate(h, 0, 1, 0.3)",
            "zero := integ_estimate(f, 2*m, 2*m)",
            "odd(x) := 1/x",
            "fail := integ_estimate(odd, -1, 1)",
        ]);
        let m = Value::constant("m").unwrap();
        let square = m.binary("mult", m).unwrap();
        for (index, want) in [
            (3, 4.5),
            (4, -4.5),
            (5, std::f64::consts::PI),
            (6, -std::f64::consts::FRAC_PI_2),
            (7, 2. * (0.3_f64.sqrt() + 0.7_f64.sqrt())),
            (8, 0.),
        ] {
            let pair = sheet
                .datum_for_export(index)
                .unwrap()
                .vector_values()
                .unwrap();
            assert_eq!(pair.len(), 2);
            assert!((pair[0].number - want).abs() < 1e-8, "{index}: {pair:?}");
            assert!(pair[0].compatible(pair[1]));
            assert!(pair[1].number >= 0. && pair[1].imaginary == 0.);
            if matches!(index, 3 | 4 | 8) {
                assert!(pair[1].compatible(square));
            }
            if index == 8 {
                assert_eq!(pair[1].number, 0.);
            }
        }
        assert!(sheet.display(10).unwrap_err().contains("не сошёлся"));
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn improper_integrals_survive_formula_round_trip() {
        let formulas = [
            "f(x) := 1/sqrt(x)",
            "g(x) := 1/sqrt(x*(1-x))",
            "h(x) := 1/(1+x^2)",
            "q(x) := x/(1+x^2)",
            "endpoint := integ_singular(f, 0, 4)",
            "both := integ_singular(g, 1, 0)",
            "left := integ(h, -inf, 0)",
            "right := integ(h, ∞, 0)",
            "whole := integ(h, -∞, inf)",
            "diverges := integ(q, -inf, inf)",
            "same := integ(h, inf, inf)",
            "inf := 1",
            "finite := integ(h, 0, inf)",
        ];
        let sheet = integral_test_sheet(&formulas);
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
        for (index, expected) in [
            (4, 4.),
            (5, -PI),
            (6, FRAC_PI_2),
            (7, -FRAC_PI_2),
            (8, PI),
            (12, FRAC_PI_4),
        ] {
            let actual = sheet
                .datum_for_export(index)
                .unwrap()
                .scalar()
                .unwrap()
                .number;
            assert!((actual - expected).abs() < 1e-8, "{index}: {actual}");
        }
        assert!(sheet.display(9).unwrap_err().contains("не сошёлся"));
        assert!(sheet.display(10).unwrap_err().contains("пределы совпадают"));
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn calculus_integrals_follow_tol_and_method() {
        let formulas = [
            "TOL := 0.1",
            "peak(x) := 1/(1+1000000*(x-0.134)^2)",
            "smooth(x) := exp(-x^2)",
            "area := integ(peak, 0, 1)",
            "r := integ_romberg(smooth, 10, 0)",
            "tail := integ(smooth, 0, inf)",
        ];
        let mut sheet = integral_test_sheet(&formulas);
        let value = |sheet: &Sheet, index| {
            sheet
                .datum_for_export(index)
                .unwrap()
                .scalar()
                .unwrap()
                .number
        };
        let expected = (866_f64.atan() + 134_f64.atan()) / 1000.;
        let loose_error = (value(&sheet, 3) - expected).abs();
        assert!(loose_error < 0.001);
        sheet.set(0, Some(1e-10), None).unwrap();
        assert_eq!(sheet.incremental(), 4);
        let strict_error = (value(&sheet, 3) - expected).abs();
        assert!(
            strict_error < 1e-11 && strict_error < loose_error,
            "{loose_error} -> {strict_error}"
        );
        let gaussian = std::f64::consts::PI.sqrt() / 2.;
        assert!((value(&sheet, 4) + gaussian).abs() < 1e-10);
        assert!((value(&sheet, 5) - gaussian).abs() < 1e-10);
        sheet.set(0, Some(0.), None).unwrap();
        sheet.incremental();
        for index in 3..6 {
            assert!(sheet.display(index).unwrap_err().contains("TOL"));
        }
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn adams_table_preserves_grid_and_refines_with_tol() {
        let mut sheet = integral_test_sheet(&[
            "TOL := 0.1",
            "D(t,Y) := Y[0]",
            "A := Adams(1, 0, 1, 4, D)",
            "B := Adams(1, 1, 0, 1, D)",
            "endval := A[4,1]",
            "back := B[1,1]",
            "mid := A[2,0]",
            "outside := A[5,0]",
        ]);
        let number = |s: &Sheet, i| s.datum_for_export(i).unwrap().scalar().unwrap().number;
        let loose = (number(&sheet, 4) - std::f64::consts::E).abs();
        assert!(loose < 0.001);
        assert_eq!(number(&sheet, 6), 0.5);
        assert!(sheet.display(7).is_err());
        sheet.set(0, Some(1e-10), None).unwrap();
        sheet.incremental();
        let strict = (number(&sheet, 4) - std::f64::consts::E).abs();
        assert!(strict < loose && strict < 1e-9);
        assert!((number(&sheet, 5) - (-1_f64).exp()).abs() < 1e-9);
        sheet.set(0, Some(0.), None).unwrap();
        sheet.incremental();
        assert!(sheet.display(2).unwrap_err().contains("TOL"));
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn adams_table_coupled_system_and_dimensional_state() {
        let sheet = integral_test_sheet(&[
            "TOL := 0.000000001",
            "D(t,Y) := [Y[1]; -Y[0]]",
            "A := Adams([0;1], 0, 1, 10, D)",
            "position := A[10,1]",
            "speed := A[10,2]",
            "V(t,Y) := 2*m/s",
            "B := Adams(3*m, 1*s, 4*s, 5, V)",
            "distance := B[5,1]",
            "time := B[5,0]",
            "bad := Adams(1,0,1,0,V)",
        ]);
        for (index, expected) in [(3, 1_f64.sin()), (4, 1_f64.cos())] {
            let got = sheet.datum_for_export(index).unwrap().scalar().unwrap();
            assert!((got.number - expected).abs() < 1e-8, "{got}");
        }
        assert_eq!(sheet.display(7).unwrap(), "9 m");
        assert_eq!(sheet.display(8).unwrap(), "4 s");
        assert!(sheet.display(9).is_err());
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn mathcad_ode_tables_follow_tol_and_accept_scalar_initial_value() {
        let formulas = [
            "TOL := 0.1",
            "D(t, Y) := Y[0]",
            "fixed := rkfixed(1, 0, 1, 20, D)",
            "adaptive := Rkadapt(1, 0, 1, 1, D)",
            "reverse := Rkadapt(1, 1, 0, 4, D)",
            "f := fixed[20, 1]",
            "a := adaptive[1, 1]",
            "r := reverse[4, 1]",
        ];
        let mut xml = crate::BLANK.to_owned();
        for (index, formula) in formulas.iter().enumerate() {
            xml = crate::editing::insert_region(
                &xml,
                12.,
                index as f32 * 25.,
                crate::editing::NewRegion::Formula(formula),
            )
            .unwrap()
            .0;
        }
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let value = |sheet: &Sheet, index| {
            sheet
                .datum_for_export(index)
                .unwrap()
                .scalar()
                .unwrap()
                .number
        };
        let expected = std::f64::consts::E;
        let loose_error = (value(&sheet, 6) - expected).abs();
        assert!((value(&sheet, 5) - expected).abs() < 1e-6);
        sheet.set(0, Some(1e-10), None).unwrap();
        assert_eq!(sheet.incremental(), 5);
        let strict_error = (value(&sheet, 6) - expected).abs();
        assert!(
            strict_error < 1e-8 && strict_error < loose_error,
            "{loose_error} -> {strict_error}"
        );
        assert!((value(&sheet, 7) - 1. / expected).abs() < 1e-9);
        sheet.set(0, Some(0.), None).unwrap();
        sheet.incremental();
        assert!(sheet.display(3).unwrap_err().contains("TOL"));
        assert!((value(&sheet, 5) - expected).abs() < 1e-6);
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn ode_steps_preserve_time_and_state_units() {
        let formulas = [
            "D(t, Y) := [Y[1]; -9.81*m/s^2 + t*0*m/s^3]",
            "motion := Rkadapt([10*m; 1*m/s], 0*s, 2*s, 4, D)",
            "clock := motion[4, 0]",
            "position := motion[4, 1]",
            "velocity := motion[4, 2]",
            "speed(t, y) := 2*m/s",
            "distance := odesolve(speed, 0*s, 1*m, 3*s, 10)",
        ];
        let mut xml = crate::BLANK.to_owned();
        for (index, formula) in formulas.iter().enumerate() {
            xml = crate::editing::insert_region(
                &xml,
                12.,
                index as f32 * 25.,
                crate::editing::NewRegion::Formula(formula),
            )
            .unwrap()
            .0;
        }
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let metre = Value::constant("m").unwrap();
        let second = Value::constant("s").unwrap();
        for (index, value, unit) in [
            (2, 2., second),
            (3, -7.62, metre),
            (4, -18.62, metre.binary("div", second).unwrap()),
            (6, 7., metre),
        ] {
            let actual = sheet.datum_for_export(index).unwrap().scalar().unwrap();
            assert!(actual.compatible(unit));
            assert!((actual.number - value).abs() < 1e-9, "{index}: {actual}");
        }
    }

    #[test]
    fn mathcad_ode_native_row_and_column_respect_array_origin() {
        let xml = r#"
          <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
              xmlns:m="http://schemas.mathsoft.com/math30"><regions>
            <region top="1"><math><m:define><m:id>ORIGIN</m:id><m:real>1</m:real></m:define></math></region>
            <region top="2"><math><m:define><m:id>A</m:id>
              <m:matrix rows="2" cols="2"><m:real>1</m:real><m:real>2</m:real>
                <m:real>3</m:real><m:real>4</m:real></m:matrix>
            </m:define></math></region>
            <region top="3"><math><m:eval><m:apply><m:matcol/><m:id>A</m:id><m:real>1</m:real></m:apply></m:eval></math></region>
            <region top="4"><math><m:eval><m:apply><m:matrow/><m:id>A</m:id><m:real>2</m:real></m:apply></m:eval></math></region>
          </regions></worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert_eq!(sheet.export_csv(2, ',', None).unwrap(), "1\n3\n");
        assert_eq!(sheet.export_csv(3, ',', None).unwrap(), "3,4\n");
    }

    #[test]
    fn native_ode_vector_outputs_recalculate_and_interpolate() {
        let xml = r#"
          <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
              xmlns:m="http://schemas.mathsoft.com/math30"><regions>
            <region top="1"><math><m:define><m:id>k</m:id><m:real>2</m:real></m:define></math></region>
            <region top="2"><math><m:id>Given</m:id></math></region>
            <region top="3"><math><m:apply><m:equal/>
              <m:apply><m:id>a'</m:id><m:id>t</m:id></m:apply>
              <m:apply><m:mult/><m:id>k</m:id><m:apply><m:id>a</m:id><m:id>t</m:id></m:apply></m:apply>
            </m:apply></math></region>
            <region top="4"><math><m:apply><m:equal/>
              <m:apply><m:derivative/><m:lambda><m:boundVars><m:id>t</m:id></m:boundVars>
                <m:apply><m:id>b</m:id><m:id>t</m:id></m:apply>
              </m:lambda></m:apply><m:real>2</m:real>
            </m:apply></math></region>
            <region top="5"><math><m:apply><m:equal/><m:apply><m:id>b</m:id><m:real>0</m:real></m:apply><m:real>0</m:real></m:apply></math></region>
            <region top="6"><math><m:apply><m:equal/><m:apply><m:id>a</m:id><m:real>0</m:real></m:apply><m:real>1</m:real></m:apply></math></region>
            <region top="7"><math><m:define>
              <m:matrix rows="2" cols="1"><m:id>f</m:id><m:id>g</m:id></m:matrix>
              <m:apply><m:Odesolve method="adaptive"/><m:sequence>
                <m:matrix rows="2" cols="1"><m:id>a</m:id><m:id>b</m:id></m:matrix>
                <m:id>t</m:id><m:real>1</m:real><m:real>100</m:real>
              </m:sequence></m:apply>
            </m:define></math></region>
            <region top="8"><math><m:eval><m:apply><m:id>f</m:id><m:real>0.505</m:real></m:apply></m:eval></math></region>
            <region top="9"><math><m:eval><m:apply><m:id>g</m:id><m:real>0.505</m:real></m:apply></m:eval></math></region>
            <region top="10"><math><m:eval><m:apply><m:id>g</m:id><m:real>1.5</m:real></m:apply></m:eval></math></region>
          </regions></worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let value = |sheet: &Sheet, index| {
            sheet
                .datum_for_export(index)
                .unwrap()
                .scalar()
                .unwrap()
                .number
        };
        assert!((value(&sheet, 7) - 1.01_f64.exp()).abs() < 2e-4);
        assert!((value(&sheet, 8) - 1.01).abs() < 1e-10);
        assert!(sheet.display(9).unwrap_err().contains("вне интервала"));
        sheet.set(0, Some(1.), None).unwrap();
        assert_eq!(sheet.incremental(), 5);
        assert!((value(&sheet, 7) - 0.505_f64.exp()).abs() < 3e-5);
    }

    #[test]
    fn ode_until_system_shares_event_time_across_components() {
        let mut sheet = Sheet::import(include_str!("../fixtures/ode-system-stop.xmcd")).unwrap();
        sheet.full();
        for level in [0.75, 0.5, 1., 2.5, 4., 0.75] {
            sheet.set(0, Some(level), None).unwrap();
            sheet.incremental();
            let t = level / 2.;
            for (i, expected) in [(3, t), (4, t * t), (5, level)] {
                let v = sheet.datum_for_export(i).unwrap().scalar().unwrap().number;
                assert!((v - expected).abs() < 1e-12, "{i}: {v}");
            }
        }
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn ode_until_vector_origin_units_and_reverse_direction() {
        let sheet = integral_test_sheet(&[
            "ORIGIN := 1",
            "D(t,Y) := [Y[2];2*m/s^2]",
            "A := odesolve_until(D,1*s,[1*m;2*m/s],0*s,2,1.5*m/s,-1,2)",
            "when := A[2,1]",
            "position := A[2,2]",
            "speed := A[2,3]",
            "bad := odesolve_until(D,1*s,[1*m;2*m/s],0*s,2,1.5*m/s,-1,3)",
            "units := odesolve_until(D,1*s,[1*m;2*m/s],0*s,2,1.5*m,-1,2)",
            "low := odesolve_until(D,1*s,[1*m;2*m/s],0*s,2,1.5*m/s,-1,0)",
            "start := odesolve_until(D,1*s,[1*m;2*m/s],0*s,2,2*m/s,0,2)",
            "first := start[1,2]",
            "past := start[2,2]",
            "B := odesolve_until(D,1*s,[1*m;2*m/s],0*s,2,0.5625*m)",
            "second := B[2,3]",
        ]);
        assert_eq!(sheet.display(3).unwrap(), "0.75 s");
        assert_eq!(sheet.display(4).unwrap(), "0.5625 m");
        assert_eq!(sheet.display(5).unwrap(), sheet.display(13).unwrap());
        assert!(sheet.display(6).unwrap_err().contains("компоненты"));
        assert!(sheet.display(7).unwrap_err().contains("размерности"));
        assert!(sheet.display(8).is_err());
        assert_eq!(sheet.display(10).unwrap(), "1 m");
        assert!(sheet.display(11).is_err());
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn ode_until_stops_before_pole_and_refines_inside_step() {
        let sheet = integral_test_sheet(&[
            "D(t,y) := 1/(1-t)",
            "full := odesolve_table(D,0,0,2,200)",
            "part := odesolve_until(D,0,0,2,200,0.5,1)",
            "hit := ode_event(part,0.5,1)",
            "endtime := part[40,0]",
            "level := part[40,1]",
            "beyond := part[41,0]",
            "P(t,y) := 2*t",
            "A := odesolve_until(P,0,0,2,2,0.25)",
            "time := A[1,0]",
            "extra := A[2,0]",
        ]);
        assert!(sheet.display(1).is_err());
        assert!(sheet.display(2).is_ok(), "{:?}", sheet.display(2));
        for index in [3, 4] {
            let time = sheet
                .datum_for_export(index)
                .unwrap()
                .scalar()
                .unwrap()
                .number;
            assert!((time - (1. - (-0.5_f64).exp())).abs() < 1e-9, "{time}");
        }
        assert_eq!(sheet.display(5).unwrap(), "0.5");
        assert!(sheet.display(6).is_err());
        assert_eq!(sheet.display(9).unwrap(), "0.5");
        assert!(sheet.display(10).is_err());
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn ode_until_reverse_units_directions_and_endpoints() {
        let sheet = integral_test_sheet(&[
            "V(t,y) := 2*m/s",
            "A := odesolve_until(V,3*s,7*m,0*s,3,4*m,-1)",
            "when := A[2,0]",
            "where := A[2,1]",
            "wrong := odesolve_until(V,3*s,7*m,0*s,3,4*m,1)",
            "units := odesolve_until(V,3*s,7*m,0*s,3,4*s)",
            "dir := odesolve_until(V,3*s,7*m,0*s,3,4*m,2)",
            "F(t,y) := 1",
            "start := odesolve_until(F,0,1,1,4,1)",
            "extra := start[1,0]",
            "finish := odesolve_until(F,0,1,1,4,2)",
            "last := finish[4,0]",
            "miss := odesolve_until(F,0,1,1,4,3)",
            "zero := odesolve_until(F,0,1,1,0,2)",
        ]);
        assert_eq!(sheet.display(2).unwrap(), "1.5 s");
        assert_eq!(sheet.display(3).unwrap(), "4 m");
        assert!(sheet.display(4).unwrap_err().contains("направлении"));
        assert!(sheet.display(5).unwrap_err().contains("размерности"));
        assert!(sheet.display(6).unwrap_err().contains("направление"));
        assert!(sheet.display(8).is_ok());
        assert!(sheet.display(9).is_err());
        assert_eq!(sheet.display(11).unwrap(), "1");
        assert!(sheet.display(12).unwrap_err().contains("не достигнут"));
        assert!(sheet.display(13).is_err());
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn native_ode_event_table_units_reverse_and_validation() {
        let formulas = [
            "rate(t,y) := 2*m/s",
            "path := odesolve_table(rate, 3*s, 7*m, 0*s, 3)",
            "ode_event(path, 4*m, -1) =",
            "ode_event(path, 4*s) =",
            "ode_event(path, 4*m, 2) =",
            "ode_event([0,0;1,2;2,0],1,-1) =",
            "ode_event([0,0;1,2;1,3],1) =",
            "ode_event([0,0;1,2;2,0],1) =",
            "ode_event([0,0;1,0;2,1],0) =",
        ];
        let mut xml = crate::BLANK.to_owned();
        for (i, formula) in formulas.iter().enumerate() {
            xml = crate::editing::insert_region(
                &xml,
                12.,
                i as f32 * 25.,
                crate::editing::NewRegion::Formula(formula),
            )
            .unwrap()
            .0;
        }
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let t = sheet.datum_for_export(2).unwrap().scalar().unwrap();
        assert!(t.compatible(Value::constant("s").unwrap()));
        assert!((t.number - 1.5).abs() < 1e-10);
        assert!(sheet.display(3).unwrap_err().contains("размерности"));
        assert!(sheet.display(4).unwrap_err().contains("направление"));
        assert_eq!(sheet.display(5).unwrap(), "1.5");
        assert!(sheet.display(6).unwrap_err().contains("монотонным"));
        assert_eq!(sheet.display(7).unwrap(), "0.5");
        assert_eq!(sheet.display(8).unwrap(), "0");
    }

    #[test]
    fn native_ode_prefix_call_matches_named_solution_and_tracks_dependencies() {
        let xml=include_str!("../fixtures/ode-parameters.xmcd").replace("</regions>",r#"
            <region region-id="11" top="495"><math><m:eval><m:apply fixity="prefix">
                <m:apply><m:id>fy</m:id><m:id>k</m:id></m:apply><m:parens><m:real>1</m:real></m:parens>
            </m:apply></m:eval></math></region>
            <region region-id="12" top="540"><math><m:eval><m:apply fixity="prefix">
                <m:apply><m:id>g</m:id><m:real>1</m:real></m:apply><m:parens><m:real>0</m:real></m:parens>
            </m:apply></m:eval></math></region></regions>"#);
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let value = |s: &Sheet, i| s.datum_for_export(i).unwrap().scalar().unwrap().number;
        assert_eq!(value(&sheet, 8), value(&sheet, 10));
        assert!(sheet
            .display(11)
            .unwrap_err()
            .contains("не является функцией"));
        sheet.set(0, Some(2.), None).unwrap();
        sheet.incremental();
        assert_eq!(value(&sheet, 8), value(&sheet, 10));
        assert!((value(&sheet, 10) - (1. - (-2_f64).exp())).abs() < 1e-5);
    }

    #[test]
    fn native_ode_parameters_shadow_sheet_names_and_isolate_calls() {
        let xml = include_str!("../fixtures/ode-parameters.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let value = |s: &Sheet, i| s.datum_for_export(i).unwrap().scalar().unwrap().number;
        let independent = value(&sheet, 9);
        assert!((independent - (1. - (-1_f64).exp())).abs() < 1e-5);
        assert!((value(&sheet, 8) - 1.).abs() < 1e-5);
        sheet.set(0, Some(2.), None).unwrap();
        assert_eq!(sheet.incremental(), 3);
        assert!((value(&sheet, 8) - (1. - (-2_f64).exp())).abs() < 1e-5);
        assert_eq!(value(&sheet, 9), independent);
        sheet.set(1, Some(0.), None).unwrap();
        sheet.incremental();
        for index in [6, 7] {
            assert!(sheet.display(index).unwrap_err().contains("TOL"));
        }
        sheet.set(1, Some(1e-5), None).unwrap();
        sheet.incremental();
        assert_eq!(value(&sheet, 9), independent);
    }

    #[test]
    fn native_ode_parameters_bind_initial_value_end_and_grid() {
        let xml = include_str!("../fixtures/ode-parameters.xmcd")
            .replace(
                "<m:id>k</m:id></m:boundVars>",
                "<m:id>k</m:id><m:id>p</m:id><m:id>n</m:id></m:boundVars>",
            )
            .replace(
                "<m:real>0</m:real></m:apply><m:real>0</m:real>",
                "<m:real>0</m:real></m:apply><m:id>p</m:id>",
            )
            .replace(
                "<m:real>1</m:real><m:real>10</m:real>",
                "<m:id>p</m:id><m:id>n</m:id>",
            )
            .replace(
                "<m:id>fy</m:id><m:id>k</m:id>",
                "<m:id>fy</m:id><m:real>1</m:real><m:real>2</m:real><m:real>10</m:real>",
            );
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let y = sheet.datum_for_export(8).unwrap().scalar().unwrap().number;
        assert!((y - (1. + (-1_f64).exp())).abs() < 1e-5);
        assert!(sheet.display(7).unwrap_err().contains("число аргументов"));
        assert!(sheet.display(9).is_err());
        for name in ["t", "y", "k"] {
            let bad = xml.replace(
                "<m:id>n</m:id></m:boundVars>",
                &format!("<m:id>{name}</m:id></m:boundVars>"),
            );
            let mut sheet = Sheet::import(&bad).unwrap();
            sheet.full();
            assert!(sheet.display(5).unwrap_err().contains("разных параметров"));
        }
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn bdf_table_resolves_nonlinear_layer_at_every_output_time() {
        let mut sheet = integral_test_sheet(&[
            "TOL := 0.0000001",
            "k := 1000",
            "D(t,Y) := k*(1-Y[0])*(1-Y[0])",
            "A := BDF(0,0,1,10,D)",
        ]);
        let mut failures = Vec::new();
        for tol in [1e-7, 1e-6, 1e-5] {
            for k in [1000., 7., 30., 0.1, 1., 200., 500.] {
                sheet.set(1, Some(k), None).unwrap();
                sheet.set(0, Some(tol), None).unwrap();
                sheet.incremental();
                assert!(sheet.display(3).is_ok(), "{tol}: {:?}", sheet.display(3));
                let (rows, cols, table) =
                    sheet.datum_for_export(3).unwrap().as_real_matrix().unwrap();
                assert_eq!((rows, cols), (11, 2));
                for row in 0..=10 {
                    let t = row as f64 / 10.;
                    let exact = k * t / (1. + k * t);
                    assert!((table[2 * row] - t).abs() < 1e-14);
                    let actual = table[2 * row + 1];
                    if (actual - exact).abs() > tol {
                        failures.push((k, tol, t, (actual - exact) / tol));
                        break;
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{failures:?}");
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn bdf_table_accumulates_small_nonzero_rates() {
        let sheet = integral_test_sheet(&[
            "TOL := 0.001",
            "D(t,Y) := 0.000001",
            "A := BDF(0,0,1,1000,D)",
            "last := A[1000,1]",
        ]);
        let actual = sheet.datum_for_export(3).unwrap().scalar().unwrap().number;
        assert!((actual - 1e-6).abs() < 1e-16, "{actual}");
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn bdf_table_refines_at_requested_nodes_and_retries_singular_step() {
        let mut sheet = integral_test_sheet(&[
            "TOL := 0.01",
            "D(t,Y) := Y[0]",
            "A := BDF(1,0,4,4,D)",
            "last := A[4,1]",
            "mid := A[2,0]",
            "extra := A[5,0]",
        ]);
        let relative = |s: &Sheet| {
            (s.datum_for_export(3).unwrap().scalar().unwrap().number / 4_f64.exp() - 1.).abs()
        };
        let loose = relative(&sheet);
        assert!(loose < 0.01);
        assert_eq!(sheet.display(4).unwrap(), "2");
        assert!(sheet.display(5).is_err());
        sheet.set(0, Some(1e-5), None).unwrap();
        sheet.incremental();
        let strict = relative(&sheet);
        assert!(strict < loose && strict < 1e-5, "{strict}");
    }

    #[test]
    fn native_ode_auto_refines_nonlinear_initial_layer_without_exhausting_budget() {
        let doc = include_str!("../fixtures/ode-nonlinear.xmcd");
        let mut sheet = Sheet::import(doc).unwrap();
        sheet.full();
        for tolerance in [1e-7, 1e-6, 1e-5, 1e-7] {
            sheet.set(1, Some(tolerance), None).unwrap();
            sheet.incremental();
            assert!(
                sheet.display(5).is_ok(),
                "TOL={tolerance}: {:?}",
                sheet.display(5)
            );
            for (index, t) in [(6, 0.1), (7, 1.)] {
                let actual = sheet
                    .datum_for_export(index)
                    .unwrap()
                    .scalar()
                    .unwrap()
                    .number;
                let expected = 1000. * t / (1. + 1000. * t);
                assert!(
                    (actual - expected).abs() <= tolerance,
                    "TOL={tolerance}, t={t}: {actual} vs {expected}"
                );
            }
            assert_eq!(sheet.display(8).unwrap(), "42");
        }
    }

    #[test]
    fn native_ode_auto_backward_layer_preserves_grid_and_refuses_indistinguishable_times() {
        let xml = include_str!("../fixtures/ode-nonlinear.xmcd")
            .replace(">1000<", ">-1000<")
            .replace(">0.1<", ">-0.1<")
            .replace(
                "<m:real>1</m:real><m:real>10</m:real>",
                "<m:real>-1</m:real><m:real>10</m:real>",
            )
            .replace(
                "<m:id>f</m:id><m:real>1</m:real>",
                "<m:id>f</m:id><m:real>-1</m:real>",
            );
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        for (index, t) in [(6, 0.1), (7, 1.)] {
            let actual = sheet
                .datum_for_export(index)
                .unwrap()
                .scalar()
                .unwrap()
                .number;
            assert!((actual - 1000. * t / (1. + 1000. * t)).abs() < 1e-7);
        }
        let tiny = xml.replace(
            "<m:real>0</m:real></m:apply>",
            "<m:real>-1.0000000000000002</m:real></m:apply>",
        );
        let mut sheet = Sheet::import(&tiny).unwrap();
        sheet.full();
        assert!(sheet.display(5).unwrap_err().contains("шаг неразличим"));
    }

    #[test]
    fn native_ode_auto_sweeps_stiffness_and_recovers_after_bad_tol() {
        let xml = include_str!("../fixtures/ode-auto.xmcd");
        for doc in [
            xml.to_owned(),
            xml.replace(r#" method="adams/bdf (auto)""#, ""),
        ] {
            let mut sheet = Sheet::import(&doc).unwrap();
            sheet.full();
            for k in [1000., 0., 1., 5., 7., 12., 50., 100., 10000.] {
                sheet.set(0, Some(k), None).unwrap();
                sheet.incremental();
                for (i, t) in [(6, 0.1_f64), (7, 1.)] {
                    let actual = sheet.datum_for_export(i).unwrap().scalar().unwrap().number;
                    let exact = 1. - (-k * t).exp();
                    assert!(
                        (actual - exact).abs() <= 1e-5,
                        "k={k}, t={t}: {actual} vs {exact}"
                    );
                }
            }
            sheet.set(1, Some(0.), None).unwrap();
            sheet.incremental();
            assert!(sheet.display(5).unwrap_err().contains("TOL"));
            assert!(sheet.display(7).is_err());
            assert_eq!(sheet.display(8).unwrap(), "42");
            sheet.set(1, Some(1e-5), None).unwrap();
            sheet.incremental();
            assert!(
                (sheet.datum_for_export(7).unwrap().scalar().unwrap().number - 1.).abs() < 1e-5
            );
        }
    }

    #[test]
    fn native_ode_auto_event_beyond_endpoint_is_not_a_hit() {
        let doc = include_str!("../fixtures/ode-event.xmcd")
            .replace("fixed", "adams/bdf (auto)")
            .replace(">3</m:real>", ">3.000000000000001</m:real>");
        let mut sheet = Sheet::import(&doc).unwrap();
        sheet.full();
        assert!(sheet.display(7).unwrap_err().contains("не достигнут"));
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn bdf_table_stiff_system_reverse_time_units_and_validation() {
        let sheet = integral_test_sheet(&[
            "TOL := 0.00001",
            "D(t,Y) := [Y[1]; -1000*(Y[1]-1)]",
            "A := BDF([0;0], 0, 1, 10, D)",
            "position := A[10,1]",
            "speed := A[10,2]",
            "V(t,Y) := 2*m/s",
            "B := BDF(9*m, 4*s, 1*s, 5, V)",
            "distance := B[5,1]",
            "time := B[5,0]",
            "wrong := BDF(1,0,1,5,V)",
            "size := BDF(1,0,1,5,D)",
            "bad := BDF(1,0,1,0,D)",
        ]);
        for (index, expected) in [(3, 0.999), (4, 1.)] {
            let got = sheet.datum_for_export(index).unwrap().scalar().unwrap();
            assert!((got.number - expected).abs() < 1e-5, "{got}");
        }
        assert_eq!(sheet.display(7).unwrap(), "3 m");
        assert_eq!(sheet.display(8).unwrap(), "1 s");
        assert!(sheet.display(9).unwrap_err().contains("размерности"));
        assert!(sheet.display(10).is_err());
        assert!(sheet.display(11).is_err());
    }

    #[test]
    fn native_ode_event_between_nodes_and_at_endpoint() {
        let xml = include_str!("../fixtures/ode-event.xmcd");
        for method in ["fixed", "adaptive", "radau", "adams/bdf (auto)"] {
            let mut sheet = Sheet::import(&xml.replace("fixed", method)).unwrap();
            sheet.full();
            for index in [4, 5] {
                assert_eq!(
                    sheet.display_with_precision(index, Some(8)).unwrap(),
                    "0.375"
                );
            }
            assert!(sheet.display(6).unwrap_err().contains("направлении"));
            assert_eq!(sheet.display_with_precision(7, Some(8)).unwrap(), "1");
            assert!(sheet.display(8).unwrap_err().contains("не достигнут"));
            assert_eq!(sheet.display(9).unwrap(), "1.75");
        }
    }

    #[test]
    fn native_ode_scalar_solution_and_unsupported_method_are_local() {
        let xml = r#"
          <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
              xmlns:m="http://schemas.mathsoft.com/math30"><regions>
            <region top="1"><math><m:id>Given</m:id></math></region>
            <region top="2"><math><m:apply><m:equal/><m:apply><m:id>y'</m:id><m:id>t</m:id></m:apply><m:real>2</m:real></m:apply></math></region>
            <region top="3"><math><m:apply><m:equal/><m:apply><m:id>y</m:id><m:real>1</m:real></m:apply><m:real>4</m:real></m:apply></math></region>
            <region top="4"><math><m:define><m:id>f</m:id><m:apply>
                <m:Odesolve method="fixed"/><m:id>t</m:id><m:real>0</m:real>
            </m:apply></m:define></math></region>
            <region top="5"><math><m:eval><m:apply><m:id>f</m:id><m:real>0.25</m:real></m:apply></m:eval></math></region>
            <region top="6"><math><m:eval><m:real>42</m:real></m:eval></math></region>
          </regions></worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert_eq!(sheet.display_with_precision(4, Some(8)).unwrap(), "2.5");
        let mut radau = Sheet::import(&xml.replace("fixed", "radau")).unwrap();
        radau.full();
        assert_eq!(radau.display_with_precision(4, Some(8)).unwrap(), "2.5");
        let mut unsupported = Sheet::import(&xml.replace("fixed", "unknown-method")).unwrap();
        unsupported.full();
        assert!(unsupported
            .display(3)
            .unwrap_err()
            .contains("unknown-method"));
        assert_eq!(unsupported.display(5).unwrap(), "42");
    }

    #[test]
    fn native_ode_vector_assignment_binds_values_and_localizes_invalid_targets() {
        let xml = r#"
          <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
              xmlns:m="http://schemas.mathsoft.com/math30"><regions>
            <region top="1"><math><m:define><m:matrix rows="2" cols="1"><m:id>a</m:id><m:id>b</m:id></m:matrix>
              <m:matrix rows="2" cols="1"><m:real>7</m:real><m:real>8</m:real></m:matrix></m:define></math></region>
            <region top="2"><math><m:eval><m:apply><m:plus/><m:id>a</m:id><m:id>b</m:id></m:apply></m:eval></math></region>
            <region top="3"><math><m:define><m:matrix rows="2" cols="1"><m:id>a</m:id><m:id>b</m:id></m:matrix>
              <m:real>1</m:real></m:define></math></region>
            <region top="4"><math><m:eval><m:id>b</m:id></m:eval></math></region>
            <region top="5"><math><m:define><m:matrix rows="2" cols="1"><m:id>a</m:id><m:id>a</m:id></m:matrix>
              <m:real>1</m:real></m:define></math></region>
            <region top="6"><math><m:eval><m:real>42</m:real></m:eval></math></region>
          </regions></worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert_eq!(sheet.display(1).unwrap(), "15");
        assert!(sheet.display(2).unwrap_err().contains("вектор из 2"));
        assert!(sheet
            .display(3)
            .unwrap_err()
            .contains("зависимой формуле #3"));
        assert!(sheet.display(4).unwrap_err().contains("повтор"));
        assert_eq!(sheet.display(5).unwrap(), "42");
    }

    #[test]
    fn native_bvp_mixed_units_and_velocity_on_either_end() {
        let doc = include_str!("../fixtures/bvp-mixed-units.xmcd");
        let mut sheet = Sheet::import(doc).unwrap();
        sheet.full();
        for (i, expected) in [(7, "1 m"), (8, "1.515625 m"), (9, "3 m"), (10, "0.5 s")] {
            assert_eq!(sheet.display(i).unwrap(), expected);
        }
        let doc = include_str!("../fixtures/bvp-endpoints.xmcd");
        let derivative = doc.replace(
            "<m:id>x</m:id><m:real>0</m:real>",
            "<m:id>x'</m:id><m:real>0</m:real>",
        );
        let mut sheet = Sheet::import(&derivative).unwrap();
        sheet.full();
        for (i, expected) in [(7, 2.), (8, 1.75), (9, 1.)] {
            let v = sheet.datum_for_export(i).unwrap().scalar().unwrap().number;
            assert!((v - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn native_bvp_nonlinear_default_grid_all_methods() {
        let template =
            include_str!("../fixtures/bvp-nonlinear.xmcd").replace("<m:real>20</m:real>", "");
        for method in ["fixed", "adaptive", "radau", "adams/bdf (auto)"] {
            let mut sheet = Sheet::import(&template.replace("adaptive", method)).unwrap();
            sheet.full();
            assert!(sheet.display(6).is_ok(), "{method}: {:?}", sheet.display(6));
            for (i, expected) in [(7, 1.), (8, 2. / 3.), (9, 0.5), (10, 0.25)] {
                let v = sheet.datum_for_export(i).unwrap().scalar().unwrap().number;
                assert!((v - expected).abs() < 1e-7, "{method} {i}: {v}");
            }
        }
    }

    #[test]
    fn native_bvp_invalid_endpoints_and_resonance_remain_local() {
        let doc = include_str!("../fixtures/bvp-endpoints.xmcd");
        let resonance=doc.replace("<m:real>-2</m:real>","<m:apply><m:mult/><m:real>-9.869604401089358</m:real><m:apply><m:id>x</m:id><m:id>t</m:id></m:apply></m:apply>");
        for (xml, expected) in [
            (
                doc.replace(
                    "<m:id>x</m:id><m:real>1</m:real>",
                    "<m:id>x</m:id><m:real>0</m:real>",
                ),
                "повтор",
            ),
            (
                doc.replace(
                    "<m:id>x</m:id><m:real>1</m:real>",
                    "<m:id>x</m:id><m:real>2</m:real>",
                ),
                "концом интервала",
            ),
            (
                doc.replace("<m:real>5</m:real>", "<m:real>0</m:real>"),
                "интервалов",
            ),
            (resonance.clone(), "единственность"),
            (
                resonance.replace(
                    "<m:id>boundary</m:id><m:real>1</m:real>",
                    "<m:id>boundary</m:id><m:real>0</m:real>",
                ),
                "единственность",
            ),
        ] {
            let mut sheet = Sheet::import(&xml).unwrap();
            sheet.full();
            assert!(
                sheet.display(6).unwrap_err().contains(expected),
                "{:?}",
                sheet.display(6)
            );
            assert!(sheet.display(8).is_err());
            assert_eq!(sheet.display(11).unwrap(), "42");
        }
    }

    #[test]
    fn native_bvp_descending_interval_and_swapped_conditions() {
        let template = include_str!("../fixtures/bvp-endpoints.xmcd");
        let reversed = template
            .replace(
                "<m:id>t</m:id><m:real>1</m:real><m:real>5</m:real>",
                "<m:id>t</m:id><m:real>0</m:real><m:real>5</m:real>",
            )
            .replace(
                "<m:real>0.4375</m:real><m:real>1</m:real>",
                "<m:real>0.4375</m:real><m:real>-1</m:real>",
            );
        for doc in [template, &reversed] {
            let mut lines: Vec<_> = doc.lines().collect();
            lines.swap(6, 7);
            let swapped = lines.join("\n").replace("top=\"225\"", "top=\"280\"");
            for xml in [doc, &swapped] {
                let mut sheet = Sheet::import(xml).unwrap();
                sheet.full();
                for (i, expected) in [(7, 0.), (8, 0.75), (9, 1.), (10, 0.25)] {
                    let v = sheet.datum_for_export(i).unwrap().scalar().unwrap().number;
                    assert!((v - expected).abs() < 1e-9, "{i}: {v}");
                }
            }
        }
    }

    #[test]
    fn native_bvp_layer_matches_at_interior_node() {
        let template = include_str!("../fixtures/bvp-layer.xmcd");
        for method in ["fixed", "adaptive", "radau", "adams/bdf (auto)"] {
            for n in [119, 120, 1000] {
                let doc = template
                    .replace("adaptive", method)
                    .replace(">120</m:real>", &format!(">{n}</m:real>"));
                let mut sheet = Sheet::import(&doc).unwrap();
                sheet.full();
                assert!(
                    sheet.display(6).is_ok(),
                    "{method}/{n}: {:?}",
                    sheet.display(6)
                );
                for (i, t) in [(7, 0.), (8, 0.5), (9, 1.), (10, 0.125)] {
                    let actual = sheet.datum_for_export(i).unwrap().scalar().unwrap().number;
                    let exact = ((1. - t) * 30_f64).sinh() / 30_f64.sinh();
                    let limit = if method == "fixed" { 1e-5 } else { 1e-7 };
                    assert!(
                        (actual - exact).abs() < limit,
                        "{method}/{n} f({t})={actual}"
                    );
                }
            }
        }
    }

    #[test]
    fn native_bvp_two_values_recalculate_hermite_samples_and_events() {
        let doc = include_str!("../fixtures/bvp-endpoints.xmcd");
        let mut sheet = Sheet::import(doc).unwrap();
        sheet.full();
        let value = |s: &Sheet, i| s.datum_for_export(i).unwrap().scalar().unwrap().number;
        for b in [1., 2., -1., 1.] {
            sheet.set(0, Some(b), None).unwrap();
            sheet.incremental();
            assert!(sheet.display(6).is_ok(), "{:?}", sheet.display(6));
            assert_eq!(value(&sheet, 7), 0.);
            assert!((value(&sheet, 8) - (0.25 + 0.5 * b)).abs() < 1e-10);
            assert!((value(&sheet, 9) - b).abs() < 1e-10);
            if b == 1. {
                assert!((value(&sheet, 10) - 0.25).abs() < 1e-10);
            }
            if b < 0. {
                assert!(sheet.display(10).is_err());
            }
        }
        assert_eq!(sheet.display(11).unwrap(), "42");
    }

    #[test]
    fn native_bvp_nonlinear_shooting_uses_tolerance_and_recovers() {
        let mut sheet = Sheet::import(include_str!("../fixtures/bvp-nonlinear.xmcd")).unwrap();
        sheet.full();
        for tol in [1e-7, 0., 1e-8] {
            sheet.set(1, Some(tol), None).unwrap();
            sheet.incremental();
            if tol == 0. {
                assert!(sheet.display(6).unwrap_err().contains("TOL"));
                assert!(sheet.display(8).is_err());
                continue;
            }
            assert!(sheet.display(6).is_ok(), "{:?}", sheet.display(6));
            for (i, expected) in [(7, 1.), (8, 2. / 3.), (9, 0.5), (10, 0.25)] {
                let v = sheet.datum_for_export(i).unwrap().scalar().unwrap().number;
                assert!((v - expected).abs() < tol, "{i}: {v} vs {expected}");
            }
        }
    }

    #[test]
    fn native_ode_second_order_rearranges_and_uses_initial_velocity() {
        let xml = r#"
          <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
              xmlns:m="http://schemas.mathsoft.com/math30"><regions>
            <region top="1"><math><m:id>Given</m:id></math></region>
            <region top="2"><math><m:apply><m:equal/>
              <m:apply><m:plus/>
                <m:apply><m:mult/><m:real>2</m:real>
                  <m:apply><m:derivative/><m:lambda><m:boundVars><m:id>t</m:id></m:boundVars>
                    <m:apply><m:id>x</m:id><m:id>t</m:id></m:apply>
                  </m:lambda><m:degree><m:real>2</m:real></m:degree></m:apply>
                </m:apply>
                <m:apply><m:mult/><m:real>4</m:real><m:apply><m:id>x'</m:id><m:id>t</m:id></m:apply></m:apply>
                <m:apply><m:mult/><m:real>4</m:real><m:apply><m:id>x</m:id><m:id>t</m:id></m:apply></m:apply>
              </m:apply>
              <m:real>0</m:real>
            </m:apply></math></region>
            <region top="3"><math><m:apply><m:equal/><m:apply><m:id>x'</m:id><m:real>0</m:real></m:apply><m:real>0</m:real></m:apply></math></region>
            <region top="4"><math><m:apply><m:equal/><m:apply><m:id>x</m:id><m:real>0</m:real></m:apply><m:real>1</m:real></m:apply></math></region>
            <region top="5"><math><m:define><m:id>f</m:id>
              <m:apply><m:Odesolve method="adaptive"/><m:id>t</m:id><m:real>2</m:real><m:real>200</m:real></m:apply>
            </m:define></math></region>
            <region top="6"><math><m:eval><m:apply><m:id>f</m:id><m:real>1</m:real></m:apply></m:eval></math></region>
          </regions></worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let actual = sheet.datum_for_export(5).unwrap().scalar().unwrap().number;
        let expected = (-1_f64).exp() * (1_f64.cos() + 1_f64.sin());
        assert!((actual - expected).abs() < 1e-8);
        let invalid = xml.replace(
            "<m:id>x'</m:id><m:real>0</m:real>",
            "<m:id>x'</m:id><m:real>1</m:real>",
        );
        let mut sheet = Sheet::import(&invalid).unwrap();
        sheet.full();
        assert!(sheet
            .display(4)
            .unwrap_err()
            .contains("общую действительную точку"));
    }

    #[test]
    fn native_ode_mixed_orders_publish_only_requested_functions() {
        let xml = r#"
          <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
              xmlns:m="http://schemas.mathsoft.com/math30"><regions>
            <region top="1"><math><m:id>Given</m:id></math></region>
            <region top="2"><math><m:apply><m:equal/>
              <m:apply><m:id>x''</m:id><m:id>t</m:id></m:apply>
              <m:apply><m:neg/><m:apply><m:id>x</m:id><m:id>t</m:id></m:apply></m:apply>
            </m:apply></math></region>
            <region top="3"><math><m:apply><m:equal/><m:apply><m:id>z'</m:id><m:id>t</m:id></m:apply>
              <m:apply><m:derivative/><m:lambda><m:boundVars><m:id>t</m:id></m:boundVars>
                <m:apply><m:id>x</m:id><m:id>t</m:id></m:apply>
              </m:lambda></m:apply>
            </m:apply></math></region>
            <region top="4"><math><m:apply><m:equal/><m:apply><m:id>x</m:id><m:real>0</m:real></m:apply><m:real>1</m:real></m:apply></math></region>
            <region top="5"><math><m:apply><m:equal/><m:apply><m:id>x'</m:id><m:real>0</m:real></m:apply><m:real>0</m:real></m:apply></math></region>
            <region top="6"><math><m:apply><m:equal/><m:apply><m:id>z</m:id><m:real>0</m:real></m:apply><m:real>0</m:real></m:apply></math></region>
            <region top="7"><math><m:define>
              <m:matrix rows="2" cols="1"><m:id>u</m:id><m:id>v</m:id></m:matrix>
              <m:apply><m:Odesolve method="fixed"/><m:sequence>
                <m:matrix rows="2" cols="1"><m:id>z</m:id><m:id>x</m:id></m:matrix>
                <m:id>t</m:id><m:real>1</m:real><m:real>100</m:real>
              </m:sequence></m:apply>
            </m:define></math></region>
            <region top="8"><math><m:eval><m:apply><m:id>u</m:id><m:real>1</m:real></m:apply></m:eval></math></region>
            <region top="9"><math><m:eval><m:apply><m:id>v</m:id><m:real>1</m:real></m:apply></m:eval></math></region>
          </regions></worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let value = |index| {
            sheet
                .datum_for_export(index)
                .unwrap()
                .scalar()
                .unwrap()
                .number
        };
        assert!((value(7) - (1_f64.cos() - 1.)).abs() < 1e-9);
        assert!((value(8) - 1_f64.cos()).abs() < 1e-9);
        assert_eq!(
            sheet
                .export_csv(6, ',', None)
                .unwrap()
                .lines()
                .next()
                .unwrap(),
            "0,0,1"
        );
        let omitted = xml.replace(
            "<m:id>x'</m:id><m:real>0</m:real>",
            "<m:id>x''</m:id><m:real>0</m:real>",
        );
        let mut sheet = Sheet::import(&omitted).unwrap();
        sheet.full();
        assert!(sheet
            .display(6)
            .unwrap_err()
            .contains("нет начального условия для x порядка 1"));
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn radau_resolves_a_stiff_transient_and_preserves_output_grid() {
        let formulas = [
            "D(t,Y) := [-10000*(Y[0]-cos(t))-sin(t); -2*Y[1]]",
            "slow := Radau([0; 1], 0, 1, 5, D, 0.00000001)",
            "grid := slow[1, 0]",
            "fast := slow[1, 1]",
            "y := slow[5, 1]",
            "z := slow[5, 2]",
            "d(t,Y) := Y[0]",
            "trial := Radau(1, 0, 1, 5, d)",
            "value := trial[5, 1]",
            "bad := Radau(1, 0, 1, 5, d, 0)",
        ];
        let mut xml = crate::BLANK.to_owned();
        for (index, formula) in formulas.iter().enumerate() {
            xml = crate::editing::insert_region(
                &xml,
                12.,
                index as f32 * 25.,
                crate::editing::NewRegion::Formula(formula),
            )
            .unwrap()
            .0;
        }
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let value = |index| {
            sheet
                .datum_for_export(index)
                .unwrap()
                .scalar()
                .unwrap()
                .number
        };
        assert_eq!(value(2), 0.2);
        assert!((value(3) - 0.2_f64.cos()).abs() < 1e-8);
        assert!((value(4) - 1_f64.cos()).abs() < 1e-8);
        assert!((value(5) - (-2_f64).exp()).abs() < 1e-7);
        assert!((value(8) - std::f64::consts::E).abs() < 1e-6);
        assert!(sheet.display(9).unwrap_err().contains("допуск"));
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn radau_keeps_units_when_integrating_backwards() {
        let formulas = [
            "D(t,Y) := [Y[1]; -9.81*m/s^2]",
            "reverse := Radau([1*m; 0*m/s], 2*s, 0*s, 4, D)",
            "t0 := reverse[4, 0]",
            "position := reverse[4, 1]",
            "velocity := reverse[4, 2]",
        ];
        let mut xml = crate::BLANK.to_owned();
        for (index, formula) in formulas.iter().enumerate() {
            xml = crate::editing::insert_region(
                &xml,
                12.,
                index as f32 * 25.,
                crate::editing::NewRegion::Formula(formula),
            )
            .unwrap()
            .0;
        }
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let metre = Value::constant("m").unwrap();
        let second = Value::constant("s").unwrap();
        for (index, expected, unit) in [
            (2, 0., second),
            (3, -18.62, metre),
            (4, 19.62, metre.binary("div", second).unwrap()),
        ] {
            let actual = sheet.datum_for_export(index).unwrap().scalar().unwrap();
            assert!(actual.compatible(unit));
            assert!((actual.number - expected).abs() < 1e-7, "{index}: {actual}");
        }
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn radau_uses_jacobian_and_mass_for_index_one_constraints() {
        let formulas = [
            "D(t,Y) := [-Y[0]; Y[1]-Y[0]^2]",
            "J(t,Y) := [-1,0; -2*Y[0],1]",
            "M := [1,0; 0,0]",
            "sol := Radau([1;1], 0, 1, 10, D, J, M, 0.00000001)",
            "x := sol[10,1]",
            "z := sol[10,2]",
            "bad := Radau([1;0], 0, 1, 10, D, J, M)",
            "Jbad(t,Y) := [1]",
            "invalid := Radau([1;1], 0, 1, 10, D, Jbad, M)",
        ];
        let mut xml = crate::BLANK.to_owned();
        for (index, formula) in formulas.iter().enumerate() {
            xml = crate::editing::insert_region(
                &xml,
                12.,
                index as f32 * 25.,
                crate::editing::NewRegion::Formula(formula),
            )
            .unwrap()
            .0;
        }
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let value = |index| {
            sheet
                .datum_for_export(index)
                .unwrap()
                .scalar()
                .unwrap()
                .number
        };
        assert!((value(4) - (-1_f64).exp()).abs() < 1e-8);
        assert!((value(5) - value(4).powi(2)).abs() < 1e-9);
        assert!(sheet
            .display(6)
            .unwrap_err()
            .contains("алгебраическим ограничениям"));
        assert!(sheet
            .display(8)
            .unwrap_err()
            .contains("размер матрицы Якоби"));
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn radau_handles_coupled_mass_and_dependent_nonzero_rows() {
        let formulas = [
            "F(t,Y) := [-Y[0]; -Y[1]]",
            "coupled := Radau([1;1], 0, 1, 10, F, [2,1;1,2], 0.00000001)",
            "a := coupled[10,1]",
            "G(t,Y) := [-Y[0]-Y[1]; -3*Y[0]-Y[1]]",
            "singular := Radau([1;1], 0, 1, 10, G, [1,1;2,2], 0.00000001)",
            "b := singular[10,1]",
            "c := singular[10,2]",
            "bad := Radau([1;0], 0, 1, 10, G, [1,1;2,2])",
        ];
        let mut xml = crate::BLANK.to_owned();
        for (index, formula) in formulas.iter().enumerate() {
            xml = crate::editing::insert_region(
                &xml,
                12.,
                index as f32 * 25.,
                crate::editing::NewRegion::Formula(formula),
            )
            .unwrap()
            .0;
        }
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let value = |index| {
            sheet
                .datum_for_export(index)
                .unwrap()
                .scalar()
                .unwrap()
                .number
        };
        assert!((value(2) - (-1_f64 / 3.).exp()).abs() < 1e-8);
        assert!((value(5) - (-1_f64).exp()).abs() < 1e-8);
        assert!((value(5) - value(6)).abs() < 1e-9);
        assert!(sheet
            .display(7)
            .unwrap_err()
            .contains("алгебраическим ограничениям"));
    }

    #[test]
    fn native_ode_projection_interpolates_in_both_time_directions() {
        let xml = include_str!("../fixtures/dae-initial.xmcd");
        for sign in ["", "-"] {
            let xml = xml
                .replace(
                    "<m:real>1</m:real><m:real>100",
                    &format!("<m:real>{sign}1</m:real><m:real>100"),
                )
                .replace(
                    "<m:real>1</m:real></m:apply></m:eval>",
                    &format!("<m:real>{sign}0.005</m:real></m:apply></m:eval>"),
                );
            let mut sheet = Sheet::import(&xml).unwrap();
            sheet.full();
            let x = sheet.datum_for_export(5).unwrap().scalar().unwrap().number;
            let z = sheet.datum_for_export(6).unwrap().scalar().unwrap().number;
            assert!((z - x * x).abs() < 1e-10, "{z} != {x}²");
            assert!((x - 2.).abs() > 0.009 && (x - 2.).abs() < 0.011);
        }
    }

    #[test]
    fn native_ode_missing_algebraic_initial_is_solved_but_differential_is_required() {
        let xml = include_str!("../fixtures/dae-initial.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert!(
            (sheet.datum_for_export(5).unwrap().scalar().unwrap().number - 2. * (-1_f64).exp())
                .abs()
                < 1e-8
        );
        assert!(
            (sheet.datum_for_export(6).unwrap().scalar().unwrap().number - 4. * (-2_f64).exp())
                .abs()
                < 1e-8
        );
        let no_x = xml
            .lines()
            .filter(|l| !l.contains("region-id=\"4\""))
            .collect::<String>();
        let mut sheet = Sheet::import(&no_x).unwrap();
        sheet.full();
        assert!(sheet
            .display(3)
            .unwrap_err()
            .contains("нет начального условия для x"));
    }

    mod native_dae_prescribed {
        use super::*;

        const INDEX2: &str = include_str!("../fixtures/dae-index2.xmcd");
        const INDEX3: &str = include_str!("../fixtures/dae-index3.xmcd");
        const CHAIN: &str = include_str!("../fixtures/dae-chain.xmcd");
        const ROOTS: &str = include_str!("../fixtures/dae-path-roots.xmcd");

        fn calculate(doc: &str) -> Sheet {
            let mut sheet = Sheet::import(doc).unwrap();
            sheet.full();
            sheet
        }

        fn check(sheet: &Sheet, first: usize, expected: &[f64]) {
            for (i, &target) in expected.iter().enumerate() {
                let actual = sheet
                    .datum_for_export(first + i)
                    .unwrap()
                    .scalar()
                    .unwrap()
                    .number;
                assert!(
                    (actual - target).abs() < 1e-9,
                    "region {}: {actual} vs {target}",
                    first + i + 1
                );
            }
        }

        fn without(doc: &str, id: usize) -> String {
            let marker = format!("region-id=\"{id}\"");
            doc.lines()
                .filter(|line| !line.contains(&marker))
                .collect::<Vec<_>>()
                .join("\n")
        }

        #[test]
        fn first_derivative_and_event_follow_sheet_input() {
            let mut sheet = calculate(INDEX2);
            for a in [2., 4., 1., 2.] {
                sheet.set(0, Some(a), None).unwrap();
                sheet.incremental();
                check(
                    &sheet,
                    6,
                    &[
                        a / 16.,
                        9. * a / 16.,
                        3. * a,
                        (1. + 2.5 / a).sqrt() - 1.,
                        42.,
                    ],
                );
            }
        }

        #[test]
        fn second_derivative_preserves_output_order_and_hidden_velocity() {
            let sheet = calculate(INDEX3);
            let x = 2. * 0.375_f64.sin();
            check(
                &sheet,
                7,
                &[x, -x, -2. * 1_f64.sin(), std::f64::consts::FRAC_PI_6, 42.],
            );
            let chain = calculate(CHAIN);
            check(&chain, 8, &[0.03125, 0.375, 3.375, 0.5, 42.]);
        }

        #[test]
        fn composed_function_on_left_is_not_an_initial_condition() {
            let doc = INDEX3.replace(
                "<m:mult/><m:id>amplitude</m:id><m:apply><m:id>sin</m:id>",
                "<m:id>sin</m:id><m:apply><m:mult/><m:id>amplitude</m:id>",
            );
            let sheet = calculate(&doc);
            let x = 0.75_f64.sin();
            check(
                &sheet,
                7,
                &[x, -4. * x, -4. * 2_f64.sin(), 0.25_f64.asin() / 2., 42.],
            );
        }

        #[test]
        fn infer_missing_coordinates_but_require_a_start_time() {
            for id in [5, 6] {
                let sheet = calculate(&without(INDEX3, id));
                check(&sheet, 6, &[2. * 0.375_f64.sin(), -2. * 0.375_f64.sin()]);
            }
            let missing = calculate(&without(&without(INDEX3, 5), 6));
            assert!(missing
                .display(4)
                .unwrap_err()
                .contains("нет начальной точки"));
            let only_z = INDEX2.replace(
                "<m:id>x</m:id><m:real>0</m:real>",
                "<m:id>z</m:id><m:real>0</m:real>",
            );
            check(&calculate(&only_z), 6, &[0.125, 1.125, 6., 0.5, 42.]);
        }

        #[test]
        fn reject_inconsistent_position_velocity_and_force_locally() {
            for (name, reason) in [
                ("x", "начальное значение"),
                ("x'", "производной"),
                ("z", "алгебраической переменной"),
            ] {
                let doc = INDEX2.replace(
                    "<m:id>x</m:id><m:real>0</m:real></m:apply><m:real>0</m:real>",
                    &format!("<m:id>{name}</m:id><m:real>0</m:real></m:apply><m:real>1</m:real>"),
                );
                let (doc, index) = if name == "x'" {
                    (
                        INDEX3.replace(
                            "</m:apply><m:id>amplitude</m:id></m:apply>",
                            "</m:apply><m:real>1</m:real></m:apply>",
                        ),
                        6,
                    )
                } else {
                    (doc, 5)
                };
                let sheet = calculate(&doc);
                assert!(sheet.display(index).unwrap_err().contains(reason));
                assert!(sheet.display(index + 1).is_err());
                check(&sheet, index + 5, &[42.]);
            }
        }

        #[test]
        fn nonlinear_branch_selection_failure_and_recovery() {
            let mut sheet = calculate(ROOTS);
            for sign in [-1., 1., 0., -1.] {
                sheet.set(0, Some(sign), None).unwrap();
                sheet.incremental();
                if sign == 0. {
                    assert!(sheet.display(6).is_err());
                    assert!(sheet.display(8).is_err());
                    check(&sheet, 11, &[42.]);
                } else {
                    check(
                        &sheet,
                        7,
                        &[0.625, sign * 1.5_f64.sqrt(), sign * 2_f64.sqrt()],
                    );
                    if sign < 0. {
                        check(&sheet, 10, &[0.5625, 42.]);
                    } else {
                        assert!(sheet.display(10).is_err());
                    }
                }
            }
        }

        #[cfg(feature = "mcp")]
        #[test]
        fn dense_nonlinear_grid_preserves_both_regular_roots() {
            let doc = ROOTS.replace(">3</m:real></m:sequence>", ">5000</m:real></m:sequence>");
            let mut sheet = calculate(&doc);
            for sign in [-1., 1.] {
                sheet.set(0, Some(sign), None).unwrap();
                sheet.incremental();
                let (rows, cols, table) = sheet
                    .datum_for_export(6)
                    .unwrap()
                    .as_surface_matrix()
                    .unwrap();
                assert_eq!((rows, cols), (5001, 3));
                for row in table.chunks_exact(3) {
                    let t = row[0];
                    assert!((row[1] - t - 0.5 * t * t).abs() < 1e-10);
                    assert!((row[2] - sign * (1. + t).sqrt()).abs() < 1e-9);
                }
            }
        }

        #[test]
        fn coalescing_roots_must_not_return_an_inaccurate_force() {
            let sheet = calculate(&ROOTS.replace("<m:plus/>", "<m:minus/>"));
            let error = sheet.display(6).unwrap_err();
            assert!(error.contains("разделение корней"), "{error}");
            assert!(sheet.display(9).is_err());
            check(&sheet, 11, &[42.]);
        }

        #[test]
        fn coupled_pendulum_matches_independent_reference() {
            let sheet = calculate(include_str!("../fixtures/dae-pendulum-unsupported.xmcd"));
            check(&sheet, 10, &[0.992205775639182]);
            let table = sheet.export_csv(9, ',', None).unwrap();
            assert_eq!(table.lines().count(), 11);
            let last: Vec<f64> = table
                .lines()
                .last()
                .unwrap()
                .split(',')
                .map(|s| s.parse().unwrap())
                .collect();
            for (v, w) in
                last.iter()
                    .zip([1., 0.879548132411889, -0.475809922942721, 1.427429768828162])
            {
                assert!((v - w).abs() < 1e-8, "{last:?}");
            }
            let xml = include_str!("../fixtures/dae-pendulum-unsupported.xmcd");
            for (var, old, reason) in [("x", 1, "точка"), ("x'", 0, "скорость"), ("z", 0, "сила")]
            {
                let marker = format!("<m:id>{var}</m:id><m:real>0</m:real></m:apply><m:real>");
                let bad =
                    calculate(&xml.replace(&format!("{marker}{old}<"), &format!("{marker}2<")));
                let error = bad.display(9).unwrap_err();
                assert!(error.contains(reason), "{error}");
                check(&bad, 11, &[42.]);
            }
            check(&sheet, 11, &[42.]);
        }

        #[test]
        fn backward_path_and_event() {
            let doc = INDEX2
                .replace(
                    "<m:real>1</m:real><m:real>3</m:real>",
                    "<m:real>-1</m:real><m:real>3</m:real>",
                )
                .replace(">0.25<", ">-0.25<")
                .replace(
                    "<m:id>g</m:id><m:real>1</m:real>",
                    "<m:id>g</m:id><m:real>-1</m:real>",
                )
                .replace(">2.5</m:real><m:real>1<", ">-1.5</m:real><m:real>-1<");
            check(&calculate(&doc), 6, &[0.125, -0.875, -2., -0.5, 42.]);
        }

        #[cfg(feature = "mcp")]
        #[test]
        fn dense_chain_has_no_drift_and_stays_within_budget() {
            let sheet = calculate(
                &CHAIN.replace(">3</m:real></m:sequence>", ">20000</m:real></m:sequence>"),
            );
            let (rows, cols, table) = sheet
                .datum_for_export(7)
                .unwrap()
                .as_surface_matrix()
                .unwrap();
            assert_eq!((rows, cols), (20001, 4));
            for row in table.chunks_exact(4) {
                let t = row[0];
                assert!((row[1] - 6. * t * t).abs() < 1e-10);
                assert!((row[2] - 2. * t * t * t).abs() < 1e-10);
                assert!((row[3] - 12. * t - row[1]).abs() < 1e-10);
            }
        }
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn native_dae_branches_dense_coupled_grid_preserves_formula_budget() {
        let doc = include_str!("../fixtures/dae-coupled-branches.xmcd").replace(
            "<m:real>1</m:real></m:sequence>",
            "<m:real>1000</m:real></m:sequence>",
        );
        let mut sheet = Sheet::import(&doc).unwrap();
        sheet.full();
        // Read the full numeric matrix, bypassing the 64-row preview limit.
        let (rows, cols, table) = sheet
            .datum_for_export(7)
            .unwrap()
            .as_surface_matrix()
            .unwrap();
        assert_eq!((rows, cols), (1001, 4));
        for row in table.chunks_exact(4) {
            let time = row[0];
            let z = 6. * time * time - 1.;
            assert!((row[1] - time).abs() < 1e-8);
            assert!((row[2] - z).abs() < 1e-7);
            assert!((row[3] - 3. * z - time).abs() < 1e-7);
        }
    }

    #[test]
    fn native_dae_branches_project_coupled_algebraic_coordinates_together() {
        let doc = include_str!("../fixtures/dae-coupled-branches.xmcd");
        let mut sheet = Sheet::import(doc).unwrap();
        sheet.full();
        for branch in [-1., 1., -1.] {
            sheet.set(0, Some(branch), None).unwrap();
            sheet.incremental();
            let z = 1.5 + branch;
            for (index, expected) in [
                (8, z),
                (9, 3. * z + 0.5),
                (10, 3. * branch),
                (11, 19. + 3. * branch),
                (12, ((2. - branch) / 6.).sqrt()),
            ] {
                let actual = sheet
                    .datum_for_export(index)
                    .unwrap()
                    .scalar()
                    .unwrap()
                    .number;
                assert!(
                    (actual - expected).abs() < 1e-7,
                    "{branch}: {index} {actual} vs {expected}"
                );
            }
        }
    }

    #[test]
    fn native_dae_branches_reject_singular_initial_jacobian() {
        let doc = include_str!("../fixtures/dae-branches.xmcd")
            .replace(">-1</m:real>", ">0</m:real>")
            .replace(
                "<m:real>2</m:real></m:apply><m:real>1</m:real></m:apply>",
                "<m:real>2</m:real></m:apply><m:real>0</m:real></m:apply>",
            );
        let mut sheet = Sheet::import(&doc).unwrap();
        sheet.full();
        assert!(sheet.display(6).unwrap_err().contains("индекса 1"));
        assert_eq!(sheet.display(10).unwrap(), "42");
    }

    #[test]
    fn native_dae_branches_keep_initial_root_during_projection_and_event_search() {
        let doc = include_str!("../fixtures/dae-branches.xmcd");
        let mut sheet = Sheet::import(doc).unwrap();
        sheet.full();
        let value = |sheet: &Sheet, i| sheet.datum_for_export(i).unwrap().scalar().unwrap().number;
        for branch in [-1., 1., -1.] {
            sheet.set(0, Some(branch), None).unwrap();
            sheet.incremental();
            assert!(
                (value(&sheet, 7) - (1.5 + branch)).abs() < 1e-9,
                "branch={branch}: {:?}",
                sheet.display(7)
            );
            assert!((value(&sheet, 8) - (6. + branch)).abs() < 1e-7);
            assert!((value(&sheet, 9) - ((2. - branch) / 6.).sqrt()).abs() < 1e-9);
        }
        sheet.set(0, Some(0.), None).unwrap();
        sheet.incremental();
        assert!(sheet.display(6).is_err());
        assert!(sheet.display(7).is_err());
        assert!(sheet.display(9).is_err());
        assert_eq!(sheet.display(10).unwrap(), "42");
        sheet.set(0, Some(-1.), None).unwrap();
        sheet.incremental();
        assert!((value(&sheet, 7) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn native_dae_branches_handle_coarse_grid_and_flat_newton_seed() {
        for k in [4., 6., 8., 20., 40.] {
            let xml = include_str!("../fixtures/dae-branches.xmcd")
                .replace(">6</m:real>", &format!(">{k}</m:real>"));
            let mut sheet = Sheet::import(&xml).unwrap();
            sheet.full();
            for (index, expected) in [(7, k / 4. - 1.), (9, (3_f64 / k).sqrt())] {
                assert!(
                    sheet.display(index).is_ok(),
                    "k={k}: {:?}",
                    sheet.display(index)
                );
                let actual = sheet
                    .datum_for_export(index)
                    .unwrap()
                    .scalar()
                    .unwrap()
                    .number;
                assert!(
                    (actual - expected).abs() < 1e-8,
                    "k={k}, region {}: {actual} vs {expected}",
                    index + 1
                );
            }
        }
    }

    #[test]
    fn native_ode_nonlinear_initial_root_and_inconsistent_constraints() {
        let xml = include_str!("../fixtures/dae-initial.xmcd");
        let z = "<m:apply><m:id>z</m:id><m:id>t</m:id></m:apply>";
        let squared = format!("<m:apply><m:pow/>{z}<m:real>2</m:real></m:apply>");
        let mut sheet = Sheet::import(&xml.replace(z, &squared)).unwrap();
        sheet.full();
        assert!(
            (sheet.datum_for_export(6).unwrap().scalar().unwrap().number - 2. * (-1_f64).exp())
                .abs()
                < 1e-8
        );
        let negative = format!("<m:apply><m:neg/>{squared}</m:apply>");
        let mut sheet = Sheet::import(&xml.replace(z, &negative)).unwrap();
        sheet.full();
        assert!(sheet.display(4).unwrap_err().contains("согласовать"));
        assert_eq!(sheet.display(7).unwrap(), "42");
    }

    #[test]
    fn native_ode_algebraic_constraint_selects_radau_and_checks_initial_state() {
        let xml = r#"
          <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
              xmlns:m="http://schemas.mathsoft.com/math30"><regions>
            <region top="1"><math><m:id>Given</m:id></math></region>
            <region top="2"><math><m:apply><m:equal/>
              <m:apply><m:id>x'</m:id><m:id>t</m:id></m:apply>
              <m:apply><m:neg/><m:apply><m:id>x</m:id><m:id>t</m:id></m:apply></m:apply>
            </m:apply></math></region>
            <region top="3"><math><m:apply><m:equal/>
              <m:apply><m:id>z</m:id><m:id>t</m:id></m:apply>
              <m:apply><m:pow/><m:apply><m:id>x</m:id><m:id>t</m:id></m:apply><m:real>2</m:real></m:apply>
            </m:apply></math></region>
            <region top="4"><math><m:apply><m:equal/><m:apply><m:id>x</m:id><m:real>0</m:real></m:apply><m:real>1</m:real></m:apply></math></region>
            <region top="5"><math><m:apply><m:equal/><m:apply><m:id>z</m:id><m:real>0</m:real></m:apply><m:real>1</m:real></m:apply></math></region>
            <region top="6"><math><m:define>
              <m:matrix rows="2" cols="1"><m:id>g</m:id><m:id>f</m:id></m:matrix>
              <m:apply><m:Odesolve method="fixed"/><m:sequence>
                <m:matrix rows="2" cols="1"><m:id>z</m:id><m:id>x</m:id></m:matrix>
                <m:id>t</m:id><m:real>1</m:real><m:real>100</m:real>
              </m:sequence></m:apply>
            </m:define></math></region>
            <region top="7"><math><m:eval><m:apply><m:id>f</m:id><m:real>1</m:real></m:apply></m:eval></math></region>
            <region top="8"><math><m:eval><m:apply><m:id>g</m:id><m:real>1</m:real></m:apply></m:eval></math></region>
            <region top="9"><math><m:eval><m:real>42</m:real></m:eval></math></region>
          </regions></worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let value = |index| {
            sheet
                .datum_for_export(index)
                .unwrap()
                .scalar()
                .unwrap()
                .number
        };
        assert!((value(6) - (-1_f64).exp()).abs() < 1e-8);
        assert!((value(7) - value(6).powi(2)).abs() < 1e-8);

        let invalid = xml.replace(
            "<m:id>z</m:id><m:real>0</m:real></m:apply><m:real>1</m:real>",
            "<m:id>z</m:id><m:real>0</m:real></m:apply><m:real>2</m:real>",
        );
        let mut sheet = Sheet::import(&invalid).unwrap();
        sheet.full();
        assert!(sheet
            .display(5)
            .unwrap_err()
            .contains("алгебраическим ограничениям"));
        assert_eq!(sheet.display(8).unwrap(), "42");

        let high_index = xml.replace(
            "<m:id>z</m:id><m:id>t</m:id></m:apply>
              <m:apply><m:pow/>",
            "<m:id>x</m:id><m:id>t</m:id></m:apply>
              <m:apply><m:pow/>",
        );
        let mut sheet = Sheet::import(&high_index).unwrap();
        sheet.full();
        assert!(sheet.display(5).unwrap_err().contains("системы индекса 1"));
    }

    #[test]
    fn sorts_aligned_regions_and_keeps_prior_bindings() {
        let mut sheet = Sheet::import(r#"
            <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                       xmlns:m="http://schemas.mathsoft.com/math30">
              <regions>
                <region align-y="1" left="5"><math><m:eval><m:id>x</m:id></m:eval></math></region>
                <region align-y="2" left="2"><math><m:define><m:id>x</m:id><m:real>8</m:real></m:define></math></region>
                <region align-y="1" left="0"><math><m:define><m:id>x</m:id><m:real>2</m:real></m:define></math></region>
                <region align-y="2" left="9"><math><m:eval><m:id>x</m:id></m:eval></math></region>
              </regions>
            </worksheet>"#).unwrap();
        assert_eq!(sheet.full(), 4);
        assert_eq!(sheet.display(1).unwrap(), "2");
        assert_eq!(sheet.display(3).unwrap(), "8");
        sheet.set(0, Some(7.), None).unwrap();
        assert_eq!(sheet.incremental(), 2);
        assert_eq!(sheet.display(1).unwrap(), "7");
        assert_eq!(sheet.display(3).unwrap(), "8");
    }

    #[test]
    fn propagates_an_unsupported_definition_to_its_consumers() {
        let xml = r#"
            <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                       xmlns:m="http://schemas.mathsoft.com/math30">
              <regions>
                <region top="1"><math><m:provenance><m:define><m:id>x</m:id><m:matrix /></m:define></m:provenance></math></region>
                <region top="2"><math><m:eval><m:id>x</m:id></m:eval></math></region>
                <region top="3"><math><m:eval><m:real>42</m:real><m:result><m:real>7</m:real></m:result></m:eval></math></region>
              </regions>
            </worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert!(sheet.display(0).unwrap_err().contains("размер массива"));
        assert!(sheet.display(1).unwrap_err().ends_with("#1"));
        assert_eq!(sheet.display(2).unwrap(), "42");
        let with_unknown = xml.replace(
            "<regions>",
            "<regions><area><regions><region region-id=\"44\" top=\"4\"><unknownBlock key=\"keep\"/></region><region region-id=\"55\" top=\"5\"><math><m:unknown/></math></region></regions></area>",
        );
        #[cfg(feature = "mcp")]
        let with_unknown = {
            let copy = crate::editing::export_xml(&with_unknown, true).unwrap();
            assert!(copy.contains("<unknownBlock key=\"keep\"/>"));
            assert!(copy.contains("<m:unknown/>"));
            assert!(!copy.contains("<m:result>"));
            copy
        };
        let mut sheet = Sheet::import(&with_unknown).unwrap();
        sheet.full();
        assert_eq!(sheet.display(2).unwrap(), "42");
        assert!(sheet.display(3).unwrap_err().contains("#44"));
        assert!(sheet.display(4).unwrap_err().contains("<unknown>"));
    }

    #[test]
    fn native_extended_result_formats_preserve_numbers_and_render_radix_units_and_arrays() {
        let xml = include_str!("../fixtures/mathcad15-extended-result-format.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        for (index, expected) in [
            (0, "1010.101b"),
            (1, "-0.01b"),
            (2, "1010.101b + 10.01bi"),
            (3, "1b × 10b^1010b"),
            (4, "1b × 10b^-1010b"),
            (5, "1000b"),
            (9, "12.5o + 2.2oi"),
            (14, "0a.ah"),
            (16, "0a.ah + 2.4hi"),
            (19, "7.fd7h"),
            (21, "2 m^0.5"),
            (22, "2 m^(1/2)"),
            (23, "2×1 [7; {2,1}]"),
            (24, "2×1 [7; 2×1 [1; 2]]"),
        ] {
            assert_eq!(sheet.display(index).unwrap(), expected, "index {index}");
        }
        assert!(sheet.verify_snapshots());
        #[cfg(feature = "mcp")]
        {
            assert_eq!(sheet.export_csv(0, ',', Some(12)).unwrap(), "10.625\n");
            let copy = crate::editing::export_xml(xml, true).unwrap();
            let mut reopened = Sheet::import(&copy).unwrap();
            reopened.full();
            for index in 0..sheet.regions.len() {
                assert_eq!(reopened.display(index), sheet.display(index));
            }
        }
    }

    #[test]
    fn worksheet_units_keep_fractional_dimensions_in_calculation_and_select_presentation() {
        let xml = r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                            xmlns:m="http://schemas.mathsoft.com/math30">
            <settings><calculation><units>
              <currentUnitSystem name="si" customized="true"/>
              <customUnitSystem base-unit-system="si">
                <baseUnits><unit unit-name="millimeter" quantity-name="length"/></baseUnits>
                <derivedUnits><unit unit-name="kilonewton" quantity-name="force"/></derivedUnits>
              </customUnitSystem>
            </units></calculation></settings>
            <regions>
              <region top="1"><math><m:eval><m:id>m</m:id></m:eval></math></region>
              <region top="2"><math><m:eval><m:id>N</m:id></m:eval>
                <resultFormat><unit simplify-units="true"/></resultFormat>
              </math></region>
              <region top="3"><math><m:eval><m:apply><m:plus/><m:id>m</m:id><m:id>s</m:id></m:apply></m:eval></math></region>
              <region top="4"><math><m:eval><m:apply><m:plus/>
                <m:apply fixity="postfix"><m:id>°F</m:id><m:real>32</m:real></m:apply>
                <m:apply><m:mult/><m:real>18</m:real><m:id>Δ°F</m:id></m:apply>
                </m:apply><m:unitOverride><m:id>°C</m:id></m:unitOverride>
              </m:eval></math></region>
              <region top="5"><math><m:eval><m:apply><m:pow/>
                <m:apply><m:pow/><m:id>m</m:id><m:real>0.3333333333333333</m:real></m:apply><m:real>3</m:real>
              </m:apply></m:eval></math></region>
            </regions>
          </worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert_eq!(sheet.display(0).unwrap(), "1000 mm");
        assert_eq!(sheet.display(1).unwrap(), "0.001 kN");
        assert!(sheet.display(2).unwrap_err().contains("размерности"));
        assert_eq!(sheet.display(3).unwrap(), "10 °C");
        assert_eq!(sheet.display(4).unwrap(), "1000 mm");
        #[cfg(feature = "mcp")]
        for (system, expected) in [
            (crate::UnitSystem::Si, "1 m"),
            (crate::UnitSystem::Mks, "1 m"),
            (crate::UnitSystem::Cgs, "100 cm"),
            (crate::UnitSystem::Us, "3.28083989501 ft"),
        ] {
            let patched = crate::editing::set_unit_system(xml, system).unwrap();
            let mut sheet = Sheet::import(&patched).unwrap();
            sheet.full();
            assert_eq!(sheet.display(0).unwrap(), expected);
        }
        #[cfg(feature = "mcp")]
        {
            let patched = crate::editing::set_unit_system(xml, crate::UnitSystem::None).unwrap();
            let mut sheet = Sheet::import(&patched).unwrap();
            sheet.full();
            assert!(sheet.display(0).unwrap_err().contains("неизвестное имя m"));
        }
    }

    #[test]
    #[cfg(feature = "mcp")]
    fn chart_vector_trace_pairs_follow_primary_then_secondary_axis() {
        use crate::editing::{ChartOptions, SecondaryAxis};
        let mut options = ChartOptions {
            y2_enabled: true,
            y2: Some(SecondaryAxis::default()),
            ..Default::default()
        };
        options.appearance.traces[0].secondary_y = true;
        assert_eq!(
            vector_trace_pairs("a;b", "u;v;w", &options).unwrap(),
            [("b", "u"), ("a", "v"), ("b", "w")]
        );
        assert_eq!(
            vector_trace_pairs("a;b", "u", &options).unwrap(),
            [("a", "u"), ("b", "u")]
        );
        options.y2_enabled = false;
        assert_eq!(
            vector_trace_pairs("a;b", "u;v;w", &options).unwrap(),
            [("a", "u"), ("b", "v"), ("b", "w")]
        );
    }

    #[test]
    #[cfg(feature = "mcp")]
    fn worksheet_units_follow_arrays_statistics_integrals_and_graph_axes() {
        let xml = r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                            xmlns:m="http://schemas.mathsoft.com/math30">
            <settings><calculation><units><currentUnitSystem name="cgs"/></units></calculation></settings>
            <regions>
              <region region-id="1" top="1"><math><m:define><m:id>x</m:id><m:matrix rows="2" cols="1">
                <m:id>m</m:id><m:apply><m:mult/><m:real>3</m:real><m:id>m</m:id></m:apply>
              </m:matrix></m:define></math></region>
              <region top="2"><math><m:define><m:id>y</m:id><m:matrix rows="2" cols="1">
                <m:id>kg</m:id><m:apply><m:mult/><m:real>2</m:real><m:id>kg</m:id></m:apply>
              </m:matrix></m:define></math></region>
              <region top="3"><math><m:eval><m:apply><m:id>mean</m:id><m:id>x</m:id></m:apply></m:eval></math></region>
              <region top="4"><math><m:define><m:function><m:id>f</m:id><m:boundVars><m:id>t</m:id></m:boundVars></m:function><m:id>t</m:id></m:define></math></region>
              <region top="5"><math><m:eval><m:apply><m:id>integ</m:id><m:id>f</m:id>
                <m:apply><m:mult/><m:real>0</m:real><m:id>m</m:id></m:apply>
                <m:apply><m:mult/><m:real>2</m:real><m:id>m</m:id></m:apply>
              </m:apply></m:eval></math></region>
              <region top="6"><plot/></region>
            </regions>
          </worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert_eq!(sheet.display(0).unwrap(), "2×1 [100 cm; 300 cm]");
        assert_eq!(sheet.display(2).unwrap(), "200 cm");
        assert_eq!(sheet.display(4).unwrap(), "20000 cm^2");
        let spec = crate::editing::ChartSpec::Vectors {
            x: "x".into(),
            y: "y".into(),
        };
        let options = crate::editing::ChartOptions::default();
        let curve = sheet.chart_curves_with_options(5, &spec, &options).unwrap();
        assert_eq!(curve[0].1, [Some([100., 1000.]), Some([300., 2000.])]);
        let axes = sheet.chart_render_options(5, &options, &spec);
        assert_eq!((axes.x_label.as_str(), axes.y_label.as_str()), ("cm", "g"));

        let mut secondary = crate::editing::ChartOptions {
            y2_enabled: true,
            y2: Some(crate::editing::SecondaryAxis {
                show_markers: true,
                marker_expressions: ["2*kg".into(), "2*m".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        secondary.appearance.traces[0].secondary_y = true;
        let axes = sheet.chart_render_options(5, &secondary, &spec);
        let axis = axes.y2.unwrap();
        assert_eq!(axis.label, "g");
        assert_eq!(axis.marker_values, [Some(2000.), None]);
        secondary.y2.as_mut().unwrap().marker_expressions[1] = "2+1".into();
        let axes = sheet.chart_render_options(5, &secondary, &spec);
        assert_eq!(axes.y2.unwrap().marker_values, [Some(2000.), Some(3.)]);
        secondary.appearance.traces[0].y_error = "y".into();
        let (curve, display) = sheet.chart_data(5, &spec, &secondary);
        assert_eq!(display.error_margins[0], [1000., 2000.]);
        let curve = curve.unwrap();
        let [_, _, y2] = display
            .mapped_bounds([(0, curve[0].1.as_slice())], false)
            .unwrap();
        assert!(y2[0] < 0. && y2[1] > 4000.);
        secondary.appearance.traces[0].y_error = "x".into();
        assert!(sheet
            .chart_data(5, &spec, &secondary)
            .0
            .unwrap_err()
            .contains("размерности y"));

        let xml = crate::editing::set_custom_base_unit(
            xml,
            crate::UnitSystem::Cgs,
            "length",
            "millimeter",
        )
        .unwrap();
        let xml = crate::editing::set_derivative_notation(&xml, true).unwrap();
        let xml = crate::editing::export_xml(&xml, true).unwrap();
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        assert!(sheet.derivative_partial);
        assert_eq!(sheet.display(2).unwrap(), "2000 mm");
        let axes = sheet.chart_render_options(5, &options, &spec);
        assert_eq!((axes.x_label.as_str(), axes.y_label.as_str()), ("mm", "g"));
    }

    #[test]
    fn native_component_outputs_shadow_previous_values_and_keep_other_formulas() {
        let xml = r#"
          <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                     xmlns:m="http://schemas.mathsoft.com/math30">
            <regions>
              <region top="1"><math><m:define><m:id>x</m:id><m:real>2</m:real></m:define></math></region>
              <region top="2"><math><m:eval><m:id>x</m:id></m:eval></math></region>
              <region region-id="43" top="3"><component item-idref="7">
                <inputs><m:id>x</m:id></inputs><outputs><m:id>x</m:id></outputs>
              </component></region>
              <region top="4"><math><m:eval><m:id>x</m:id></m:eval></math></region>
              <region region-id="44" top="5"><component>
                <inputs/><outputs><m:matrix rows="2" cols="1"><m:id>y</m:id><m:id subscript="1">z</m:id></m:matrix></outputs>
              </component></region>
              <region top="6"><math><m:eval><m:id>y</m:id></m:eval></math></region>
              <region top="7"><math><m:eval><m:id subscript="1">z</m:id></m:eval></math></region>
              <region top="8"><component><inputs/><outputs><m:placeholder/></outputs></component></region>
              <region top="9"><component><inputs><m:id>x</m:id></inputs><outputs/></component></region>
              <region top="10"><math><m:define><m:id>x</m:id><m:real>5</m:real></m:define></math></region>
              <region top="11"><math><m:eval><m:id>x</m:id></m:eval></math></region>
            </regions>
            <binaryContent/>
          </worksheet>"#;
        let check = |xml| {
            let mut sheet = Sheet::import(xml).unwrap();
            sheet.full();
            assert_eq!(sheet.display(1).unwrap(), "2");
            assert!(sheet.display(2).unwrap_err().contains("#43"));
            assert!(sheet.display(3).unwrap_err().ends_with("#3"));
            assert!(sheet.display(5).unwrap_err().ends_with("#5"));
            assert!(sheet.display(6).unwrap_err().ends_with("#5"));
            #[cfg(feature = "mcp")]
            {
                let (index, reason) = sheet.calculation_error_origin(3).unwrap();
                assert_eq!(index, 2);
                assert!(reason.contains("#43"));
                let (index, reason) = sheet.calculation_error_origin(6).unwrap();
                assert_eq!(index, 4);
                assert!(reason.contains("#44"));
            }
            assert_eq!(sheet.display(10).unwrap(), "5");
        };
        check(xml);
        #[cfg(feature = "mcp")]
        {
            let copy = crate::editing::export_xml(xml, true).unwrap();
            assert!(copy.contains("<component item-idref=\"7\">"));
            assert!(copy.contains("<binaryContent/>"));
            check(&copy);
        }
        let invalid = xml.replace(
            "<outputs><m:id>x</m:id></outputs>",
            "<outputs><m:unknown/></outputs>",
        );
        let error = Sheet::import(&invalid).err().unwrap();
        assert!(error.contains("#43") && error.contains("<component>"));
        let nested = xml.replace(
            "<component item-idref=\"7\">",
            "<unknownBlock/><component item-idref=\"7\">",
        );
        let error = Sheet::import(&nested).err().unwrap();
        assert!(error.contains("#43") && error.contains("<component>"));
    }

    #[test]
    fn reads_array_origin_from_builtin_variables() {
        let xml = r#"
            <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                       xmlns:m="http://schemas.mathsoft.com/math30">
              <settings>
                <calculation>
                  <builtInVariables array-origin="1"/>
                  <calculationBehavior automatic-recalculation="true"/>
                </calculation>
              </settings>
              <regions>
                <region top="1"><math><m:define><m:id>v</m:id><m:matrix rows="2" cols="1"><m:real>10</m:real><m:real>20</m:real></m:matrix></m:define></math></region>
                <region top="2"><math><m:eval><m:apply><m:indexer/><m:id>v</m:id><m:real>2</m:real></m:apply></m:eval></math></region>
              </regions>
            </worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert_eq!(sheet.display(1).unwrap(), "20");
    }

    #[test]
    fn global_define_applies_above_and_can_be_overridden_locally() {
        let xml = r#"
            <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                       xmlns:m="http://schemas.mathsoft.com/math30">
              <regions>
                <region region-id="1" top="10"><math><m:eval><m:apply><m:mult/><m:id>g</m:id><m:real>2</m:real></m:apply></m:eval></math></region>
                <region region-id="2" top="30"><math><m:define><m:id>g</m:id><m:real>10</m:real></m:define></math></region>
                <region region-id="3" top="50"><math><m:eval><m:apply><m:mult/><m:id>g</m:id><m:real>2</m:real></m:apply></m:eval></math></region>
                <region region-id="4" top="90"><math><m:globalDefine><m:id>g</m:id><m:real>9.8</m:real></m:globalDefine></math></region>
              </regions>
            </worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        // Region 0 (above local define) uses global g = 9.8
        assert_eq!(sheet.display(0).unwrap(), "19.6");
        // Region 2 (below local define) uses local g = 10
        assert_eq!(sheet.display(2).unwrap(), "20");
        // Editing global input (region 3) updates region 0 incrementally without affecting region 2
        sheet.set(3, Some(5.), None).unwrap();
        assert_eq!(sheet.incremental(), 2);
        assert_eq!(sheet.display(0).unwrap(), "10");
        assert_eq!(sheet.display(2).unwrap(), "20");
    }

    #[test]
    fn result_display_stored_precision_applies_to_display_and_details_without_affecting_csv() {
        let xml = r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
            xmlns:m="http://schemas.mathsoft.com/math30" xmlns:ls="urn:list-rs:worksheet">
            <pointReleaseData><ls:format precision="3"/></pointReleaseData>
            <regions>
              <region region-id="1" top="10"><math><m:eval><m:real>1.234567</m:real></m:eval></math></region>
              <region region-id="2" top="20" ls:result-precision="2">
                <math><m:eval><m:real>1.234567</m:real></m:eval></math>
              </region>
            </regions>
        </worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert_eq!(sheet.display(0).unwrap(), "1.23");
        assert_eq!(sheet.details(0).unwrap(), "1.23");
        assert_eq!(sheet.display_with_precision(0, Some(5)).unwrap(), "1.2346");
        assert_eq!(sheet.display_with_precision(1, Some(5)).unwrap(), "1.2");
        assert_eq!(sheet.export_csv(0, ',', None).unwrap().trim(), "1.234567");
    }

    #[test]
    fn result_display_linked_results_keep_their_source_sheet_format_across_two_references() {
        let dir =
            std::env::temp_dir().join(format!("list-rs-linked-format-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let leaf_path = dir.join("leaf.xmcd");
        let intermediate_path = dir.join("intermediate.xmcd");
        let parent_path = dir.join("parent.xmcd");
        let wrap = |settings, body| {
            format!(
                r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30" xmlns:m="http://schemas.mathsoft.com/math30"
                    xmlns:ls="urn:list-rs:worksheet" {settings}><regions>{body}</regions></worksheet>"#
            )
        };
        std::fs::write(
            &leaf_path,
            wrap(
                r#"ls:result-display="fixed" ls:result-radix="hex""#,
                r#"<region region-id="10" top="10">
                  <math><m:define><m:id>x</m:id><m:real>10</m:real></m:define></math>
               </region>"#,
            ),
        )
        .unwrap();
        std::fs::write(
            &intermediate_path,
            wrap(
                r#"ls:result-display="fixed" ls:result-radix="oct""#,
                r#"<region region-id="20" top="10"><reference href="leaf.xmcd"/></region>
               <region region-id="21" top="20">
                  <math><m:define><m:id>y</m:id><m:real>10</m:real></m:define></math>
               </region>"#,
            ),
        )
        .unwrap();
        std::fs::write(&parent_path, wrap(
            r#"ls:result-display="fixed" ls:result-radix="bin""#,
            r#"<region region-id="30" top="10"><reference href="intermediate.xmcd"/></region>
               <region region-id="31" top="20">
                  <math><m:eval><m:apply><m:plus/><m:id>x</m:id><m:id>y</m:id></m:apply></m:eval></math>
               </region>"#,
        )).unwrap();
        let mut sheet = Sheet::import_from_path(&parent_path).unwrap();
        sheet.full();
        let find = |id| {
            sheet
                .regions
                .iter()
                .position(|region| region.source_id == id)
                .unwrap()
        };
        assert_eq!(sheet.display(find("31")).unwrap(), "10100b");
        assert_eq!(
            sheet.details_with_precision(find("21"), Some(3)).unwrap(),
            "12o"
        );
        assert_eq!(
            sheet.details_with_precision(find("10"), Some(3)).unwrap(),
            "0ah"
        );
        assert_eq!(
            sheet.export_csv(find("10"), ',', None).unwrap().trim(),
            "10"
        );
        for file in [leaf_path, intermediate_path, parent_path] {
            std::fs::remove_file(file).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn references_resolve_relative_paths_overrides_cycles_missing_and_updates() {
        let dir = std::env::temp_dir().join(format!("list-rs-ref-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let lib_path = dir.join("lib.xmcd");
        let main_path = dir.join("main.xmcd");
        let cyc_a = dir.join("cyc_a.xmcd");
        let cyc_b = dir.join("cyc_b.xmcd");

        let wrap = |body: &str| {
            format!(
                r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30" xmlns:m="http://schemas.mathsoft.com/math30"><regions>{body}</regions></worksheet>"#
            )
        };

        // 1. Relative reference + override + live update after editing source
        std::fs::write(
            &lib_path,
            wrap(
                r#"<region region-id="1" top="10"><math><m:define><m:id>k</m:id><m:real>3</m:real></m:define></math></region>
                   <region region-id="2" top="30"><math><m:define><m:function><m:id>scale</m:id><m:boundVars><m:id>x</m:id></m:boundVars></m:function><m:apply><m:mult/><m:id>k</m:id><m:id>x</m:id></m:apply></m:define></math></region>"#,
            ),
        )
        .unwrap();
        std::fs::write(
            &main_path,
            wrap(
                r#"<region region-id="1" top="10"><reference href="lib.xmcd"/></region>
                   <region region-id="2" top="30"><math><m:eval><m:apply><m:id>scale</m:id><m:real>4</m:real></m:apply></m:eval></math></region>
                   <region region-id="3" top="50"><math><m:define><m:id>k</m:id><m:real>100</m:real></m:define></math></region>
                   <region region-id="4" top="70"><math><m:eval><m:id>k</m:id></m:eval></math></region>"#,
            ),
        )
        .unwrap();

        let mut sheet = Sheet::import_from_path(&main_path).unwrap();
        sheet.full();
        assert_eq!(sheet.display(1).unwrap(), "12");
        assert_eq!(sheet.display(3).unwrap(), "100");

        // Modify lib.xmcd source: k := 5 -> scale(4) becomes 20
        std::fs::write(
            &lib_path,
            wrap(
                r#"<region region-id="1" top="10"><math><m:define><m:id>k</m:id><m:real>5</m:real></m:define></math></region>
                   <region region-id="2" top="30"><math><m:define><m:function><m:id>scale</m:id><m:boundVars><m:id>x</m:id></m:boundVars></m:function><m:apply><m:mult/><m:id>k</m:id><m:id>x</m:id></m:apply></m:define></math></region>"#,
            ),
        )
        .unwrap();
        let mut reloaded = Sheet::import_from_path(&main_path).unwrap();
        reloaded.full();
        assert_eq!(reloaded.display(1).unwrap(), "20");

        #[cfg(feature = "mcp")]
        {
            let nested_path = dir.join("nested.xmcd");
            std::fs::write(&nested_path, wrap(
                r#"<region region-id="18" top="10"><math disable-calc="true"><m:globalDefine><m:id>k</m:id><m:real>5</m:real></m:globalDefine></math></region>"#,
            )).unwrap();
            std::fs::write(
                &lib_path,
                wrap(r#"<region region-id="8" top="10"><reference href="nested.xmcd"/></region>"#),
            )
            .unwrap();
            std::fs::write(&main_path, wrap(
                r#"<region region-id="1" top="10"><reference href="lib.xmcd"/></region>
                   <region region-id="2" top="30"><math><m:eval><m:id>k</m:id><m:result><m:real>99</m:real></m:result></m:eval></math></region>"#,
            )).unwrap();
            let mut sheet = Sheet::import_from_path(&main_path).unwrap();
            sheet.full();
            let (origin, reason) = sheet.calculation_error_origin(1).unwrap();
            let source = &sheet.regions[origin];
            assert_eq!(reason, DISABLED_CALCULATION);
            assert_eq!(source.source_id, "18");
            assert_eq!(source.reference_region, Some(0));
            assert_eq!(
                source.source_path.as_deref(),
                Some(nested_path.canonicalize().unwrap().as_path())
            );
            assert!(sheet.display(1).is_err());
        }

        // 2. Missing referenced file fails with clear error
        let missing_xml =
            wrap(r#"<region region-id="1" top="10"><reference href="nope.xmcd"/></region>"#);
        let err = Sheet::import_with_base(&missing_xml, Some(&dir))
            .err()
            .unwrap();
        assert!(err.contains("не найден"));

        // 3. Reference cycle (cyc_a -> cyc_b -> cyc_a) fails with cycle error
        std::fs::write(
            &cyc_a,
            wrap(r#"<region region-id="1" top="10"><reference href="cyc_b.xmcd"/></region>"#),
        )
        .unwrap();
        std::fs::write(
            &cyc_b,
            wrap(r#"<region region-id="1" top="10"><reference href="cyc_a.xmcd"/></region>"#),
        )
        .unwrap();
        let cyc_err = Sheet::import_from_path(&cyc_a).err().unwrap();
        assert!(cyc_err.contains("цикл"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn worksheet_tolerances_match_mathcad_and_ctol_recalculates_find() {
        let xml = include_str!("../fixtures/mathcad15-tolerances.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let report = sheet.verify_snapshots_report();
        assert!(report.ok, "{report:?}");
        assert_eq!(report.matched, 5);
        // Compare the actual tolerances independently of the sheet's notation.
        let tolerance = |s: &Sheet, i| {
            s.datum_for_export(i)
                .unwrap()
                .scalar()
                .unwrap()
                .real_scalar()
                .unwrap()
        };
        assert_eq!(tolerance(&sheet, 0), 0.002);
        assert_eq!(tolerance(&sheet, 1), 0.004);

        assert!(sheet.set_input(2, Some(0.0001), None).unwrap());
        assert_eq!(sheet.incremental(), 2);
        assert!(sheet.display(8).unwrap_err().contains("CTOL"));
        assert!(sheet.display(15).is_ok());
        sheet.set_input(2, None, None).unwrap();
        sheet.incremental();
        assert!(sheet.verify_snapshots_report().ok);

        let without_settings = xml
            .replace(" convergence-tolerance=\"0.002\"", "")
            .replace(" constraint-tolerance=\"0.004\"", "");
        let mut defaults = Sheet::import(&without_settings).unwrap();
        defaults.full();
        assert_eq!(tolerance(&defaults, 0), 0.001);
        assert_eq!(tolerance(&defaults, 1), 0.001);
    }

    #[test]
    fn native_find_rejects_residuals_above_ctol_and_invalid_ctol() {
        let xml = include_str!("../fixtures/mathcad15-tolerances-errors.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        for region in [6, 13, 20] {
            assert!(sheet.display(region).unwrap_err().contains("выше CTOL"));
        }
        assert!(sheet.display(27).unwrap_err().contains("неотрицательным"));
    }

    #[test]
    fn native_worksheet_result_format_uses_fixture_defaults_without_rounding_values() {
        let xml = include_str!("../fixtures/mathcad15-minerr-find-error.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let index = sheet
            .regions
            .iter()
            .position(|region| region.source_id == "36")
            .unwrap();
        assert_eq!(sheet.display(index).unwrap(), "2.121e-3");
        assert_eq!(
            sheet.display_with_precision(index, Some(12)).unwrap(),
            "2.12132034356e-3"
        );
        assert_eq!(
            sheet.export_csv(index, ',', None).unwrap().trim(),
            "0.00212132034356"
        );
    }

    #[test]
    fn native_scientific_and_engineering_result_formats_survive_export() {
        let xml = r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
            xmlns:m="http://schemas.mathsoft.com/math30">
            <settings><presentation><mathRendering><results>
              <scientific precision="2" show-trailing-zeros="true" use-e-notation="true"/>
            </results></mathRendering></presentation></settings>
            <regions>
              <region region-id="1" top="10"><math>
                <m:eval><m:real>120000</m:real></m:eval>
              </math></region>
              <region region-id="2" top="20"><math>
                <m:eval><m:real>999999.5</m:real></m:eval>
                <resultFormat><engineering precision="0" use-e-notation="true"/></resultFormat>
              </math></region>
              <region region-id="3" top="30"><math>
                <m:eval><m:real>12346</m:real></m:eval>
                <resultFormat><engineering precision="2" show-trailing-zeros="true"/></resultFormat>
              </math></region>
              <region region-id="4" top="40"><math>
                <m:eval><m:real>9.9</m:real></m:eval>
                <resultFormat><scientific precision="0"/></resultFormat>
              </math></region>
              <region region-id="5" top="50"><math>
                <m:eval><m:real>0.00012</m:real></m:eval>
                <resultFormat><scientific precision="1" use-e-notation="false"/></resultFormat>
              </math></region>
            </regions>
        </worksheet>"#;
        let check = |xml| {
            let mut sheet = Sheet::import(xml).unwrap();
            sheet.full();
            for (index, expected) in [
                "1.20E+005",
                "1E+006",
                "12.35 × 10³",
                "1 × 10¹",
                "1.2 × 10⁻⁴",
            ]
            .into_iter()
            .enumerate()
            {
                assert_eq!(sheet.display(index).unwrap(), expected);
            }
            assert_eq!(
                sheet.display_with_precision(0, Some(4)).unwrap(),
                "1.2000E+005"
            );
            assert_eq!(sheet.export_csv(2, ',', None).unwrap().trim(), "12346");
        };
        check(xml);
        #[cfg(feature = "mcp")]
        check(&crate::editing::export_xml(xml, true).unwrap());
    }

    #[test]
    fn native_fraction_and_mixed_number_results_survive_export() {
        let xml = r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
            xmlns:m="http://schemas.mathsoft.com/math30">
            <settings><presentation><mathRendering><results>
              <fraction precision="12" use-mixed-numbers="true"/>
            </results></mathRendering></presentation></settings>
            <regions>
              <region region-id="1" top="10"><math><m:eval><m:real>2.75</m:real></m:eval></math></region>
              <region region-id="2" top="20"><math>
                <m:eval><m:real>-2.75</m:real></m:eval>
                <resultFormat><fraction precision="12" use-mixed-numbers="1"/></resultFormat>
              </math></region>
              <region region-id="3" top="30"><math>
                <m:eval><m:real>-2.75</m:real></m:eval>
                <resultFormat><fraction precision="12" use-mixed-numbers="false"/></resultFormat>
              </math></region>
              <region region-id="4" top="40"><math><m:eval><m:real>-0.25</m:real></m:eval></math></region>
              <region region-id="5" top="50"><math><m:eval><m:real>-2</m:real></m:eval></math></region>
            </regions>
        </worksheet>"#;
        let check = |xml| {
            let mut sheet = Sheet::import(xml).unwrap();
            sheet.full();
            for (index, expected) in ["2 3/4", "-2 3/4", "-11/4", "-1/4", "-2"]
                .into_iter()
                .enumerate()
            {
                assert_eq!(sheet.display(index).unwrap(), expected);
            }
            assert_eq!(sheet.export_csv(1, ',', None).unwrap().trim(), "-2.75");
        };
        check(xml);
        #[cfg(feature = "mcp")]
        check(&crate::editing::export_xml(xml, true).unwrap());
    }

    #[test]
    fn native_mod_and_interval_root_match_saved_mathcad_values() {
        let mut sheet = Sheet::import(include_str!("../fixtures/mathcad15-mod-root.xmcd")).unwrap();
        sheet.full();
        let report = sheet.verify_snapshots_report();
        assert!(report.ok, "{report:?}");
        assert_eq!(report.matched, 13);
    }

    #[test]
    fn native_interval_root_observes_tol_and_recalculates_its_own_calls() {
        let xml = include_str!("../fixtures/mathcad15-root-tol-cases.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        let index = |id: &str| {
            sheet
                .regions
                .iter()
                .position(|region| region.source_id == id)
                .unwrap()
        };
        let [zero_divisor, tol, square, fifth, strict_square, no_root] =
            ["8", "9", "10", "11", "22", "28"].map(index);
        sheet.full();
        let number = |sheet: &Sheet, at: usize| {
            sheet.cache[at]
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .datum
                .scalar()
                .unwrap()
                .number
        };
        assert!(sheet.display(zero_divisor).unwrap_err().contains("ноль"));
        assert!(sheet.display(no_root).unwrap_err().contains("знаки"));
        let approximate = number(&sheet, square);
        assert!((approximate - 1.4142137901131409).abs() <= 1e-5);
        assert!((number(&sheet, fifth) - 1.1486983549948722).abs() <= 1e-5);
        let strict = number(&sheet, strict_square);
        assert!((strict - 2_f64.sqrt()).abs() < 1e-12);
        assert!(sheet.set_input(tol, Some(1e-12), None).unwrap());
        assert_eq!(sheet.incremental(), 3);
        assert_ne!(number(&sheet, square), approximate);
        assert!((number(&sheet, square) - strict).abs() < 1e-12);
        assert_eq!(number(&sheet, strict_square), strict);
    }

    #[test]
    fn native_minerr_updates_err_and_recalculates_its_dependents() {
        let xml = include_str!("../fixtures/mathcad15-minerr.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let report = sheet.verify_snapshots_report();
        assert!(report.ok, "{report:?}");
        assert_eq!(report.matched, 13);
        assert!(sheet.set_input(0, Some(5.), None).unwrap());
        assert_eq!(sheet.incremental(), 4);
        let solution: f64 = sheet.display(6).unwrap().parse().unwrap();
        let error = sheet.cache[7]
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .datum
            .scalar()
            .unwrap()
            .number;
        assert!((solution - 3.).abs() < 1e-8);
        assert!((error - 8_f64.sqrt()).abs() < 1e-8);
        assert_eq!(sheet.display(37).unwrap(), "50");
    }

    #[test]
    fn native_minerr_preserves_find_residual_and_propagates_a_later_failure() {
        let xml = include_str!("../fixtures/mathcad15-minerr-find-error.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let region = |id: &str| {
            sheet
                .regions
                .iter()
                .position(|region| region.source_id == id)
                .unwrap()
        };
        let error = sheet.cache[region("36")]
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .datum
            .scalar()
            .unwrap()
            .number;
        assert!((error - 0.0021213203435595661).abs() < 1e-10);
        let failed = region("42");
        assert!(sheet.display(failed).unwrap_err().contains("CTOL"));
        assert_eq!(
            sheet.display(region("43")).unwrap_err(),
            format!(
                "{}{n}",
                crate::eval::DEPENDENCY_ERROR_PREFIX,
                n = failed + 1
            )
        );
    }

    #[test]
    fn native_find_calculates_saved_results_and_updates_only_its_dependencies() {
        let xml = include_str!("../fixtures/mathcad15-given-find.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let report = sheet.verify_snapshots_report();
        assert!(report.ok, "{report:?}");
        assert_eq!(report.matched, 7);
        assert_eq!(sheet.display(20).unwrap(), "42");

        assert!(sheet.set_input(0, Some(14.), None).unwrap());
        assert_eq!(sheet.incremental(), 5);
        for (index, expected) in [(8, 8.), (9, 6.), (14, 3.), (19, -3.)] {
            let actual: f64 = sheet.display(index).unwrap().parse().unwrap();
            assert!((actual - expected).abs() < 1e-8, "region {index}: {actual}");
        }

        #[cfg(feature = "mcp")]
        {
            let changed = xml.replacen("<ml:real>10</ml:real>", "<ml:real>14</ml:real>", 1);
            let copy = crate::editing::export_xml(&changed, true).unwrap();
            assert!(copy.contains("<ml:Find"));
            let mut reopened = Sheet::import(&copy).unwrap();
            reopened.full();
            for (index, expected) in [(8, 8.), (9, 6.)] {
                let actual: f64 = reopened.display(index).unwrap().parse().unwrap();
                assert!((actual - expected).abs() < 1e-8, "region {index}: {actual}");
            }
            let direct: f64 = reopened.display(24).unwrap().parse().unwrap();
            assert!((direct - 5.).abs() < 1e-8);
        }
    }

    #[test]
    fn native_find_reports_unsupported_method_and_propagates_the_error() {
        let xml = include_str!("../fixtures/mathcad15-given-find.xmcd").replacen(
            "auto-method=\"true\" method=\"linear\"",
            "auto-method=\"false\" method=\"linear\"",
            1,
        );
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        assert!(sheet
            .display(6)
            .unwrap_err()
            .contains("метод решателя Mathcad: linear"));
        assert_eq!(
            sheet.display(7).unwrap_err(),
            format!("{}7", crate::eval::DEPENDENCY_ERROR_PREFIX)
        );
        assert!(sheet.display(8).is_err());
        assert!(sheet.display(9).is_err());
        let direct: f64 = sheet.display(24).unwrap().parse().unwrap();
        assert!((direct - 5.).abs() < 1e-8);
    }

    #[test]
    fn native_find_rejects_an_infeasible_system() {
        let xml = include_str!("../fixtures/mathcad15-given-find-infeasible.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert!(sheet
            .display(4)
            .unwrap_err()
            .contains("решатель не сошёлся"));
        assert_eq!(
            sheet.display(5).unwrap_err(),
            format!("{}5", crate::eval::DEPENDENCY_ERROR_PREFIX)
        );
    }

    #[test]
    fn given_find_and_given_minimize_solve_blocks_recalculate() {
        let xml = r#"
            <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                       xmlns:m="http://schemas.mathsoft.com/math30">
              <regions>
                <region region-id="1" top="10"><math><m:define><m:id>R</m:id><m:real>5</m:real></m:define></math></region>
                <region region-id="2" top="30"><math><m:define><m:id>x</m:id><m:real>3</m:real></m:define></math></region>
                <region region-id="3" top="50"><math><m:define><m:id>y</m:id><m:real>2</m:real></m:define></math></region>
                <region region-id="4" top="70"><math><m:id>Given</m:id></math></region>
                <region region-id="5" top="90"><math><m:apply><m:equal/><m:apply><m:plus/><m:apply><m:pow/><m:id>x</m:id><m:real>2</m:real></m:apply><m:apply><m:pow/><m:id>y</m:id><m:real>2</m:real></m:apply></m:apply><m:apply><m:pow/><m:id>R</m:id><m:real>2</m:real></m:apply></m:apply></math></region>
                <region region-id="6" top="110"><math><m:apply><m:equal/><m:apply><m:minus/><m:id>x</m:id><m:id>y</m:id></m:apply><m:real>1</m:real></m:apply></math></region>
                <region region-id="7" top="130"><math><m:define><m:id>sol</m:id><m:apply><m:id>Find</m:id><m:sequence><m:id>x</m:id><m:id>y</m:id></m:sequence></m:apply></m:define></math></region>
                <region region-id="8" top="150"><math><m:eval><m:apply><m:indexer/><m:id>sol</m:id><m:real>0</m:real></m:apply></m:eval></math></region>
                <region region-id="9" top="170"><math><m:eval><m:apply><m:indexer/><m:id>sol</m:id><m:real>1</m:real></m:apply></m:eval></math></region>
              </regions>
            </worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let x_val: f64 = sheet.display(7).unwrap().parse().unwrap();
        let y_val: f64 = sheet.display(8).unwrap().parse().unwrap();
        assert!((x_val - 4.0).abs() < 1e-6);
        assert!((y_val - 3.0).abs() < 1e-6);

        // Constrained optimization: minimize x^2 + y^2 subject to x + y >= 4 -> (2, 2)
        let opt_xml = r#"
            <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                       xmlns:m="http://schemas.mathsoft.com/math30">
              <regions>
                <region region-id="1" top="10"><math><m:define><m:id>x</m:id><m:real>0</m:real></m:define></math></region>
                <region region-id="2" top="30"><math><m:define><m:id>y</m:id><m:real>0</m:real></m:define></math></region>
                <region region-id="3" top="50"><math><m:define><m:function><m:id>f</m:id><m:boundVars><m:id>a</m:id><m:id>b</m:id></m:boundVars></m:function><m:apply><m:plus/><m:apply><m:pow/><m:id>a</m:id><m:real>2</m:real></m:apply><m:apply><m:pow/><m:id>b</m:id><m:real>2</m:real></m:apply></m:apply></m:define></math></region>
                <region region-id="4" top="70"><math><m:id>Given</m:id></math></region>
                <region region-id="5" top="90"><math><m:apply><m:greaterOrEqual/><m:apply><m:plus/><m:id>x</m:id><m:id>y</m:id></m:apply><m:real>4</m:real></m:apply></math></region>
                <region region-id="6" top="110"><math><m:define><m:id>opt</m:id><m:apply><m:id>Minimize</m:id><m:sequence><m:id>f</m:id><m:id>x</m:id><m:id>y</m:id></m:sequence></m:apply></m:define></math></region>
                <region region-id="7" top="130"><math><m:eval><m:apply><m:indexer/><m:id>opt</m:id><m:real>0</m:real></m:apply></m:eval></math></region>
              </regions>
            </worksheet>"#;
        let mut opt_sheet = Sheet::import(opt_xml).unwrap();
        opt_sheet.full();
        let ox: f64 = opt_sheet.display(6).unwrap().parse().unwrap();
        assert!((ox - 2.0).abs() < 1e-3);
        let forced = opt_xml.replace(
            "<m:id>Minimize</m:id>",
            r#"<m:Minimize auto-method="false" method="conjugate"/>"#,
        );
        let mut sheet = Sheet::import(&forced).unwrap();
        sheet.full();
        sheet.display(5).unwrap();
        assert!((sheet.display(6).unwrap().parse::<f64>().unwrap() - 2.).abs() < 1e-3);
    }

    #[test]
    fn box_optimizer_frees_unblocked_axes_and_rejects_unbounded_progress() {
        let xml = include_str!("../fixtures/solver-box-limits.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        for index in [1, 5] {
            let point = sheet
                .datum_for_export(index)
                .unwrap()
                .vector_values()
                .unwrap();
            assert_eq!(point.len(), 2);
            assert_eq!(point[0].number, 0.);
            assert!((point[1].number - 3.).abs() < 1e-6, "{point:?}");
        }
        assert!(sheet.display(3).unwrap_err().contains("итераций"));
        assert_eq!(sheet.display(4).unwrap(), "3");
    }

    #[test]
    fn given_parametric_solvers_preserve_scope_and_branch() {
        for (xml, expected) in [
            (
                include_str!("../fixtures/mathcad15-solve-reference/params.xmcd"),
                &[(4, 3.), (5, 5.), (11, 6.)][..],
            ),
            (
                include_str!("../fixtures/mathcad15-solve-reference/local.xmcd"),
                &[(4, 10.), (5, 16.)][..],
            ),
            (
                include_str!("../fixtures/mathcad15-solve-reference/seed.xmcd"),
                &[(4, 3.), (5, -3.)][..],
            ),
        ] {
            for tol in ["0.001", "0.000000001"] {
                let doc = xml.replace(
                    r#"convergence-tolerance="0.001""#,
                    &format!(r#"convergence-tolerance="{tol}""#),
                );
                let mut sheet = Sheet::import(&doc).unwrap();
                sheet.full();
                for &(i, target) in expected {
                    let actual = sheet.display(i).unwrap().parse::<f64>().unwrap();
                    assert!((actual - target).abs() < 1e-8, "{i}: {actual}");
                }
            }
        }
    }

    #[test]
    fn pdesolve_native_validation_and_recalc() {
        let xml = include_str!("../fixtures/mathcad15-pde/heat.xmcd");
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let probe = |s: &Sheet| {
            s.display_with_precision(11, Some(15))
                .unwrap()
                .parse::<f64>()
                .unwrap()
        };
        let before = probe(&sheet);
        assert!((before - (-std::f64::consts::PI.powi(2) / 16.).exp()).abs() < 1e-10);
        sheet.set(0, Some(0.5), None).unwrap();
        sheet.full();
        assert!((probe(&sheet) - before * before).abs() < 1e-10);
        for bad in [
            xml.replace("5-pt-diff", "other"),
            xml.replace(">41</ml:real>", ">1</ml:real>"),
            xml.replace(r#"subscript="xx""#, r#"subscript="xxx""#),
            xml.replace(">0.25</ml:real>", ">-0.25</ml:real>"),
        ] {
            let mut s = Sheet::import(&bad).unwrap();
            s.full();
            let error = s.display(6).unwrap_err();
            assert!(error.contains("Pdesolve"), "{error}");
            assert!(s.display(11).is_err());
            assert!(s.display(0).is_ok());
        }
    }

    #[test]
    fn given_conjugate_bounds() {
        let xml = include_str!("../fixtures/mathcad15-ode-reference/box.xmcd");
        for doc in [
            xml.to_string(),
            xml.replace(r#"auto-method="true""#, r#"auto-method="false""#),
        ] {
            let mut sheet = Sheet::import(&doc).unwrap();
            sheet.full();
            for i in [6, 11] {
                assert_eq!(sheet.display(i).unwrap(), "2");
            }
        }
    }

    #[test]
    fn given_minimize_rejects_infeasible_constraints() {
        let xml = r#"
            <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                       xmlns:m="http://schemas.mathsoft.com/math30">
              <regions>
                <region region-id="1" top="10"><math><m:define><m:id>x</m:id><m:real>0</m:real></m:define></math></region>
                <region region-id="2" top="30"><math><m:define><m:function><m:id>f</m:id><m:boundVars><m:id>a</m:id></m:boundVars></m:function><m:apply><m:pow/><m:id>a</m:id><m:real>2</m:real></m:apply></m:define></math></region>
                <region region-id="3" top="50"><math><m:id>Given</m:id></math></region>
                <region region-id="4" top="70"><math><m:apply><m:greaterOrEqual/><m:id>x</m:id><m:real>2</m:real></m:apply></math></region>
                <region region-id="5" top="90"><math><m:apply><m:lessOrEqual/><m:id>x</m:id><m:real>0</m:real></m:apply></math></region>
                <region region-id="6" top="110"><math><m:define><m:id>opt</m:id><m:apply><m:id>Minimize</m:id><m:sequence><m:id>f</m:id><m:id>x</m:id></m:sequence></m:apply></m:define></math></region>
              </regions>
            </worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        let error = sheet.display(5).unwrap_err();
        assert!(error.contains("удовлетворяющую ограничениям"), "{error}");
    }

    #[test]
    fn imports_collapsible_area_regions_and_affine_temperature_units() {
        let xml = r#"
            <worksheet xmlns="http://schemas.mathsoft.com/worksheet30"
                       xmlns:m="http://schemas.mathsoft.com/math30">
              <regions>
                <area>
                  <regions>
                    <region region-id="1" top="10"><math><m:define><m:id>T</m:id><m:apply><m:id>C</m:id><m:real>25</m:real></m:apply></m:define></math></region>
                  </regions>
                </area>
                <region region-id="2" top="50"><math><m:eval><m:id>T</m:id><m:unitOverride><m:id>°C</m:id></m:unitOverride></m:eval></math></region>
                <region region-id="3" top="90"><math><m:eval><m:id>T</m:id><m:unitOverride><m:id>°F</m:id></m:unitOverride></m:eval></math></region>
              </regions>
            </worksheet>"#;
        let mut sheet = Sheet::import(xml).unwrap();
        sheet.full();
        assert_eq!(sheet.display(1).unwrap(), "25 °C");
        assert_eq!(sheet.display(2).unwrap(), "77 °F");
    }
}
