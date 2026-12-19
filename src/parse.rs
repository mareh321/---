use crate::eval::{
    CalculusDomain, CalculusExpr, Datum, Expr, Function, IndexedAssignment, Integral,
    IntegralBound, IntegralCall, IntegralMethod, NameRef, RootIntervalExpr, Stmt, TableRead,
    TableWrite, MAX_CELLS,
};
use crate::value::{canonical_unit, Calc, UnitSystem, Value};
use roxmltree::Node;
use std::{collections::HashMap, path::Path, sync::Arc};

pub const ML: &str = "http://schemas.mathsoft.com/math30";
pub(crate) const COLUMN_MAJOR_MATRIX: &str = "list-rs:column-major";
const WORKSHEET: &str = "http://schemas.mathsoft.com/worksheet30";
pub type Xml<'a, 'input> = Node<'a, 'input>;

pub fn named(node: Xml<'_, '_>, ns: &str, name: &str) -> bool {
    node.has_tag_name((ns, name))
}

pub fn elements<'a, 'input>(node: Xml<'a, 'input>) -> impl Iterator<Item = Xml<'a, 'input>> {
    node.children().filter(Node::is_element)
}

pub fn kind<'input>(node: Xml<'_, 'input>) -> &'input str {
    node.tag_name().name()
}

pub fn identifier(node: Xml<'_, '_>) -> Calc<String> {
    if !named(node, ML, "id") {
        return Err(format!(
            "идентификатор типа <{}> не поддерживается",
            kind(node)
        ));
    }
    let name = node
        .text()
        .filter(|name| !name.is_empty())
        .ok_or("пустое имя")?;
    if let Some(subscript) = node.attribute("subscript") {
        return Ok(format!("{name}.{subscript}"));
    }
    Ok(name.into())
}

pub(crate) fn real(node: Xml<'_, '_>) -> Calc<f64> {
    let data = node.text().ok_or("пустое число")?.trim();
    data.parse().map_err(|_| format!("неверное число {data}"))
}

fn scalar(node: Xml<'_, '_>) -> Calc<Value> {
    if node.tag_name().namespace() != Some(ML) {
        return Err("неверное пространство имён числа".into());
    }
    match kind(node) {
        "real" => Value::scalar(real(node)?),
        "imag" => Value::complex(0., real(node)?),
        "complex" => {
            let mut items = elements(node).peekable();
            let mut part = |name| {
                if items.peek().is_some_and(|&n| named(n, ML, name)) {
                    real(items.next().unwrap())
                } else {
                    Ok(0.)
                }
            };
            let re = part("real")?;
            let im = part("imag")?;
            if items.next().is_some() {
                return Err("лишние поля комплексного числа".into());
            }
            Value::complex(re, im)
        }
        _ => Err("ожидается число".into()),
    }
}

fn dimensions(node: Xml<'_, '_>) -> Calc<(usize, usize)> {
    let read = |name| {
        node.attribute(name)
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&n| n > 0 && n <= MAX_CELLS)
            .ok_or("неверный размер массива")
    };
    let (rows, cols) = (read("rows")?, read("cols")?);
    if rows > MAX_CELLS / cols {
        return Err("слишком большой массив".into());
    }
    Ok((rows, cols))
}

pub(crate) fn mathcad_source(node: Xml<'_, '_>) -> bool {
    elements(node.document().root_element())
        .find(|&child| named(child, WORKSHEET, "metadata"))
        .and_then(|metadata| elements(metadata).find(|&child| named(child, WORKSHEET, "generator")))
        .and_then(|generator| generator.text())
        .is_some_and(|generator| generator.trim_start().starts_with("Mathcad"))
}

fn matrix_is_column_major(node: Xml<'_, '_>) -> bool {
    if node
        .children()
        .any(|child| child.is_comment() && child.text() == Some(COLUMN_MAJOR_MATRIX))
    {
        return true;
    }
    let document = node.document();
    if !mathcad_source(node) {
        return false;
    }
    // Before 0.6.17 List serialized its own matrix literals by rows, including
    // formulas added to native sheets. Its compact outer tags identify those edits.
    if node
        .ancestors()
        .any(|ancestor| named(ancestor, ML, "result"))
    {
        return true;
    }
    let source = document.input_text();
    let legacy_formula = node
        .ancestors()
        .find(|ancestor| {
            ancestor
                .parent()
                .is_some_and(|parent| named(parent, WORKSHEET, "math"))
        })
        .is_some_and(|statement| {
            statement.attributes().len() == 0
                && source[statement.range()]
                    .starts_with(&format!("<ml:{} xmlns:ml=\"{ML}\"", kind(statement)))
        });
    let legacy_region = node
        .ancestors()
        .find(|&ancestor| named(ancestor, WORKSHEET, "region"))
        .is_some_and(|region| {
            region.attribute("align-x").is_none()
                && source[region.range()]
                    .starts_with(&format!("<region xmlns=\"{WORKSHEET}\" region-id="))
        });
    !(legacy_formula || legacy_region)
}

pub(crate) fn matrix_cells<'a, 'i>(node: Xml<'a, 'i>) -> Calc<Vec<Xml<'a, 'i>>> {
    let (rows, cols) = dimensions(node)?;
    let entries: Vec<_> = elements(node).collect();
    if entries.len() != rows * cols {
        return Err("неверное число ячеек массива".into());
    }
    if rows == 1 || cols == 1 || !matrix_is_column_major(node) {
        return Ok(entries);
    }
    Ok((0..rows * cols)
        .map(|i| entries[i % cols * rows + i / cols])
        .collect())
}

#[cfg(test)]
mod matrix_xml_tests {
    use super::*;

    #[test]
    fn native_and_legacy_matrix_order_can_coexist() {
        let xml = format!(
            r#"<worksheet xmlns="{WORKSHEET}" xmlns:ml="{ML}">
              <metadata><generator>Mathcad Professional 14.1</generator></metadata>
              <regions>
                <region><math><ml:eval placeholderMultiplicationStyle="default" xmlns:ml="{ML}">
                  <ml:matrix rows="2" cols="2"><ml:real>1</ml:real><ml:real>3</ml:real><ml:real>2</ml:real><ml:real>4</ml:real></ml:matrix>
                </ml:eval></math></region>
                <region><math><ml:eval xmlns:ml="{ML}">
                  <ml:matrix rows="2" cols="2"><ml:real>1</ml:real><ml:real>2</ml:real><ml:real>3</ml:real><ml:real>4</ml:real></ml:matrix>
                  <ml:matrix rows="2" cols="2"><!--{COLUMN_MAJOR_MATRIX}--><ml:real>1</ml:real><ml:real>3</ml:real><ml:real>2</ml:real><ml:real>4</ml:real></ml:matrix>
                </ml:eval></math></region>
              </regions>
            </worksheet>"#
        );
        let document = roxmltree::Document::parse(&xml).unwrap();
        for matrix in document
            .descendants()
            .filter(|&node| named(node, ML, "matrix"))
        {
            assert_eq!(
                matrix_cells(matrix)
                    .unwrap()
                    .into_iter()
                    .map(|cell| real(cell).unwrap())
                    .collect::<Vec<_>>(),
                [1., 2., 3., 4.]
            );
        }
    }
}

pub(crate) fn expand_sequence<'a, 'i>(
    nodes: impl Iterator<Item = Xml<'a, 'i>>,
) -> Vec<Xml<'a, 'i>> {
    let mut flat = Vec::new();
    for node in nodes {
        if named(node, ML, "sequence") {
            flat.extend(elements(node));
        } else {
            flat.push(node);
        }
    }
    flat
}

fn snapshot_scalar(node: Xml<'_, '_>) -> Calc<Value> {
    if !named(node, ML, "unitedValue") {
        return scalar(node);
    }
    const UNITS: &str = "http://schemas.mathsoft.com/units10";
    let mut parts = elements(node);
    let mut value = scalar(parts.next().ok_or("в эталоне отсутствует число")?)?;
    let monomial = parts
        .next()
        .filter(|&unit| named(unit, UNITS, "unitMonomial"))
        .ok_or("неподдерживаемая запись единиц в эталоне")?;
    let mut factors = elements(monomial).peekable();
    if parts.next().is_some() || factors.peek().is_none() {
        return Err("неверный формат единиц в эталоне".into());
    }
    for factor in factors {
        let unit = factor
            .attribute("unit")
            .and_then(canonical_unit)
            .ok_or("неподдерживаемая единица в эталоне")?;
        if !named(factor, UNITS, "unitReference") || elements(factor).next().is_some() {
            return Err("неподдерживаемая степень единицы в эталоне".into());
        }
        let power = factor
            .attribute("power-numerator")
            .unwrap_or("1")
            .parse::<i16>()
            .map_err(|_| "неверная степень единицы в эталоне")?;
        let scale = Value::constant(unit).ok_or("неизвестная базовая единица")?;
        let denominator = factor
            .attribute("power-denominator")
            .unwrap_or("1")
            .parse::<u16>()
            .map_err(|_| "неверный знаменатель степени единицы в эталоне")?;
        value = value.binary("mult", scale.power_ratio(power, denominator)?)?;
    }
    Ok(value)
}

pub fn snapshot(eval: Xml<'_, '_>) -> Option<Calc<Datum>> {
    let node = elements(eval).find(|&n| named(n, ML, "result"))?;
    let node = elements(node).next()?;
    Some(snapshot_value(node, 0))
}

fn snapshot_value(node: Xml<'_, '_>, depth: usize) -> Calc<Datum> {
    if depth > 16 {
        return Err("слишком большая глубина эталонного массива".into());
    }
    if named(node, ML, "matrix") {
        let (rows, cols) = dimensions(node)?;
        let values = matrix_cells(node)?
            .into_iter()
            .map(|cell| snapshot_value(cell, depth + 1))
            .collect::<Calc<_>>()?;
        Datum::array(rows, cols, values)
    } else if named(node, ML, "str") {
        Ok(Datum::Text(node.text().unwrap_or_default().into()))
    } else {
        snapshot_scalar(node).map(Datum::from)
    }
}

pub fn eval_operand<'a, 'i>(node: Xml<'a, 'i>) -> Xml<'a, 'i> {
    if named(node, ML, "eval") {
        elements(node).next().unwrap_or(node)
    } else {
        node
    }
}

pub fn display_unit<'a, 'i>(node: Xml<'a, 'i>) -> Option<Xml<'a, 'i>> {
    if !named(node, ML, "eval") {
        return None;
    }
    elements(node)
        .find(|&n| named(n, ML, "unitOverride"))
        .and_then(|n| elements(n).next())
        .filter(|&n| !named(n, ML, "placeholder"))
}

pub(crate) struct OdeTerm<'a, 'i> {
    pub name: String,
    pub order: usize,
    pub point: Xml<'a, 'i>,
}

pub(crate) fn ode_term<'a, 'i>(node: Xml<'a, 'i>) -> Option<OdeTerm<'a, 'i>> {
    if !named(node, ML, "apply") {
        return None;
    }
    let mut parts = elements(node);
    let op = parts.next()?;
    if named(op, ML, "id") {
        let full = identifier(op).ok()?;
        let name = full.trim_end_matches(['\'', '′']);
        let order = full[name.len()..].chars().count();
        let args = expand_sequence(parts);
        let [point] = args.as_slice() else {
            return None;
        };
        return (!name.is_empty()).then(|| OdeTerm {
            name: name.to_owned(),
            order,
            point: *point,
        });
    }
    if !named(op, ML, "derivative") {
        return None;
    }
    let lambda = parts.next().filter(|&node| named(node, ML, "lambda"))?;
    let order = if let Some(degree) = parts.next() {
        if !named(degree, ML, "degree") {
            return None;
        }
        let mut values = elements(degree);
        let value = values.next()?;
        if values.next().is_some() {
            return None;
        }
        if named(value, ML, "placeholder") {
            1
        } else {
            let number = real(value).ok()?;
            if number <= 0. || number.fract() != 0. || number > 32. {
                return None;
            }
            number as usize
        }
    } else {
        1
    };
    if parts.next().is_some() {
        return None;
    }
    let mut parts = elements(lambda);
    let vars = parts.next().filter(|&node| named(node, ML, "boundVars"))?;
    let mut names = elements(vars);
    let independent = identifier(names.next()?).ok()?;
    let body = parts.next()?;
    if !named(body, ML, "apply")
        || !elements(body)
            .next()
            .is_some_and(|node| named(node, ML, "id"))
    {
        return None;
    }
    let term = ode_term(body)?;
    (names.next().is_none()
        && parts.next().is_none()
        && term.order == 0
        && identifier(term.point).ok()? == independent)
        .then_some(OdeTerm { order, ..term })
}

pub(crate) fn ode_slot(slot: usize) -> Calc<Expr> {
    Ok(Expr::Index(
        Box::new(Expr::Param(1)),
        vec![Expr::Literal(Value::scalar(slot as f64)?)],
        Box::new(Expr::Literal(Value::scalar(0.)?)),
    ))
}

pub enum Target<'a, 'i> {
    Variable(String),
    Function(String, Calc<Vec<String>>),
    Indexed(String, Vec<Xml<'a, 'i>>),
    Vector(Vec<String>),
}

impl Target<'_, '_> {
    pub fn names(&self) -> &[String] {
        match self {
            Self::Variable(name) | Self::Function(name, _) | Self::Indexed(name, _) => {
                std::slice::from_ref(name)
            }
            Self::Vector(names) => names,
        }
    }
}

pub(crate) fn vector_names(node: Xml<'_, '_>) -> Calc<Vec<String>> {
    let (rows, cols) = dimensions(node)?;
    if rows != 1 && cols != 1 || rows.max(cols) > 32 {
        return Err("ожидается вектор из 1–32 имён".into());
    }
    let names = elements(node).map(identifier).collect::<Calc<Vec<_>>>()?;
    if names.len() != rows.max(cols)
        || names
            .iter()
            .enumerate()
            .any(|(slot, name)| names[..slot].contains(name))
    {
        return Err("вектор имён содержит пропуск или повтор".into());
    }
    Ok(names)
}

pub fn target<'a, 'i>(node: Xml<'a, 'i>) -> Calc<Target<'a, 'i>> {
    let mut items = elements(node);
    if named(node, ML, "matrix") {
        return Ok(Target::Vector(vector_names(node)?));
    }
    if named(node, ML, "function") {
        let name = identifier(items.next().ok_or("у функции нет имени")?)?;
        let args = items
            .next()
            .filter(|&n| named(n, ML, "boundVars"))
            .ok_or("нет аргументов функции")?;
        return Ok(Target::Function(
            name,
            elements(args).map(identifier).collect(),
        ));
    }
    if named(node, ML, "apply") {
        let op = items.next().ok_or("нет операции в левой части")?;
        if named(op, ML, "id") {
            return Ok(Target::Function(
                identifier(op)?,
                expand_sequence(items).into_iter().map(identifier).collect(),
            ));
        }
        if named(op, ML, "indexer") {
            let name = identifier(items.next().ok_or("у массива нет имени")?)?;
            return Ok(Target::Indexed(name, expand_sequence(items)));
        }
    }
    Ok(Target::Variable(identifier(node)?))
}

pub(crate) struct WorksheetDefaults {
    pub origin: Value,
    pub tol: Value,
    pub ctol: Value,
    pub unit_system: UnitSystem,
    pub directory: Option<Arc<Path>>,
    pub prn_precision: Value,
    pub prn_width: Value,
}

pub struct Compiler<'a> {
    pub names: &'a HashMap<String, NameRef>,
    pub deps: &'a mut Vec<usize>,
    pub(crate) defaults: &'a WorksheetDefaults,
}

impl Compiler<'_> {
    fn reference(&mut self, name: &str) -> Option<usize> {
        let &NameRef::Value(index) = self.names.get(name)? else {
            return None;
        };
        self.deps.push(index);
        Some(index)
    }

    fn origin(&mut self) -> Expr {
        self.reference("ORIGIN")
            .map(Expr::Ref)
            .unwrap_or(Expr::Literal(self.defaults.origin))
    }

    pub(crate) fn constraint_tolerance(&mut self) -> Expr {
        self.reference("CTOL")
            .map(Expr::Ref)
            .unwrap_or(Expr::Literal(self.defaults.ctol))
    }

    fn resolve_name(&mut self, name: String, params: &[String], locals: &[String]) -> Calc<Expr> {
        if locals.contains(&name) {
            return Ok(Expr::Local(name));
        }
        if let Some(index) = params.iter().position(|param| param == &name) {
            return Ok(Expr::Param(index));
        }
        if let Some(&reference) = self.names.get(&name) {
            self.deps.push(reference.index());
            return Ok(match reference {
                NameRef::Value(index) => Expr::Ref(index),
                NameRef::Projected(index, slot) => Expr::Projected(index, slot),
                NameRef::SolverError(index) => Expr::SolverError(index),
            });
        }
        let value = match name.as_str() {
            "ORIGIN" => Some(self.defaults.origin),
            "TOL" => Some(self.defaults.tol),
            "CTOL" => Some(self.defaults.ctol),
            "PRNPRECISION" => Some(self.defaults.prn_precision),
            "PRNCOLWIDTH" => Some(self.defaults.prn_width),
            _ => self.defaults.unit_system.constant(&name),
        };
        value
            .map(Expr::Literal)
            .ok_or_else(|| format!("неизвестное имя {name}"))
    }

    pub(crate) fn expression_tolerance(&mut self) -> Calc<Expr> {
        self.resolve_name("TOL".into(), &[], &[])
    }

    fn integral_bound(
        &mut self,
        node: Xml<'_, '_>,
        params: &[String],
        locals: &mut Vec<String>,
        depth: usize,
    ) -> Calc<IntegralBound<Expr>> {
        let mut candidate = node;
        let mut negative = false;
        for _ in depth..64 {
            if named(candidate, ML, "parens") {
                if let Some(inner) = elements(candidate).next() {
                    candidate = inner;
                    continue;
                }
            }
            if named(candidate, ML, "apply") {
                let mut parts = elements(candidate);
                if let (Some(op), Some(inner), None) = (parts.next(), parts.next(), parts.next()) {
                    if named(op, ML, "neg") || named(op, ML, "minus") {
                        negative = !negative;
                        candidate = inner;
                        continue;
                    }
                }
            }
            if named(candidate, ML, "id") {
                let name = identifier(candidate)?;
                if name == "∞"
                    || (name == "inf"
                        && !self.names.contains_key("inf")
                        && !params.iter().chain(locals.iter()).any(|name| name == "inf"))
                {
                    return Ok(IntegralBound::Infinite { negative });
                }
            }
            break;
        }
        Ok(IntegralBound::Finite(
            self.compile(node, params, locals, depth)?,
        ))
    }

    fn integral(
        &mut self,
        [first, second]: [Xml<'_, '_>; 2],
        method: IntegralMethod,
        params: &[String],
        locals: &mut Vec<String>,
        depth: usize,
    ) -> Calc<Integral> {
        Ok(Integral {
            bounds: [
                self.integral_bound(first, params, locals, depth + 1)?,
                self.integral_bound(second, params, locals, depth + 1)?,
            ],
            method,
            breakpoints: None,
            tolerance: self.resolve_name("TOL".into(), params, locals)?,
        })
    }

    fn compile_calculus(
        &mut self,
        operator_node: Xml<'_, '_>,
        args: &[Xml<'_, '_>],
        params: &[String],
        locals: &mut Vec<String>,
        depth: usize,
    ) -> Calc<Expr> {
        let operator = kind(operator_node);
        let (lambda, limit) = match args {
            [lambda] => (*lambda, None),
            [lambda, limit] => (*lambda, Some(*limit)),
            _ => return Err(format!("{operator}: неверное число полей оператора")),
        };
        if operator == "product" && limit.is_none() && !named(lambda, ML, "lambda") {
            let vector = self.compile(lambda, params, locals, depth + 1)?;
            return Ok(Expr::Builtin("prod".into(), vec![vector]));
        }
        if !named(lambda, ML, "lambda") {
            return Err(format!(
                "{operator}: ожидается выражение с переменной оператора"
            ));
        }
        let mut parts = elements(lambda);
        let variables = parts
            .next()
            .filter(|&node| named(node, ML, "boundVars"))
            .ok_or_else(|| format!("{operator}: отсутствует переменная оператора"))?;
        let mut variables = elements(variables);
        let variable = identifier(variables.next().ok_or("не задана переменная оператора")?)?;
        let body = parts.next().ok_or("оператор без выражения")?;
        if variables.next().is_some() || parts.next().is_some() {
            return Err(format!(
                "{operator}: поддерживается одна переменная и одно выражение"
            ));
        }

        // Limits and the differentiation point belong to the enclosing expression.
        let domain = if operator == "derivative" {
            let order = limit
                .map(|degree| {
                    let mut values = elements(degree);
                    let value = values
                        .next()
                        .filter(|_| named(degree, ML, "degree") && values.next().is_none())
                        .ok_or("производная требует одно выражение порядка")?;
                    self.compile(value, params, locals, depth + 1)
                })
                .transpose()?;
            CalculusDomain::Derivative {
                point: self.resolve_name(variable.clone(), params, locals)?,
                order,
            }
        } else if limit.is_none() && matches!(operator, "summation" | "product") {
            CalculusDomain::RangeFold {
                range: self.resolve_name(variable.clone(), params, locals)?,
                op: if operator == "summation" {
                    "plus"
                } else {
                    "mult"
                },
            }
        } else {
            let bounds = limit
                .filter(|&node| named(node, ML, "bounds"))
                .ok_or_else(|| format!("{operator}: нужны явные нижняя и верхняя границы"))?;
            let mut limits = elements(bounds);
            let first = limits.next().ok_or("не задана нижняя граница")?;
            let second = limits.next().ok_or("не задана верхняя граница")?;
            if limits.next().is_some() {
                return Err("ожидаются две границы оператора".into());
            }
            if operator == "integral" {
                // In automatic mode the saved algorithm describes a previous
                // choice of Mathcad, not a request to force it after edits.
                let method = if matches!(
                    operator_node.attribute("auto-algorithm"),
                    Some("true" | "1")
                ) {
                    IntegralMethod::Adaptive
                } else {
                    match operator_node.attribute("algorithm") {
                        Some("limit-end-points") => IntegralMethod::Singular,
                        Some("romberg") => IntegralMethod::Romberg,
                        Some("equal-interval") => IntegralMethod::EqualInterval,
                        Some("oscillating") => IntegralMethod::Oscillating,
                        Some("infinite") => IntegralMethod::Infinite,
                        Some("adaptive") | None => IntegralMethod::Adaptive,
                        Some(name) => {
                            return Err(format!("integ: неизвестный метод интегрирования {name}"))
                        }
                    }
                };
                CalculusDomain::Integral(self.integral(
                    [first, second],
                    method,
                    params,
                    locals,
                    depth,
                )?)
            } else {
                let interval = [
                    self.compile(first, params, locals, depth + 1)?,
                    self.compile(second, params, locals, depth + 1)?,
                ];
                if operator == "summation" {
                    CalculusDomain::Sum(interval)
                } else {
                    CalculusDomain::Product(interval)
                }
            }
        };

        locals.push(variable.clone());
        let body = self.compile(body, params, locals, depth + 1);
        locals.pop();
        Ok(Expr::Calculus(Box::new(CalculusExpr {
            domain,
            variable,
            body: body?,
        })))
    }

    pub fn definition(&mut self, target: Target<'_, '_>, node: Xml<'_, '_>) -> Calc<Expr> {
        match target {
            Target::Variable(_) => self.expression(node),
            Target::Vector(names) => {
                Ok(Expr::Unpack(Box::new(self.expression(node)?), names.len()))
            }
            Target::Function(_, params) => {
                let params = params?;
                if params.len() > 32
                    || params
                        .iter()
                        .enumerate()
                        .any(|(i, p)| params[..i].contains(p))
                {
                    return Err("слишком много или повторяющиеся аргументы функции".into());
                }
                let mut locals = Vec::new();
                let body = self.compile(node, &params, &mut locals, 0)?;
                Ok(Expr::Function(Arc::new(Function { params, body })))
            }
            Target::Indexed(name, args) => {
                if !(1..=2).contains(&args.len()) {
                    return Err("ожидается один или два индекса".into());
                }
                let previous = self.reference(&name);
                let indices = args
                    .into_iter()
                    .map(|n| self.expression(n))
                    .collect::<Calc<_>>()?;
                let origin = self.origin();
                let body = self.expression(node)?;
                Ok(Expr::Assign(Box::new(IndexedAssignment {
                    previous,
                    indices,
                    origin,
                    body,
                })))
            }
        }
    }

    pub(crate) fn symbolic(
        &mut self,
        node: Xml<'_, '_>,
        params: &[String],
        locals: &[String],
        numeric: bool,
    ) -> Calc<Expr> {
        let program = crate::symbolic::SymbolicProgram::from_xml(node)?;
        let mut used = std::collections::HashSet::new();
        program.collect_vars(&mut used);
        let mut names: Vec<_> = used.into_iter().collect();
        names.sort();
        let mut bindings = Vec::new();
        for name in names {
            // Unbound names are formal symbols, even when they spell a unit.
            if locals.contains(&name) || params.contains(&name) || self.names.contains_key(&name) {
                let source = self.resolve_name(name.clone(), params, locals)?;
                bindings.push((name, source));
            }
        }
        Ok(Expr::Symbolic {
            program: Box::new(program),
            bindings,
            numeric,
        })
    }

    pub fn expression(&mut self, node: Xml<'_, '_>) -> Calc<Expr> {
        self.expression_with_params(node, &[])
    }

    pub(crate) fn expression_with_params(
        &mut self,
        node: Xml<'_, '_>,
        params: &[String],
    ) -> Calc<Expr> {
        self.compile(node, params, &mut Vec::new(), 0)
    }

    pub(crate) fn ode_rhs(
        &mut self,
        node: Xml<'_, '_>,
        params: &[String],
        states: &[(String, usize)],
    ) -> Calc<Expr> {
        let mut locals = states
            .iter()
            .flat_map(|(name, count)| (0..*count).map(move |order| format!("\0ode:{name}:{order}")))
            .collect();
        self.compile(node, params, &mut locals, 0)
    }

    pub fn expression_with_locals(
        &mut self,
        node: Xml<'_, '_>,
        initial_locals: &[String],
        params: &[String],
    ) -> Calc<Expr> {
        let mut locals = initial_locals.to_vec();
        self.compile(node, params, &mut locals, 0)
    }

    fn compile_block(
        &mut self,
        nodes: &[Xml<'_, '_>],
        params: &[String],
        locals: &mut Vec<String>,
        depth: usize,
    ) -> Calc<Vec<Stmt>> {
        if depth > 96 {
            return Err("слишком большая глубина программного блока".into());
        }
        let mut stmts: Vec<Stmt> = Vec::with_capacity(nodes.len());
        for &node in nodes {
            if node.tag_name().namespace() != Some(ML) {
                return Err("неподдерживаемое пространство имён в программе".into());
            }
            match kind(node) {
                "otherwise" => {
                    let body_nodes: Vec<_> = elements(node).collect();
                    let else_stmts =
                        self.compile_stmt_list(&body_nodes, params, locals, depth + 1)?;
                    if let Some(Stmt::If { else_branch, .. }) = stmts.last_mut() {
                        *else_branch = else_stmts;
                    } else {
                        stmts.extend(else_stmts);
                    }
                }
                _ => {
                    stmts.push(self.compile_stmt(node, params, locals, depth + 1)?);
                }
            }
        }
        Ok(stmts)
    }

    fn compile_stmt_list(
        &mut self,
        nodes: &[Xml<'_, '_>],
        params: &[String],
        locals: &mut Vec<String>,
        depth: usize,
    ) -> Calc<Vec<Stmt>> {
        if let [single] = nodes {
            if named(*single, ML, "program") {
                let inner: Vec<_> = elements(*single).collect();
                return self.compile_block(&inner, params, locals, depth + 1);
            }
        }
        self.compile_block(nodes, params, locals, depth + 1)
    }

    fn compile_stmt(
        &mut self,
        node: Xml<'_, '_>,
        params: &[String],
        locals: &mut Vec<String>,
        depth: usize,
    ) -> Calc<Stmt> {
        if depth > 96 || node.tag_name().namespace() != Some(ML) {
            return Err("неподдерживаемое пространство имён или глубина программы".into());
        }
        match kind(node) {
            "localDefine" => {
                let items: Vec<_> = elements(node).collect();
                let [lhs, rhs, ..] = items.as_slice() else {
                    return Err("localDefine требует переменную и выражение".into());
                };
                if named(*lhs, ML, "apply") {
                    let mut lhs_parts = elements(*lhs);
                    if let Some(op) = lhs_parts.next() {
                        if named(op, ML, "indexer") {
                            let idx_args = expand_sequence(lhs_parts);
                            let (arr_node, idx_nodes) = idx_args
                                .split_first()
                                .ok_or("localDefine: нет имени массива")?;
                            if !(1..=2).contains(&idx_nodes.len()) {
                                return Err("ожидается один или два индекса".into());
                            }
                            let name = identifier(*arr_node)?;
                            let indices = idx_nodes
                                .iter()
                                .map(|&n| self.compile(n, params, locals, depth + 1))
                                .collect::<Calc<Vec<_>>>()?;
                            let value = self.compile(*rhs, params, locals, depth + 1)?;
                            if !locals.contains(&name) {
                                locals.push(name.clone());
                            }
                            return Ok(Stmt::LocalIndexedAssign {
                                name,
                                indices,
                                origin: self.origin(),
                                value,
                            });
                        }
                    }
                }
                let name = identifier(*lhs)?;
                let expr = self.compile(*rhs, params, locals, depth + 1)?;
                if !locals.contains(&name) {
                    locals.push(name.clone());
                }
                Ok(Stmt::LocalAssign(name, expr))
            }
            "if" => {
                let items: Vec<_> = elements(node).collect();
                match items.as_slice() {
                    [cond, then_node] => {
                        let cond = self.compile(*cond, params, locals, depth + 1)?;
                        let then_branch =
                            self.compile_stmt_list(&[*then_node], params, locals, depth + 1)?;
                        Ok(Stmt::If {
                            cond,
                            then_branch,
                            else_branch: Vec::new(),
                        })
                    }
                    [cond, then_node, else_node] => {
                        let cond = self.compile(*cond, params, locals, depth + 1)?;
                        let then_branch =
                            self.compile_stmt_list(&[*then_node], params, locals, depth + 1)?;
                        let else_nodes: Vec<_> = if named(*else_node, ML, "otherwise") {
                            elements(*else_node).collect()
                        } else {
                            vec![*else_node]
                        };
                        let else_branch =
                            self.compile_stmt_list(&else_nodes, params, locals, depth + 1)?;
                        Ok(Stmt::If {
                            cond,
                            then_branch,
                            else_branch,
                        })
                    }
                    _ => Err("if в программе требует условие и ветку (и опционально иначе)".into()),
                }
            }
            "for" => {
                let items: Vec<_> = elements(node).collect();
                let [var_node, iter_node, body_node] = items.as_slice() else {
                    return Err("for требует переменную, диапазон/вектор и тело цикла".into());
                };
                let var = identifier(*var_node)?;
                let iter = self.compile(*iter_node, params, locals, depth + 1)?;
                if !locals.contains(&var) {
                    locals.push(var.clone());
                }
                let body = self.compile_stmt_list(&[*body_node], params, locals, depth + 1)?;
                Ok(Stmt::For { var, iter, body })
            }
            "while" => {
                let items: Vec<_> = elements(node).collect();
                let [cond_node, body_node] = items.as_slice() else {
                    return Err("while требует условие и тело цикла".into());
                };
                let cond = self.compile(*cond_node, params, locals, depth + 1)?;
                let body = self.compile_stmt_list(&[*body_node], params, locals, depth + 1)?;
                Ok(Stmt::While { cond, body })
            }
            "return" => {
                let expr_node = elements(node).next().ok_or("return требует выражение")?;
                Ok(Stmt::Return(self.compile(
                    expr_node,
                    params,
                    locals,
                    depth + 1,
                )?))
            }
            "break" => Ok(Stmt::Break),
            "continue" => Ok(Stmt::Continue),
            _ => Ok(Stmt::Expr(self.compile(node, params, locals, depth + 1)?)),
        }
    }

    fn compile(
        &mut self,
        node: Xml<'_, '_>,
        params: &[String],
        locals: &mut Vec<String>,
        depth: usize,
    ) -> Calc<Expr> {
        if depth > 96 || node.tag_name().namespace() != Some(ML) {
            return Err("неподдерживаемое пространство имён или глубина формулы".into());
        }
        match kind(node) {
            "real" | "imag" | "complex" => Ok(Expr::Literal(scalar(node)?)),
            "str" => Ok(Expr::Text(node.text().unwrap_or_default().into())),
            "id" => self.resolve_name(identifier(node)?, params, locals),
            "symEval" => self.symbolic(node, params, locals, true),
            "parens" | "eval" => {
                let child = elements(node).next().ok_or("пустое выражение")?;
                self.compile(child, params, locals, depth + 1)
            }
            "program" => {
                let children: Vec<_> = elements(node).collect();
                let mut inner_locals = locals.clone();
                let stmts = self.compile_block(&children, params, &mut inner_locals, depth + 1)?;
                Ok(Expr::Program(stmts))
            }
            "matrix" => {
                let (rows, cols) = dimensions(node)?;
                let values = matrix_cells(node)?
                    .into_iter()
                    .map(|n| self.compile(n, params, locals, depth + 1))
                    .collect::<Calc<_>>()?;
                Ok(Expr::Matrix(rows, cols, values))
            }
            "range" => {
                let items = expand_sequence(elements(node))
                    .into_iter()
                    .map(|n| self.compile(n, params, locals, depth + 1))
                    .collect::<Calc<_>>()?;
                Ok(Expr::Range(items))
            }
            "apply" => {
                let mut children = elements(node);
                let operator = children.next().ok_or("нет операции")?;
                if operator.tag_name().namespace() != Some(ML) {
                    return Err("неизвестное пространство имён операции".into());
                }
                let args = expand_sequence(children);
                if args.len() > 32 {
                    return Err("слишком много аргументов".into());
                }
                if params
                    .get(1)
                    .is_some_and(|param| param == crate::eval::ODE_STATE_ARG)
                {
                    if let Some(term) = ode_term(node) {
                        let prefix = format!("\0ode:{}:", term.name);
                        let key = format!("{prefix}{}", term.order);
                        if let Some(slot) = locals.iter().position(|local| local == &key) {
                            if identifier(term.point).as_deref() != Ok(params[0].as_str()) {
                                return Err(format!(
                                    "Odesolve: вызов {} должен использовать {}",
                                    term.name, params[0]
                                ));
                            }
                            return ode_slot(slot);
                        }
                        if locals.iter().any(|local| local.starts_with(&prefix)) {
                            return Err(format!(
                                "Odesolve: производная порядка {} для {} не выражена явно",
                                term.order, term.name
                            ));
                        }
                    }
                }
                let tag = kind(operator);
                if matches!(tag, "derivative" | "integral" | "summation" | "product") {
                    return self.compile_calculus(operator, &args, params, locals, depth);
                }
                if named(operator, ML, "indexer") {
                    let (array, indices) = args.split_first().ok_or("нет массива")?;
                    let array = self.compile(*array, params, locals, depth + 1)?;
                    let indices = indices
                        .iter()
                        .map(|&n| self.compile(n, params, locals, depth + 1))
                        .collect::<Calc<_>>()?;
                    return Ok(Expr::Index(
                        Box::new(array),
                        indices,
                        Box::new(self.origin()),
                    ));
                }
                // Mathcad stores fy(k)(t) as an apply whose operator is itself an apply.
                if named(operator, ML, "apply") {
                    let callee = self.compile(operator, params, locals, depth + 1)?;
                    let arguments = args
                        .into_iter()
                        .map(|arg| self.compile(arg, params, locals, depth + 1))
                        .collect::<Calc<Vec<_>>>()?;
                    return Ok(Expr::Invoke(Box::new(callee), arguments));
                }
                let is_call = named(operator, ML, "id");
                let name = if is_call {
                    identifier(operator)?
                } else {
                    kind(operator).into()
                };
                if matches!(name.as_str(), "mult" | "scale" | "div")
                    && args.iter().any(|&arg| {
                        identifier(arg).ok().is_some_and(|id| {
                            matches!(id.as_str(), "°C" | "°F")
                                && !self.names.contains_key(&id)
                                && !params.contains(&id)
                                && !locals.contains(&id)
                        })
                    })
                {
                    return Err("Для температуры используйте °C(x) или °F(x), для разности температур — Δ°C или Δ°F".into());
                }
                if is_call && name == "root" && !self.names.contains_key("root") {
                    if let [body, variable, a, b] = args.as_slice() {
                        let variable = identifier(*variable)?;
                        let bounds = [
                            self.compile(*a, params, locals, depth + 1)?,
                            self.compile(*b, params, locals, depth + 1)?,
                        ];
                        let tolerance = self.resolve_name("TOL".into(), params, locals)?;
                        let mut root_locals = locals.clone();
                        root_locals.push(variable.clone());
                        let body = self.compile(*body, params, &mut root_locals, depth + 1)?;
                        return Ok(Expr::RootInterval(Box::new(RootIntervalExpr {
                            variable,
                            body,
                            bounds,
                            tolerance,
                        })));
                    }
                }
                if is_call
                    && matches!(
                        name.as_str(),
                        "integ" | "integ_singular" | "integ_romberg" | "integ_estimate"
                    )
                    && !self.names.contains_key(&name)
                {
                    if let [function, first, second, extra @ ..] = args.as_slice() {
                        let method = match name.as_str() {
                            "integ_singular" => IntegralMethod::Singular,
                            "integ_romberg" => IntegralMethod::Romberg,
                            _ => IntegralMethod::Adaptive,
                        };
                        let mut integral =
                            self.integral([*first, *second], method, params, locals, depth)?;
                        match extra {
                            [] => {}
                            [points]
                                if method == IntegralMethod::Singular
                                    || name == "integ_estimate" =>
                            {
                                integral.breakpoints =
                                    Some(self.compile(*points, params, locals, depth + 1)?);
                            }
                            _ => return Err(format!("{name}: неверное число аргументов")),
                        }
                        return Ok(Expr::IntegralCall(Box::new(IntegralCall {
                            function: self.compile(*function, params, locals, depth + 1)?,
                            report_error: name == "integ_estimate",
                            integral,
                        })));
                    }
                }
                if is_call && name == "READCSV" && !self.names.contains_key(&name) {
                    let Some((&path, optional)) = args
                        .split_first()
                        .filter(|(_, trailing)| trailing.len() <= 4)
                    else {
                        return Err(
                            "READCSV требует имя файла и до четырёх дополнительных аргументов"
                                .into(),
                        );
                    };
                    let path = self.compile(path, params, locals, depth + 1)?;
                    let mut arguments = [None, None, None, None];
                    for (&node, slot) in optional.iter().zip(&mut arguments) {
                        if !named(node, ML, "placeholder") {
                            *slot = Some(self.compile(node, params, locals, depth + 1)?);
                        }
                    }
                    return Ok(Expr::ReadTable(
                        TableRead::Csv(Box::new(arguments)),
                        Box::new(path),
                        self.defaults.directory.clone(),
                    ));
                }
                let mut args = args
                    .into_iter()
                    .map(|n| self.compile(n, params, locals, depth + 1))
                    .collect::<Calc<Vec<_>>>()?;
                if is_call {
                    if let Some(&reference) = self.names.get(&name) {
                        self.deps.push(reference.index());
                        return Ok(Expr::Call(reference, args));
                    }
                    let table = match name.as_str() {
                        "READPRN" => Some(TableRead::Prn),
                        _ => None,
                    };
                    if let Some(format) = table {
                        let [path] = <[_; 1]>::try_from(args)
                            .map_err(|_| format!("{name} требует один аргумент: имя файла"))?;
                        return Ok(Expr::ReadTable(
                            format,
                            Box::new(path),
                            self.defaults.directory.clone(),
                        ));
                    }
                    if matches!(name.as_str(), "WRITECSV" | "WRITEPRN" | "APPENDPRN") {
                        let [first, second] = <[_; 2]>::try_from(args).map_err(|_| {
                            format!("{name} требует два аргумента: матрицу и имя файла")
                        })?;
                        let (format, path, matrix) = if name == "WRITECSV" {
                            (TableWrite::Csv, second, first)
                        } else {
                            let format = TableWrite::Prn {
                                append: name == "APPENDPRN",
                                precision: self.resolve_name(
                                    "PRNPRECISION".into(),
                                    params,
                                    locals,
                                )?,
                                width: self.resolve_name("PRNCOLWIDTH".into(), params, locals)?,
                            };
                            (format, first, second)
                        };
                        return Ok(Expr::WriteTable(
                            Box::new((format, path, matrix)),
                            self.defaults.directory.clone(),
                        ));
                    }
                    if name == "odesolve_until" && args.len() >= 8 {
                        if args.len() > 8 {
                            return Err(
                                "odesolve_until: ожидается не более восьми аргументов".into()
                            );
                        }
                        args.push(self.origin());
                    }
                    if matches!(name.as_str(), "Rkadapt" | "rkadapt" | "Adams" | "BDF")
                        && args.len() == 5
                    {
                        args.push(self.resolve_name("TOL".into(), params, locals)?);
                    }
                } else if matches!(name.as_str(), "matcol" | "matrow") && args.len() == 2 {
                    args.push(self.origin());
                }
                if name == "if" {
                    let [test, yes, no] =
                        <[_; 3]>::try_from(args).map_err(|_| "if требует три аргумента")?;
                    return Ok(Expr::Conditional(
                        Box::new(test),
                        Box::new(yes),
                        Box::new(no),
                    ));
                }
                let op = match name.as_str() {
                    "absval" => "abs",
                    "conjugate" => "conj",
                    other => other,
                };
                Ok(Expr::Builtin(op.into(), args))
            }
            other => Err(format!("неподдерживаемое выражение <{other}>")),
        }
    }
}
