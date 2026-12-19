//! Symbolic operators with a local variable, independent of worksheet bindings.
use super::{
    elements, from_ml_node, identifier, kind, named, polynomial, series, substitute_bounded, Calc,
    HashMap, HashSet, SymExpr as E, Xml, ML,
};

#[derive(Debug, PartialEq)]
pub(super) enum Operator {
    Derivative(String, E, bool),
    Integral(String, Option<(E, E)>),
    Limit(String, E, series::Side),
}

/// Ordinary subtrees stay in the algebra engine. Only nodes on the path
/// to an operator need a separate scope during worksheet evaluation.
#[derive(Debug, PartialEq)]
pub(super) enum Operand {
    Plain(E),
    Bind(Operator, Box<Operand>),
    Call(String, Vec<Operand>),
}

impl Operand {
    pub(super) fn plain(self) -> Calc<E> {
        match self {
            Self::Plain(e) => Ok(e),
            _ => Err("оператор анализа в аргументе команды не поддерживается".into()),
        }
    }

    pub(super) fn call(name: String, args: Vec<Self>) -> Calc<Self> {
        if args.iter().all(|arg| matches!(arg, Self::Plain(_))) {
            let args = args
                .into_iter()
                .map(Self::plain)
                .collect::<Calc<Vec<_>>>()?;
            Ok(Self::Plain(super::application(name, args)))
        } else {
            Ok(Self::Call(name, args))
        }
    }

    pub(super) fn collect_vars(&self, out: &mut HashSet<String>) {
        match self {
            Self::Plain(e) => e.collect_vars(out),
            Self::Bind(op, body) => {
                // A binder must never remove a free reference in a sibling.
                let mut inner = HashSet::new();
                body.collect_vars(&mut inner);
                inner.remove(op.variable());
                out.extend(inner);
                op.collect_vars(out);
            }
            Self::Call(_, args) => {
                for arg in args {
                    arg.collect_vars(out);
                }
            }
        }
    }

    pub(super) fn evaluate(&self, mut env: HashMap<String, E>) -> Calc<(E, E)> {
        let mut guards = Vec::new();
        let value = self.lower(&mut env, &mut guards, &mut 16_384)?;
        // Keep cancelled denominators in the source checked after substitute.
        let source = if guards.is_empty() {
            value.clone()
        } else {
            guards.push(value.clone());
            E::Func("\0domain".into(), guards)
        };
        Ok((value, source))
    }

    fn lower(
        &self,
        env: &mut HashMap<String, E>,
        guards: &mut Vec<E>,
        budget: &mut usize,
    ) -> Calc<E> {
        match self {
            Self::Plain(e) => {
                let value = substitute_bounded(e, env)?;
                check_size(&value, budget)?;
                Ok(value)
            }
            Self::Call(name, args) => {
                let args = args
                    .iter()
                    .map(|arg| arg.lower(env, guards, budget))
                    .collect::<Calc<_>>()?;
                Ok(super::application(name.clone(), args))
            }
            Self::Bind(op, body) => {
                let start = guards.len();
                let previous = env.remove(op.variable());
                let input = body.lower(env, guards, budget)?;
                // Point, bounds and degree are outside this operator's lambda.
                if let Some(value) = previous {
                    env.insert(op.variable().to_owned(), value);
                }
                let result = op.apply(&input, env)?;
                // In native sheets differentiate locally, then evaluate at the outer binding.
                let (input, result) = if let Operator::Derivative(x, _, true) = op {
                    if let Some(at) = env.get(x) {
                        let binding = HashMap::from([(x.clone(), at.clone())]);
                        for guard in &mut guards[start..] {
                            *guard = substitute_bounded(guard, &binding)?;
                        }
                        (
                            substitute_bounded(&input, &binding)?,
                            substitute_bounded(&result, &binding)?,
                        )
                    } else {
                        (input, result)
                    }
                } else {
                    (input, result)
                };
                check_size(&result, budget)?;
                match op {
                    Operator::Limit(..) => guards.truncate(start),
                    Operator::Integral(x, Some((lo, hi))) => {
                        if guards.len() > start {
                            let a = substitute_bounded(lo, env)?.simplify()?;
                            let b = substitute_bounded(hi, env)?.simplify()?;
                            for guard in &guards[start..] {
                                check_interval(guard, x, &a, &b)?;
                            }
                            guards.truncate(start);
                        }
                    }
                    _ if !input.collect_domain().is_empty() => guards.push(input),
                    _ => {}
                }
                Ok(result)
            }
        }
    }
}

impl Operator {
    pub(super) fn parse(node: Xml<'_, '_>, depth: usize) -> Calc<Operand> {
        let mut nodes = elements(node);
        let tag = nodes.next().ok_or("нет символьного оператора")?;
        let lambda = nodes
            .next()
            .filter(|&v| named(v, ML, "lambda"))
            .ok_or("ожидается lambda с переменной и выражением")?;
        let mut parts = elements(lambda);
        let vars = parts
            .next()
            .filter(|&v| named(v, ML, "boundVars"))
            .ok_or("нет переменной оператора")?;
        let mut vars = elements(vars);
        let x = identifier(vars.next().ok_or("не задана переменная оператора")?)?;
        if node.ancestors().filter(|&n| named(n, ML, "lambda")).count() >= 8 {
            return Err("допускается до 8 вложенных символьных операторов".into());
        }
        let body = super::parse_operand(parts.next().ok_or("нет выражения оператора")?, depth + 1)?;
        let extra = nodes.next();
        if nodes.next().is_some() || vars.next().is_some() || parts.next().is_some() {
            return Err("нужны одна переменная и одно выражение".into());
        }
        let params = extra
            .map(|v| {
                // Mathcad 15 puts the entire approach expression after lambda.
                // Keep accepting the point wrapper from earlier List files.
                if kind(tag) == "limit" && !named(v, ML, "point") {
                    return from_ml_node(v, depth + 1).map(|p| vec![p]);
                }
                elements(v)
                    .map(|p| from_ml_node(p, depth + 1))
                    .collect::<Calc<Vec<_>>>()
            })
            .transpose()?
            .unwrap_or_default();
        let op = match (kind(tag), extra.map(kind), params.as_slice()) {
            ("derivative", None, []) => {
                Self::Derivative(x, E::Num(1.), crate::parse::mathcad_source(node))
            }
            ("derivative", Some("degree"), [n]) => {
                Self::Derivative(x, n.clone(), crate::parse::mathcad_source(node))
            }
            ("integral", None, []) => Self::Integral(x, None),
            ("integral", Some("bounds"), [a, b]) => Self::Integral(x, Some((a.clone(), b.clone()))),
            ("limit", Some(_), [a]) => {
                let side = match (tag.attributes().len(), tag.attribute("direction")) {
                    (0, None) => series::Side::Both,
                    (1, Some("left")) => series::Side::Left,
                    (1, Some("right")) => series::Side::Right,
                    _ => return Err("неизвестное направление предела".into()),
                };
                Self::Limit(x, a.clone(), side)
            }
            _ => return Err("неподдерживаемые параметры символьного оператора".into()),
        };
        Ok(Operand::Bind(op, Box::new(body)))
    }

    pub(super) fn variable(&self) -> &str {
        match self {
            Self::Derivative(x, ..) | Self::Integral(x, _) | Self::Limit(x, ..) => x,
        }
    }
    pub(super) fn collect_vars(&self, vars: &mut HashSet<String>) {
        match self {
            Self::Derivative(x, e, true) => {
                vars.insert(x.clone());
                e.collect_vars(vars);
            }
            Self::Derivative(_, e, false) | Self::Limit(_, e, _) => e.collect_vars(vars),
            Self::Integral(_, Some((a, b))) => {
                a.collect_vars(vars);
                b.collect_vars(vars);
            }
            _ => {}
        }
    }

    pub(super) fn apply(&self, body: &E, env: &HashMap<String, E>) -> Calc<E> {
        // Bound intermediate expressions before another operator can expand them.
        check_size(body, &mut 2048)?;
        let value = |arg: &E| substitute_bounded(arg, env)?.simplify();
        match self {
            Self::Derivative(x, n, _) => {
                let order = value(n)?
                    .exact()
                    .filter(|v| v.d == 1 && (1..=12).contains(&v.n))
                    .ok_or("порядок символьной производной должен быть целым от 1 до 12")?;
                let mut out = body.simplify()?;
                for _ in 0..order.n {
                    let mut nodes = 512;
                    check_size(&out, &mut nodes)?;
                    out = out.diff(x)?;
                }
                Ok(out)
            }
            Self::Limit(x, at, side) => series::limit(body, x, &value(at)?, *side),
            Self::Integral(x, bounds) => {
                let limits = bounds
                    .as_ref()
                    .map(|(a, b)| -> Calc<_> { Ok((value(a)?, value(b)?)) })
                    .transpose()?;
                if let Some((a, b)) = &limits {
                    check_interval(body, x, a, b)?;
                }
                let simplified = body.simplify()?;
                let f = match primitive(&simplified, x) {
                    Ok(v) => v,
                    Err(first) => {
                        let fractions = polynomial::partial(body, x).map_err(|_| first)?;
                        primitive(&fractions, x)?
                    }
                }
                .simplify()?;
                if let Some((a, b)) = limits {
                    let upper = f.substitute(x, &b).simplify()?;
                    let lower = f.substitute(x, &a).simplify()?;
                    E::sub(upper, lower).simplify()
                } else {
                    Ok(f)
                }
            }
        }
    }
}

fn check_size(e: &E, left: &mut usize) -> Calc<()> {
    *left = left
        .checked_sub(1)
        .ok_or("слишком сложное выражение для символьного оператора")?;
    match e {
        E::Add(v) | E::Mul(v) | E::Func(_, v) => {
            for a in v {
                check_size(a, left)?;
            }
        }
        E::Pow(a, b) => {
            check_size(a, left)?;
            check_size(b, left)?;
        }
        _ => {}
    }
    Ok(())
}

fn slope(u: &E, x: &str) -> Calc<E> {
    let c = polynomial::coefficients(u, x)?;
    if c.len() != 2 {
        return Err("для первообразной нужен линейный аргумент".into());
    }
    Ok(c[1].expr())
}

// Test the unsimplified integrand: even cancelled poles must not be
// integrated by blindly subtracting endpoint values.
fn check_interval(e: &E, x: &str, a: &E, b: &E) -> Calc<()> {
    let check = |u: &E, allow_zero: bool, positive: bool| -> Calc<()> {
        if !u.contains_var(x) {
            return Ok(());
        }
        if !positive && !allow_zero {
            let at = |e: &E| {
                e.exact()
                    .ok_or("для проверки полюсов нужны точные числовые границы")
            };
            return polynomial::check_poles(u, x, at(a)?, at(b)?);
        }
        slope(&u.simplify()?, x)?;
        let sign = |p: &E| -> Calc<i128> {
            Ok(u.substitute(x, p)
                .simplify()?
                .exact()
                .ok_or("для проверки области нужны точные числовые границы")?
                .n
                .signum())
        };
        let (lo, hi) = (sign(a)?, sign(b)?);
        if (positive && lo.min(hi) < 0) || lo * hi < 0 || (!allow_zero && lo * hi == 0) {
            return Err("интервал содержит особенность или выходит за область определения".into());
        }
        Ok(())
    };
    match e {
        E::Add(v) | E::Mul(v) => {
            for part in v {
                check_interval(part, x, a, b)?;
            }
        }
        E::Pow(base, exp) => {
            let p = exp
                .simplify()?
                .exact()
                .ok_or("проверка границ требует рациональной степени")?;
            if p.n < 0 || p.d != 1 {
                check(base, p.n > 0, p.d != 1)?;
            }
            check_interval(base, x, a, b)?;
        }
        E::Func(name, args) if e.contains_var(x) => {
            let [u] = args.as_slice() else {
                return Err("нужна функция одного аргумента".into());
            };
            match name.as_str() {
                "ln" => check(u, false, true)?,
                "sqrt" => check(u, true, true)?,
                "sin" | "cos" | "exp" | "sinh" | "cosh" | "abs" => {}
                _ => return Err(format!("нет проверки области интегрирования для {name}")),
            }
            check_interval(u, x, a, b)?;
        }
        _ => {}
    }
    Ok(())
}

fn fun(name: &str, u: &E) -> E {
    E::Func(name.into(), vec![u.clone()])
}

fn primitive(e: &E, x: &str) -> Calc<E> {
    let variable = E::var(x);
    if !e.contains_var(x) {
        return Ok(E::mul(e.clone(), variable));
    }
    if let Ok(c) = polynomial::coefficients(e, x) {
        let terms = c
            .iter()
            .enumerate()
            .filter(|(_, v)| v.n != 0)
            .map(|(i, q)| {
                let degree = E::Num((i + 1) as f64);
                E::mul(
                    E::div(q.expr(), degree.clone()),
                    E::pow(variable.clone(), degree),
                )
            })
            .collect();
        return Ok(E::Add(terms));
    }
    match e {
        E::Add(v) => Ok(E::Add(
            v.iter().map(|t| primitive(t, x)).collect::<Calc<_>>()?,
        )),
        E::Mul(v) => {
            let (mut constants, terms): (Vec<_>, Vec<_>) =
                v.iter().cloned().partition(|t| !t.contains_var(x));
            if terms.len() != 1 {
                return Err("нет правила интегрирования для произведения этих функций".into());
            }
            constants.push(primitive(&terms[0], x)?);
            Ok(E::Mul(constants))
        }
        E::Pow(u, p) => {
            let a = slope(u, x)?;
            let n = p
                .exact()
                .ok_or("для первообразной требуется рациональная степень")?;
            if n.n == -n.d {
                return Ok(E::div(fun("ln", &fun("abs", u)), a));
            }
            let inc = E::add(p.as_ref().clone(), E::Num(1.)).simplify()?;
            Ok(E::div(
                E::pow(u.as_ref().clone(), inc.clone()),
                E::mul(a, inc),
            ))
        }
        E::Func(name, args) if args.len() == 1 => {
            let u = &args[0];
            let a = slope(u, x)?;
            let f = match name.as_str() {
                "sin" => E::neg(fun("cos", u)),
                "cos" => fun("sin", u),
                "sinh" => fun("cosh", u),
                "cosh" => fun("sinh", u),
                "exp" => e.clone(),
                "ln" => E::sub(E::mul(u.clone(), e.clone()), u.clone()),
                "sqrt" => E::div(E::mul(E::Num(2.), E::mul(u.clone(), e.clone())), E::Num(3.)),
                "abs" => E::div(E::mul(u.clone(), e.clone()), E::Num(2.)),
                _ => return Err(format!("не поддерживается первообразная {name}")),
            };
            Ok(E::div(f, a))
        }
        _ => Err("нет правила для этой первообразной".into()),
    }
}
