//! Mathcad 15 encodes partial derivatives as subscripts on two-argument
//! function calls. Match the complete stencil before choosing a solver.
use super::*;

fn interval<'a, 'i>(node: Xml<'a, 'i>) -> Calc<[Xml<'a, 'i>; 2]> {
    if named(node, ML, "matrix")
        && matches!(
            (node.attribute("rows"), node.attribute("cols")),
            (Some("2"), Some("1")) | (Some("1"), Some("2"))
        )
    {
        let mut items = elements(node);
        if let (Some(a), Some(b), None) = (items.next(), items.next(), items.next()) {
            return Ok([a, b]);
        }
    }
    Err("Pdesolve: границы каждой оси задаются вектором из двух элементов".into())
}

fn call<'a, 'i>(node: Xml<'a, 'i>) -> Option<(Xml<'a, 'i>, [Xml<'a, 'i>; 2])> {
    if !named(node, ML, "apply") {
        return None;
    }
    let mut parts = elements(node);
    let op = parts.next()?;
    let args = parse::expand_sequence(parts);
    Some((op, args.try_into().ok()?))
}

fn is_id(node: Xml<'_, '_>, name: &str) -> bool {
    named(node, ML, "id") && node.attribute("subscript").is_none() && node.text() == Some(name)
}

fn at(node: Xml<'_, '_>, bound: Xml<'_, '_>) -> bool {
    if named(node, ML, "real") && named(bound, ML, "real") {
        return matches!((parse::real(node),parse::real(bound)), (Ok(x),Ok(y)) if x == y);
    }
    matches!((identifier(node),identifier(bound)), (Ok(x),Ok(y)) if x == y)
}

struct Fields {
    names: Vec<String>,
    axes: [String; 2],
}

impl Fields {
    fn component(&self, node: Xml<'_, '_>, slot: usize, derivative: Option<&str>) -> bool {
        let Some((id, [x, t])) = call(node) else {
            return false;
        };
        named(id, ML, "id")
            && id.text() == Some(self.names[slot].as_str())
            && id.attribute("subscript") == derivative
            && is_id(x, &self.axes[0])
            && is_id(t, &self.axes[1])
    }

    fn coefficient(&self, term: Xml<'_, '_>, compiler: &mut Compiler<'_>) -> Calc<(usize, Expr)> {
        let (factor, coefficient) = match call(term) {
            Some((op, [a, b])) if named(op, ML, "mult") => {
                if call(a).is_some_and(|(id, _)| id.attribute("subscript").is_some()) {
                    (a, Some(b))
                } else {
                    (b, Some(a))
                }
            }
            _ => (term, None),
        };
        let x = &self.axes[0];
        let order = if self.component(factor, 0, Some(&format!("{x}{x}"))) {
            2
        } else if self.component(factor, 0, Some(x)) {
            1
        } else {
            return Err("Pdesolve: ожидается первая или вторая производная по пространству".into());
        };
        let value = match coefficient {
            None => Expr::Literal(Value::scalar(1.)?),
            Some(c) => {
                // A worksheet may already bind a range to x or t. A variable
                // coefficient must not accidentally capture that value.
                if c.descendants().any(|id| {
                    named(id, ML, "id")
                        && self
                            .names
                            .iter()
                            .chain(&self.axes)
                            .any(|s| id.text() == Some(s.as_str()))
                }) {
                    return Err(
                        "Pdesolve: коэффициенты не должны зависеть от координат или решения".into(),
                    );
                }
                compiler.expression(c)?
            }
        };
        Ok((order, value))
    }
}

pub(super) fn compile<'a, 'i>(
    operator: Xml<'a, 'i>,
    args: &[Xml<'a, 'i>],
    constraints: &[PendingConstraint<'a, 'i>],
    target: &parse::Target<'a, 'i>,
    compiler: &mut Compiler<'_>,
) -> Calc<Expr> {
    if let Some(method) = operator.attribute("method").filter(|m| *m != "5-pt-diff") {
        return Err(format!("Pdesolve: неподдерживаемый метод {method}"));
    }
    let [form, space, x_range, time, t_range, grid @ ..] = args else {
        return Err("Pdesolve: ожидаются функции, две оси и их интервалы".into());
    };
    let names = if named(*form, ML, "matrix") {
        parse::vector_names(*form)?
    } else {
        vec![identifier(*form)?]
    };
    if !matches!(
        (names.len(), target),
        (1, parse::Target::Variable(_)) | (2, parse::Target::Vector(_))
    ) || target.names().len() != names.len()
    {
        return Err("Pdesolve: нужен один результат либо вектор из смещения и скорости".into());
    }
    let axes = [identifier(*space)?, identifier(*time)?];
    if axes[0] == axes[1]
        || axes.iter().any(|a| names.contains(a))
        || axes.iter().chain(&names).any(|n| n.contains('.'))
    {
        return Err("Pdesolve: нужны разные имена осей и функций без индексов".into());
    }
    let fields = Fields { names, axes };
    let [x0, x1] = interval(*x_range)?;
    let [t0, t1] = interval(*t_range)?;
    let bounds = [
        compiler.expression(x0)?,
        compiler.expression(x1)?,
        compiler.expression(t0)?,
        compiler.expression(t1)?,
    ];
    let grid = match grid {
        [] => [
            Expr::Literal(Value::scalar(50.)?),
            Expr::Literal(Value::scalar(50.)?),
        ],
        [nx, nt] => [compiler.expression(*nx)?, compiler.expression(*nt)?],
        _ => return Err("Pdesolve: задайте обе размерности сетки или ни одной".into()),
    };
    let wave = fields.names.len() == 2;
    let mut initial: Vec<Option<Expr>> = fields.names.iter().map(|_| None).collect();
    let mut edges = [false; 2];
    let mut velocity = false;
    let mut diffusion = None;
    let mut drift = None;
    let [x, t] = &fields.axes;
    for &(relation, lhs, rhs) in constraints {
        if relation != ConstraintKind::Eq {
            return Err("Pdesolve: допускаются только равенства".into());
        }
        let Some((id, [a, b])) = call(lhs) else {
            return Err(
                "Pdesolve: слева нужна функция двух аргументов с возможным индексом производной"
                    .into(),
            );
        };
        let slot = fields
            .names
            .iter()
            .position(|name| named(id, ML, "id") && id.text() == Some(name.as_str()))
            .ok_or("Pdesolve: неизвестная функция в условии")?;
        if id.attribute("subscript").is_none() {
            if is_id(a, x) && at(b, t0) {
                if initial[slot].is_some() {
                    return Err("Pdesolve: начальное условие задано дважды".into());
                }
                if rhs
                    .descendants()
                    .any(|n| is_id(n, t) || fields.names.iter().any(|name| is_id(n, name)))
                {
                    return Err("Pdesolve: начальное условие может зависеть только от пространства и параметров листа".into());
                }
                initial[slot] =
                    Some(compiler.expression_with_params(rhs, std::slice::from_ref(x))?);
            } else if slot == 0 && is_id(b, t) && (at(a, x0) || at(a, x1)) {
                let edge = usize::from(at(a, x1));
                if std::mem::replace(&mut edges[edge], true) {
                    return Err("Pdesolve: повтор граничного условия".into());
                }
                if !named(rhs, ML, "real") || parse::real(rhs)? != 0. {
                    return Err(
                        "Pdesolve: поддерживаются только нулевые граничные условия Дирихле".into(),
                    );
                }
            } else {
                return Err(
                    "Pdesolve: условие не соответствует началу времени или границам пространства"
                        .into(),
                );
            }
            continue;
        }
        if !fields.component(lhs, slot, Some(t)) {
            return Err("Pdesolve: слева ожидается первая производная по времени".into());
        }
        if wave && slot == 0 {
            if velocity || !fields.component(rhs, 1, None) {
                return Err(
                    "Pdesolve: для волны нужна одна связь производной смещения со скоростью".into(),
                );
            }
            velocity = true;
            continue;
        }
        if diffusion.is_some() {
            return Err("Pdesolve: повтор эволюционного уравнения".into());
        }
        let mut terms = Vec::new();
        ode_additive_terms(rhs, true, 0, &mut terms)
            .map_err(|_| "Pdesolve: слишком длинное уравнение")?;
        for (positive, term) in terms {
            let (order, mut value) = fields.coefficient(term, compiler)?;
            if !positive {
                value = Expr::Builtin("neg".into(), vec![value]);
            }
            let entry = match order {
                2 => &mut diffusion,
                1 if !wave => &mut drift,
                _ => return Err(
                    "Pdesolve: для волны допускается только вторая пространственная производная"
                        .into(),
                ),
            };
            if entry.replace(value).is_some() {
                return Err("Pdesolve: повтор пространственной производной".into());
            }
        }
        if diffusion.is_none() {
            return Err("Pdesolve: нет второй пространственной производной".into());
        }
    }
    if !edges.iter().all(|edge| *edge) {
        return Err("Pdesolve: нужны условия на обоих концах пространственного интервала".into());
    }
    if wave && !velocity {
        return Err("Pdesolve: отсутствует уравнение скорости".into());
    }
    let initial = initial
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or("Pdesolve: задайте начальное условие для каждой функции")?;
    Ok(Expr::PdeBlock(std::sync::Arc::new(crate::eval::PdeBlock {
        axes: fields.axes,
        bounds,
        grid,
        diffusion: diffusion.ok_or("Pdesolve: отсутствует эволюционное уравнение")?,
        drift: drift.unwrap_or(Expr::Literal(Value::scalar(0.)?)),
        initial,
    })))
}
