use crate::parse::{elements, identifier, kind, named, Xml, ML};
use crate::value::{display_number, Calc};
use std::collections::{HashMap, HashSet};
use std::fmt;
mod calculus;
use calculus::Operand;
mod equations;
mod forms;
mod fraction;
mod laplace;
mod linear;
mod numeric;
mod polynomial;
mod series;
mod sign;
use sign::Sign;

#[derive(Clone, Debug, PartialEq)]
pub enum SymExpr {
    Num(f64),
    Exact(fraction::Fraction),
    Var(String),
    Add(Vec<SymExpr>),
    Mul(Vec<SymExpr>),
    Pow(Box<SymExpr>, Box<SymExpr>),
    Func(String, Vec<SymExpr>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SymResult {
    pub display: String,
    pub expr: Option<SymExpr>,
    /// Exact entries in display order. A one-element column is still a vector.
    pub column: Option<Vec<SymExpr>>,
    pub domain: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub struct SymbolicProgram {
    native: bool,
    operand: Operand,
    commands: Vec<SymbolicCommand>,
}

#[derive(Debug, PartialEq)]
enum SymbolicCommand {
    Simplify,
    Expand,
    Factor,
    Laplace(String, String, bool),
    Complex(bool),
    Assume(String, Sign),
    Partial(String),
    Solve(Vec<String>),
    Series(String, SymExpr, SymExpr),
    Collect(String),
    Coeffs(String),
    Substitute(HashMap<String, SymExpr>),
}

impl fmt::Display for SymResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display)?;
        if !self.domain.is_empty() {
            write!(f, "  [{}]", self.domain.join(", "))?;
        }
        Ok(())
    }
}

fn is_zero(v: f64) -> bool {
    v == 0.
}

fn is_one(v: f64) -> bool {
    v == 1.
}

impl SymExpr {
    pub fn num(v: f64) -> Calc<Self> {
        if !v.is_finite() {
            return Err("символьное выражение содержит неконечное число".into());
        }
        Ok(Self::Num(v))
    }

    pub fn var(name: impl Into<String>) -> Self {
        Self::Var(name.into())
    }

    pub fn add(a: Self, b: Self) -> Self {
        Self::Add(vec![a, b])
    }

    pub fn sub(a: Self, b: Self) -> Self {
        Self::Add(vec![a, Self::Mul(vec![Self::Num(-1.0), b])])
    }

    pub fn mul(a: Self, b: Self) -> Self {
        Self::Mul(vec![a, b])
    }

    pub fn div(a: Self, b: Self) -> Self {
        Self::Mul(vec![a, Self::Pow(Box::new(b), Box::new(Self::Num(-1.0)))])
    }

    pub fn pow(a: Self, b: Self) -> Self {
        Self::Pow(Box::new(a), Box::new(b))
    }

    pub fn neg(a: Self) -> Self {
        Self::Mul(vec![Self::Num(-1.0), a])
    }

    pub fn contains_var(&self, name: &str) -> bool {
        match self {
            Self::Exact(_) | Self::Num(_) => false,
            Self::Var(v) => v == name,
            Self::Add(items) | Self::Mul(items) | Self::Func(_, items) => {
                items.iter().any(|e| e.contains_var(name))
            }
            Self::Pow(a, b) => a.contains_var(name) || b.contains_var(name),
        }
    }

    pub fn has_any_var(&self) -> bool {
        match self {
            Self::Exact(_) | Self::Num(_) => false,
            Self::Var(_) => true,
            Self::Add(items) | Self::Mul(items) | Self::Func(_, items) => {
                items.iter().any(Self::has_any_var)
            }
            Self::Pow(a, b) => a.has_any_var() || b.has_any_var(),
        }
    }

    pub fn collect_vars(&self, out: &mut HashSet<String>) {
        match self {
            Self::Exact(_) | Self::Num(_) => {}
            Self::Var(v) => {
                out.insert(v.clone());
            }
            Self::Add(items) | Self::Mul(items) | Self::Func(_, items) => {
                for item in items {
                    item.collect_vars(out);
                }
            }
            Self::Pow(a, b) => {
                a.collect_vars(out);
                b.collect_vars(out);
            }
        }
    }

    pub fn collect_domain(&self) -> Vec<String> {
        let mut notes = Vec::new();
        self.gather_domain(&mut notes);
        let mut notes: Vec<_> = notes
            .into_iter()
            .map(|(expr, sign)| sign.condition(expr))
            .collect();
        notes.sort();
        notes.dedup();
        notes
    }

    fn gather_domain<'a>(&'a self, out: &mut Vec<(&'a Self, Sign)>) {
        match self {
            Self::Exact(_) | Self::Num(_) | Self::Var(_) => {}
            Self::Add(items) | Self::Mul(items) => {
                for item in items {
                    item.gather_domain(out);
                }
            }
            Self::Pow(base, exp) => {
                base.gather_domain(out);
                exp.gather_domain(out);
                if let Some(e) = exp.simplify().ok().and_then(|v| v.number()) {
                    if e < 0. && e.fract() != 0. && base.has_any_var() {
                        out.push((base, Sign::POSITIVE));
                    } else if e < 0.0 && base.has_any_var() {
                        out.push((base, Sign::NONZERO));
                    } else if e.fract() != 0.0
                        && e > 0.0
                        && base.has_any_var()
                        && !sign::nonnegative(base)
                    {
                        out.push((base, Sign::NONNEGATIVE));
                    }
                }
            }
            Self::Func(name, args) => {
                for arg in args {
                    arg.gather_domain(out);
                }
                if let [arg] = args.as_slice() {
                    if arg.has_any_var() {
                        match name.as_str() {
                            "ln" | "log" => match arg {
                                Self::Func(f, inner) if f == "abs" && inner.len() == 1 => {
                                    out.push((&inner[0], Sign::NONZERO))
                                }
                                _ => out.push((arg, Sign::POSITIVE)),
                            },
                            "sqrt" if !sign::nonnegative(arg) => out.push((arg, Sign::NONNEGATIVE)),
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    pub fn substitute(&self, var: &str, replacement: &Self) -> Self {
        match self {
            Self::Num(_) | Self::Exact(_) => self.clone(),
            Self::Var(v) if v == var => replacement.clone(),
            Self::Var(v) => Self::Var(v.clone()),
            Self::Add(items) => Self::Add(
                items
                    .iter()
                    .map(|e| e.substitute(var, replacement))
                    .collect(),
            ),
            Self::Mul(items) => Self::Mul(
                items
                    .iter()
                    .map(|e| e.substitute(var, replacement))
                    .collect(),
            ),
            Self::Pow(a, b) => Self::Pow(
                Box::new(a.substitute(var, replacement)),
                Box::new(b.substitute(var, replacement)),
            ),
            Self::Func(name, args) => Self::Func(
                name.clone(),
                args.iter()
                    .map(|e| e.substitute(var, replacement))
                    .collect(),
            ),
        }
    }

    pub fn substitute_map(&self, env: &HashMap<String, Self>) -> Self {
        if env.is_empty() {
            return self.clone();
        }
        match self {
            Self::Num(_) | Self::Exact(_) => self.clone(),
            Self::Var(v) => env.get(v).cloned().unwrap_or_else(|| Self::Var(v.clone())),
            Self::Add(items) => Self::Add(items.iter().map(|e| e.substitute_map(env)).collect()),
            Self::Mul(items) => Self::Mul(items.iter().map(|e| e.substitute_map(env)).collect()),
            Self::Pow(a, b) => Self::Pow(
                Box::new(a.substitute_map(env)),
                Box::new(b.substitute_map(env)),
            ),
            Self::Func(name, args) => Self::Func(
                name.clone(),
                args.iter().map(|e| e.substitute_map(env)).collect(),
            ),
        }
    }

    pub fn simplify(&self) -> Calc<Self> {
        self.simplify_depth(0)
    }

    fn simplify_depth(&self, depth: usize) -> Calc<Self> {
        if depth > 64 {
            return Err("слишком большая глубина символьного упрощения".into());
        }
        match self {
            Self::Exact(_) => Ok(self.clone()),
            Self::Num(n) => Self::num(*n),
            Self::Var(v) => Ok(Self::Var(v.clone())),
            Self::Func(name, args) => {
                let mut s_args = Vec::with_capacity(args.len());
                for a in args {
                    s_args.push(a.simplify_depth(depth + 1)?);
                }
                match (name.as_str(), s_args.as_slice()) {
                    ("simplify", [e]) => e.simplify_depth(depth + 1),
                    ("expand", [e]) => e.expand(),
                    ("sdiff", [e, Self::Var(v)]) => e.diff(v),
                    ("subst", [e, Self::Var(v), val]) => {
                        e.substitute(v, val).simplify_depth(depth + 1)
                    }
                    ("sqrt", [value]) if value.exact().is_some() => {
                        let v = value.exact().unwrap();
                        if v.n < 0 {
                            return Err("корень в действительной области требует неотрицательного аргумента".into());
                        }
                        let n = v.n.isqrt();
                        let d = v.d.isqrt();
                        if n * n == v.n && d * d == v.d {
                            Ok(fraction::Fraction { n, d }.expr())
                        } else {
                            Ok(Self::Func(name.clone(), s_args))
                        }
                    }
                    ("sqrt", [Self::Num(n)]) if *n < 0. => Err(
                        "корень в действительной области требует неотрицательного аргумента".into(),
                    ),
                    ("sqrt", [Self::Num(n)]) if *n >= 0.0 => {
                        let r = n.sqrt();
                        if r.fract() == 0. && r * r == *n {
                            Self::num(r.round())
                        } else {
                            Ok(Self::Func("sqrt".into(), s_args))
                        }
                    }
                    ("sqrt", [Self::Pow(base, exp)])
                        if exp
                            .exact()
                            .is_some_and(|q| q.d == 1 && q.n > 0 && q.n % 2 == 0) =>
                    {
                        let half = fraction::Fraction {
                            n: exp.exact().unwrap().n / 2,
                            d: 1,
                        }
                        .expr();
                        let inner = Self::pow((**base).clone(), half).simplify_depth(depth + 1)?;
                        if sign::nonnegative(&inner) {
                            Ok(inner)
                        } else {
                            Ok(Self::Func("abs".into(), vec![inner]))
                        }
                    }
                    ("sin", [Self::Num(n)]) if is_zero(*n) => Self::num(0.0),
                    ("cos", [Self::Num(n)]) if is_zero(*n) => Self::num(1.0),
                    ("tan", [Self::Num(n)]) if is_zero(*n) => Self::num(0.0),
                    ("exp", [Self::Num(n)]) if is_zero(*n) => Self::num(1.0),
                    ("ln", [Self::Num(n)]) if is_one(*n) => Self::num(0.0),
                    ("ln" | "log", [a]) if a.number().is_some_and(|n| n <= 0.) => Err(format!(
                        "{name} определён только для положительных аргументов"
                    )),
                    ("abs", [Self::Exact(v)]) => {
                        Ok(fraction::Fraction { n: v.n.abs(), ..*v }.expr())
                    }
                    ("abs", [Self::Num(n)]) => Self::num(n.abs()),
                    _ => Ok(Self::Func(name.clone(), s_args)),
                }
            }
            Self::Pow(base, exp) => {
                let b = base.simplify_depth(depth + 1)?;
                let e = exp.simplify_depth(depth + 1)?;
                if let (Some(value), Some(power)) = (b.number(), e.number()) {
                    if value == 0. && power < 0. {
                        return Err("деление на ноль".into());
                    }
                    if value < 0. && e.exact().map_or(power.fract() != 0., |r| r.d != 1) {
                        return Err("дробная степень в действительной области требует неотрицательного основания".into());
                    }
                }
                // Half powers of even powers use the same real branch as sqrt.
                let half = matches!(
                    e,
                    Self::Num(0.5) | Self::Exact(fraction::Fraction { n: 1, d: 2 })
                );
                if half
                    && matches!(&b, Self::Pow(_, inner) if inner.exact().is_some_and(|q| q.d==1 && q.n>0 && q.n%2==0))
                {
                    return Self::Func("sqrt".into(), vec![b]).simplify_depth(depth + 1);
                }
                if let (Some(base), Self::Num(n)) = (b.exact(), &e) {
                    if n.fract() == 0. {
                        return base.pow(
                            i32::try_from(*n as i128)
                                .map_err(|_| "слишком большой показатель степени")?,
                        );
                    }
                }
                match (&b, &e) {
                    (Self::Num(bv), Self::Num(ev)) => {
                        let val = bv.powf(*ev);
                        if val.is_finite() && (ev.fract() == 0.0 || val.fract() == 0.) {
                            return Self::num(val);
                        }
                        Ok(Self::Pow(Box::new(b), Box::new(e)))
                    }
                    (_, Self::Num(ev)) if is_zero(*ev) => Self::num(1.0),
                    (_, Self::Num(ev)) if is_one(*ev) => Ok(b),
                    (Self::Num(bv), _) if is_one(*bv) => Self::num(1.0),
                    (Self::Pow(inner_b, inner_e), Self::Num(ev)) => {
                        if let Self::Num(ie) = inner_e.as_ref() {
                            if ie.fract() == 0.0 && ev.fract() == 0.0 {
                                return Self::Pow(inner_b.clone(), Box::new(Self::Num(ie * ev)))
                                    .simplify_depth(depth + 1);
                            }
                        }
                        Ok(Self::Pow(Box::new(b), Box::new(e)))
                    }
                    _ => Ok(Self::Pow(Box::new(b), Box::new(e))),
                }
            }
            Self::Mul(items) => {
                let mut coeff = Self::Num(1.);
                let mut factors: Vec<(Self, Self)> = Vec::new();
                for item in items {
                    let s = item.simplify_depth(depth + 1)?;
                    let flat = match s {
                        Self::Mul(sub) => sub,
                        other => vec![other],
                    };
                    for f in flat {
                        match f {
                            Self::Num(_) | Self::Exact(_) => {
                                // Validate every factor even after a zero coefficient.
                                coeff = coeff.combine(&f, true)?;
                            }
                            Self::Pow(base, exp) => {
                                if let Some((_, existing_exp)) =
                                    factors.iter_mut().find(|(b, _)| b == base.as_ref())
                                {
                                    *existing_exp = Self::add(existing_exp.clone(), (*exp).clone())
                                        .simplify_depth(depth + 1)?;
                                } else {
                                    factors.push((*base, *exp));
                                }
                            }
                            other => {
                                if let Some((_, existing_exp)) =
                                    factors.iter_mut().find(|(b, _)| *b == other)
                                {
                                    *existing_exp = Self::add(existing_exp.clone(), Self::Num(1.0))
                                        .simplify_depth(depth + 1)?;
                                } else {
                                    factors.push((other, Self::Num(1.0)));
                                }
                            }
                        }
                    }
                }
                if coeff == Self::Num(0.) {
                    return Ok(coeff);
                }
                let mut out = Vec::new();
                if coeff != Self::Num(1.) {
                    out.push(coeff);
                }
                factors.sort_by(|a, b| a.0.sort_key().cmp(&b.0.sort_key()));
                for (base, exp) in factors {
                    match exp {
                        Self::Num(n) if is_zero(n) => {}
                        Self::Num(n) if is_one(n) => out.push(base),
                        other => out.push(Self::Pow(Box::new(base), Box::new(other))),
                    }
                }
                match out.len() {
                    0 => Self::num(1.0),
                    1 => Ok(out.into_iter().next().unwrap()),
                    _ => Ok(Self::Mul(out)),
                }
            }
            Self::Add(items) => {
                let mut constant = Self::Num(0.);
                let mut terms: Vec<(Self, Self)> = Vec::new();
                for item in items {
                    let s = item.simplify_depth(depth + 1)?;
                    let flat = match s {
                        Self::Add(sub) => sub,
                        other => vec![other],
                    };
                    for t in flat {
                        if t.number().is_some() {
                            constant = constant.combine(&t, false)?;
                        } else {
                            let (c, base) = split_coeff(t);
                            if let Some((existing_c, _)) =
                                terms.iter_mut().find(|(_, b)| *b == base)
                            {
                                *existing_c = existing_c.combine(&c, false)?;
                            } else {
                                terms.push((c, base));
                            }
                        }
                    }
                }
                terms.retain(|(c, _)| *c != Self::Num(0.));
                terms.sort_by(|a, b| a.1.sort_key().cmp(&b.1.sort_key()));
                let mut out = Vec::new();
                for (c, base) in terms {
                    if c == Self::Num(1.) {
                        out.push(base);
                    } else {
                        out.push(Self::mul(c, base).simplify_depth(depth + 1)?);
                    }
                }
                if constant != Self::Num(0.) {
                    out.push(constant);
                }
                match out.len() {
                    0 => Self::num(0.0),
                    1 => Ok(out.into_iter().next().unwrap()),
                    _ => Ok(Self::Add(out)),
                }
            }
        }
    }

    pub fn expand(&self) -> Calc<Self> {
        self.expand_depth(0)?.simplify()
    }

    fn expand_depth(&self, depth: usize) -> Calc<Self> {
        if depth > 32 {
            return Err("слишком большая глубина раскрытия скобок".into());
        }
        match self {
            Self::Exact(_) | Self::Num(_) | Self::Var(_) => Ok(self.clone()),
            Self::Func(name, args) => Ok(Self::Func(
                name.clone(),
                args.iter()
                    .map(|a| a.expand_depth(depth + 1))
                    .collect::<Calc<_>>()?,
            )),
            Self::Add(items) => Ok(Self::Add(
                items
                    .iter()
                    .map(|a| a.expand_depth(depth + 1))
                    .collect::<Calc<_>>()?,
            )),
            Self::Pow(base, exp) => {
                let b = base.expand_depth(depth + 1)?.simplify()?;
                let e = exp.expand_depth(depth + 1)?.simplify()?;
                if let Self::Num(n) = e {
                    if n.fract() == 0.0 && (0.0..=12.0).contains(&n) {
                        let k = n as usize;
                        if k == 0 {
                            return Self::num(1.0);
                        }
                        let mut acc = b.clone();
                        for _ in 1..k {
                            acc = multiply_expanded(acc, b.clone())?.simplify()?;
                        }
                        return Ok(acc);
                    }
                }
                Ok(Self::Pow(Box::new(b), Box::new(e)))
            }
            Self::Mul(items) => {
                let mut acc = Self::Num(1.0);
                for item in items {
                    let part = item.expand_depth(depth + 1)?;
                    acc = multiply_expanded(acc, part)?;
                }
                Ok(acc)
            }
        }
    }

    pub fn diff(&self, var: &str) -> Calc<Self> {
        let raw = self.diff_raw(var, 0)?;
        raw.simplify()
    }

    fn diff_raw(&self, var: &str, depth: usize) -> Calc<Self> {
        if depth > 64 {
            return Err("слишком большая глубина дифференцирования".into());
        }
        match self {
            Self::Exact(_) | Self::Num(_) => Self::num(0.0),
            Self::Var(v) => Self::num(if v == var { 1.0 } else { 0.0 }),
            Self::Add(items) => Ok(Self::Add(
                items
                    .iter()
                    .map(|e| e.diff_raw(var, depth + 1))
                    .collect::<Calc<_>>()?,
            )),
            Self::Mul(items) => {
                let mut terms = Vec::with_capacity(items.len());
                for i in 0..items.len() {
                    let mut prod = Vec::with_capacity(items.len());
                    for (j, item) in items.iter().enumerate() {
                        if i == j {
                            prod.push(item.diff_raw(var, depth + 1)?);
                        } else {
                            prod.push(item.clone());
                        }
                    }
                    terms.push(Self::Mul(prod));
                }
                Ok(Self::Add(terms))
            }
            Self::Pow(base, exp) => {
                let b_has = base.contains_var(var);
                let e_has = exp.contains_var(var);
                match (b_has, e_has) {
                    (false, false) => Self::num(0.0),
                    (true, false) => {
                        let du = base.diff_raw(var, depth + 1)?;
                        let new_exp = Self::sub((**exp).clone(), Self::Num(1.0));
                        Ok(Self::Mul(vec![
                            (**exp).clone(),
                            Self::Pow(base.clone(), Box::new(new_exp)),
                            du,
                        ]))
                    }
                    (false, true) => {
                        let dv = exp.diff_raw(var, depth + 1)?;
                        Ok(Self::Mul(vec![
                            Self::Pow(base.clone(), exp.clone()),
                            Self::Func("ln".into(), vec![(**base).clone()]),
                            dv,
                        ]))
                    }
                    (true, true) => {
                        let du = base.diff_raw(var, depth + 1)?;
                        let dv = exp.diff_raw(var, depth + 1)?;
                        let term1 = Self::mul(dv, Self::Func("ln".into(), vec![(**base).clone()]));
                        let term2 = Self::div(Self::mul((**exp).clone(), du), (**base).clone());
                        Ok(Self::mul(
                            Self::Pow(base.clone(), exp.clone()),
                            Self::add(term1, term2),
                        ))
                    }
                }
            }
            Self::Func(name, args) => {
                let [u] = args.as_slice() else {
                    return Err(format!("символьная производная {name} не поддерживается"));
                };
                if !u.contains_var(var) {
                    return Self::num(0.0);
                }
                let du = u.diff_raw(var, depth + 1)?;
                let outer = match name.as_str() {
                    "sin" => Self::Func("cos".into(), vec![u.clone()]),
                    "cos" => Self::neg(Self::Func("sin".into(), vec![u.clone()])),
                    "tan" => Self::pow(Self::Func("cos".into(), vec![u.clone()]), Self::Num(-2.0)),
                    "exp" => Self::Func("exp".into(), vec![u.clone()]),
                    "ln" => Self::pow(u.clone(), Self::Num(-1.0)),
                    "sqrt" => Self::div(
                        Self::Num(1.0),
                        Self::mul(Self::Num(2.0), Self::Func("sqrt".into(), vec![u.clone()])),
                    ),
                    "sinh" => Self::Func("cosh".into(), vec![u.clone()]),
                    "cosh" => Self::Func("sinh".into(), vec![u.clone()]),
                    "tanh" => {
                        Self::pow(Self::Func("cosh".into(), vec![u.clone()]), Self::Num(-2.0))
                    }
                    "atan" => Self::div(
                        Self::Num(1.0),
                        Self::add(Self::Num(1.0), Self::pow(u.clone(), Self::Num(2.0))),
                    ),
                    _ => return Err(format!("символьная производная {name} не поддерживается")),
                };
                Ok(Self::mul(outer, du))
            }
        }
    }

    pub fn solve(&self, var: &str) -> Calc<Vec<Self>> {
        let expanded = self.expand()?;
        let terms = match expanded {
            Self::Add(items) => items,
            other => vec![other],
        };
        let mut c0 = Vec::new();
        let mut c1 = Vec::new();
        let mut c2 = Vec::new();
        for term in terms {
            match extract_poly_degree(&term, var) {
                Some((0, coeff)) => c0.push(coeff),
                Some((1, coeff)) => c1.push(coeff),
                Some((2, coeff)) => c2.push(coeff),
                _ => {
                    return Err(format!(
                        "символьное решение по {var} поддерживает линейные и квадратные уравнения"
                    ))
                }
            }
        }
        let sum_or_zero = |list: Vec<Self>| -> Calc<Self> {
            if list.is_empty() {
                Self::num(0.0)
            } else {
                Self::Add(list).simplify()
            }
        };
        let a = sum_or_zero(c2)?;
        let b = sum_or_zero(c1)?;
        let c = sum_or_zero(c0)?;

        let a_zero = matches!(a, Self::Num(n) if is_zero(n));
        let b_zero = matches!(b, Self::Num(n) if is_zero(n));
        if a_zero {
            if b_zero {
                return Err(format!("уравнение не зависит от {var}"));
            }
            let root = Self::div(Self::neg(c), b).simplify()?;
            return Ok(vec![root]);
        }
        let disc = Self::sub(
            Self::pow(b.clone(), Self::Num(2.0)),
            Self::Mul(vec![Self::Num(4.0), a.clone(), c]),
        )
        .simplify()?;
        let two_a = Self::mul(Self::Num(2.0), a).simplify()?;
        if matches!(disc, Self::Num(n) if is_zero(n)) {
            let r = Self::div(Self::neg(b), two_a).simplify()?;
            return Ok(vec![r]);
        }
        let sqrt_d = Self::Func("sqrt".into(), vec![disc]).simplify()?;
        let r1 = Self::div(
            Self::sub(Self::neg(b.clone()), sqrt_d.clone()),
            two_a.clone(),
        )
        .simplify()?;
        let r2 = Self::div(Self::add(Self::neg(b), sqrt_d), two_a).simplify()?;
        Ok(vec![r1, r2])
    }

    fn sort_key(&self) -> (u8, String) {
        match self {
            Self::Var(v) => (0, v.clone()),
            Self::Pow(b, e) => (1, format!("{b}^{e}")),
            Self::Func(n, _) => (2, format!("{n}({self})")),
            Self::Mul(_) => (3, self.to_string()),
            Self::Add(_) => (4, self.to_string()),
            Self::Exact(_) | Self::Num(_) => (5, self.to_string()),
        }
    }

    fn precedence(&self) -> u8 {
        match self {
            Self::Add(_) => 1,
            Self::Mul(_) => 2,
            Self::Pow(_, _) => 3,
            Self::Num(n) if *n < 0.0 => 2,
            Self::Exact(v) if v.n < 0 || v.d != 1 => 2,
            Self::Exact(_) | Self::Num(_) | Self::Var(_) | Self::Func(_, _) => 4,
        }
    }
}

fn split_coeff(expr: SymExpr) -> (SymExpr, SymExpr) {
    match expr {
        SymExpr::Mul(mut items) if items.first().is_some_and(|v| v.number().is_some()) => {
            let coefficient = items.remove(0);
            let rest = match items.len() {
                0 => SymExpr::Num(1.0),
                1 => items.remove(0),
                _ => SymExpr::Mul(items),
            };
            (coefficient, rest)
        }
        other => (SymExpr::Num(1.), other),
    }
}

fn multiply_expanded(a: SymExpr, b: SymExpr) -> Calc<SymExpr> {
    let left = match a {
        SymExpr::Add(items) => items,
        other => vec![other],
    };
    let right = match b {
        SymExpr::Add(items) => items,
        other => vec![other],
    };
    if left.len().saturating_mul(right.len()) > 256 {
        return Err("раскрытие скобок даёт слишком много слагаемых".into());
    }
    let mut out = Vec::with_capacity(left.len() * right.len());
    for l in &left {
        for r in &right {
            out.push(SymExpr::mul(l.clone(), r.clone()));
        }
    }
    Ok(if out.len() == 1 {
        out.into_iter().next().unwrap()
    } else {
        SymExpr::Add(out)
    })
}

fn extract_poly_degree(term: &SymExpr, var: &str) -> Option<(usize, SymExpr)> {
    if !term.contains_var(var) {
        return Some((0, term.clone()));
    }
    match term {
        SymExpr::Var(v) if v == var => Some((1, SymExpr::Num(1.0))),
        SymExpr::Pow(b, e) if matches!(b.as_ref(), SymExpr::Var(v) if v == var) => {
            if let SymExpr::Num(n) = e.as_ref() {
                if n.fract() == 0.0 && (*n == 0.0 || *n == 1.0 || *n == 2.0) {
                    return Some((*n as usize, SymExpr::Num(1.0)));
                }
            }
            None
        }
        SymExpr::Mul(factors) => {
            let mut deg = 0usize;
            let mut coeff_factors = Vec::new();
            for f in factors {
                if !f.contains_var(var) {
                    coeff_factors.push(f.clone());
                } else if matches!(f, SymExpr::Var(v) if v == var) {
                    deg += 1;
                } else if let SymExpr::Pow(b, e) = f {
                    if matches!(b.as_ref(), SymExpr::Var(v) if v == var) {
                        if let SymExpr::Num(n) = e.as_ref() {
                            if n.fract() == 0.0 && (0.0..=2.0).contains(n) {
                                deg += *n as usize;
                                continue;
                            }
                        }
                    }
                    return None;
                } else {
                    return None;
                }
            }
            if deg > 2 {
                return None;
            }
            let coeff = match coeff_factors.len() {
                0 => SymExpr::Num(1.0),
                1 => coeff_factors.into_iter().next().unwrap(),
                _ => SymExpr::Mul(coeff_factors),
            };
            Some((deg, coeff))
        }
        _ => None,
    }
}

impl fmt::Display for SymExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exact(v) if v.d == 1 => write!(f, "{}", v.n),
            Self::Exact(v) => write!(f, "{}/{}", v.n, v.d),
            Self::Num(n) if n.fract() == 0. && self.exact().is_some() => {
                write!(f, "{}", *n as i128)
            }
            Self::Num(n) => write!(f, "{}", display_number(*n)),
            Self::Var(v) => write!(f, "{v}"),
            Self::Add(items) => {
                for (i, item) in items.iter().enumerate() {
                    let (neg, body) = match item {
                        Self::Num(n) if *n < 0.0 => (true, Self::Num(-*n)),
                        Self::Exact(v) if v.n < 0 => {
                            (true, Self::Exact(fraction::Fraction { n: -v.n, ..*v }))
                        }
                        Self::Mul(items) if matches!(items.first(),Some(Self::Exact(v)) if v.n<0) =>
                        {
                            let mut copy = items.clone();
                            if let Self::Exact(v) = &mut copy[0] {
                                v.n = -v.n;
                            }
                            (true, Self::Mul(copy))
                        }
                        Self::Mul(factors) if matches!(factors.first(), Some(Self::Num(n)) if *n < 0.0) =>
                        {
                            let mut copy = factors.clone();
                            if let Self::Num(n) = &mut copy[0] {
                                *n = -*n;
                                if is_one(*n) && copy.len() > 1 {
                                    copy.remove(0);
                                }
                            }
                            let rest = if copy.len() == 1 {
                                copy.into_iter().next().unwrap()
                            } else {
                                Self::Mul(copy)
                            };
                            (true, rest)
                        }
                        other => (false, other.clone()),
                    };
                    if i == 0 {
                        if neg {
                            write!(f, "−{body}")?;
                        } else {
                            write!(f, "{body}")?;
                        }
                    } else if neg {
                        write!(f, " − {body}")?;
                    } else {
                        write!(f, " + {body}")?;
                    }
                }
                Ok(())
            }
            Self::Mul(items) => {
                let mut num = Vec::new();
                let mut den = Vec::new();
                let mut sign = false;
                for item in items {
                    match item {
                        Self::Num(-1.) => sign = !sign,
                        Self::Exact(v) => {
                            sign ^= v.n < 0;
                            if v.n.abs() != 1 {
                                num.push(Self::Exact(fraction::Fraction { n: v.n.abs(), d: 1 }));
                            }
                            if v.d != 1 {
                                den.push(Self::Exact(fraction::Fraction { n: v.d, d: 1 }));
                            }
                        }
                        Self::Num(n) if *n < 0.0 => {
                            sign = !sign;
                            num.push(Self::Num(-*n));
                        }
                        Self::Pow(b, e) if matches!(e.as_ref(), Self::Num(n) if *n < 0.0) => {
                            if let Self::Num(n) = e.as_ref() {
                                let pos = -*n;
                                if is_one(pos) {
                                    den.push((**b).clone());
                                } else {
                                    den.push(Self::Pow(b.clone(), Box::new(Self::Num(pos))));
                                }
                            }
                        }
                        other => num.push(other.clone()),
                    }
                }
                if sign {
                    write!(f, "−")?;
                }
                if num.is_empty() {
                    write!(f, "1")?;
                } else {
                    for (i, factor) in num.iter().enumerate() {
                        if i > 0 {
                            write!(f, "·")?;
                        }
                        if factor.precedence() < 2 {
                            write!(f, "({factor})")?;
                        } else {
                            write!(f, "{factor}")?;
                        }
                    }
                }
                if !den.is_empty() {
                    write!(f, " / ")?;
                    if den.len() == 1 {
                        let d = &den[0];
                        if d.precedence() <= 2 {
                            write!(f, "({d})")?;
                        } else {
                            write!(f, "{d}")?;
                        }
                    } else {
                        write!(f, "(")?;
                        for (i, d) in den.iter().enumerate() {
                            if i > 0 {
                                write!(f, "·")?;
                            }
                            if d.precedence() < 2 {
                                write!(f, "({d})")?;
                            } else {
                                write!(f, "{d}")?;
                            }
                        }
                        write!(f, ")")?;
                    }
                }
                Ok(())
            }
            Self::Pow(base, exp) => {
                if base.precedence() < 3 {
                    write!(f, "({base})")?;
                } else {
                    write!(f, "{base}")?;
                }
                write!(f, "^")?;
                if exp.precedence() < 3 {
                    write!(f, "({exp})")
                } else {
                    write!(f, "{exp}")
                }
            }
            Self::Func(name, args) => {
                write!(f, "{name}(")?;
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{a}")?;
                }
                write!(f, ")")
            }
        }
    }
}

impl SymbolicProgram {
    pub fn from_xml(node: Xml<'_, '_>) -> Calc<Self> {
        // A worksheet can serialize a chain as several commands on one
        // arrow or as one arrow directly inside another. Preserve inner-first
        // order and ignore cached answers at every level.
        let mut arrows = Vec::new();
        let mut operand = node;
        while named(operand, ML, "symEval") {
            if arrows.len() >= 16 {
                return Err("слишком много вложенных символьных стрелок".into());
            }
            arrows.push(operand);
            operand = elements(operand)
                .next()
                .ok_or("пустое символьное выражение")?;
        }
        let native = crate::parse::mathcad_source(node);
        let mut commands = Vec::new();
        let mut command_count = 0;
        for arrow in arrows.into_iter().rev() {
            let outer = commands.len();
            for child in elements(arrow).skip(1) {
                if named(child, ML, "symResult") {
                    continue;
                }
                if !named(child, ML, "command") {
                    return Err(format!(
                        "неподдерживаемое поле символьного вычисления <{}>",
                        kind(child)
                    ));
                }
                command_count += 1;
                if command_count > 16 {
                    return Err("слишком много символьных команд".into());
                }
                commands.push(SymbolicCommand::from_xml(child)?);
            }
            // An assumption on a second arrow applies to the evaluated
            // result. It cannot retroactively filter the inner solve.
            if native && outer > 0 {
                if let SymbolicCommand::Solve(names) = &commands[outer - 1] {
                    if commands[outer..]
                        .iter()
                        .all(|c| matches!(c,SymbolicCommand::Assume(x,_) if names.contains(x)))
                    {
                        commands.truncate(outer);
                    }
                }
            }
        }
        if commands
            .iter()
            .any(|c| matches!(c, SymbolicCommand::Assume(..)))
        {
            if commands.iter().any(|c| {
                !matches!(
                    c,
                    SymbolicCommand::Assume(..)
                        | SymbolicCommand::Simplify
                        | SymbolicCommand::Expand
                        | SymbolicCommand::Substitute(_)
                        | SymbolicCommand::Solve(_)
                )
            }) {
                return Err("assume поддерживается с simplify, expand, substitute и solve".into());
            }
            if let Some(i) = commands
                .iter()
                .position(|c| matches!(c, SymbolicCommand::Solve(_)))
            {
                let SymbolicCommand::Solve(vars) = &commands[i] else {
                    unreachable!()
                };
                if vars.len() != 1
                    || commands
                        .iter()
                        .any(|c| matches!(c,SymbolicCommand::Assume(name,_) if name!=&vars[0]))
                    || !commands[i + 1..]
                        .iter()
                        .all(|c| matches!(c, SymbolicCommand::Assume(..)))
                {
                    return Err(
                        "solve: допустимы только условия знака для одной неизвестной".into(),
                    );
                }
                let solve = commands.remove(i);
                commands.push(solve);
            }
        }
        let operand = if named(operand, ML, "matrix")
            && matches!(commands.split_last(), Some((SymbolicCommand::Solve(_), prefix)) if prefix.iter().all(|c|matches!(c,SymbolicCommand::Simplify|SymbolicCommand::Expand|SymbolicCommand::Substitute(_))))
        {
            let rows = elements(operand).collect::<Vec<_>>();
            if operand.attribute("cols") != Some("1")
                || operand
                    .attribute("rows")
                    .and_then(|v| v.parse::<usize>().ok())
                    != Some(rows.len())
                || !(1..=32).contains(&rows.len())
            {
                return Err("solve: требуется столбец из 1–32 уравнений".into());
            }
            let equations = rows
                .into_iter()
                .map(|row| {
                    if !named(row, ML, "apply")
                        || !elements(row)
                            .next()
                            .is_some_and(|op| named(op, ML, "equal"))
                        || elements(row).count() != 3
                    {
                        return Err("solve: в каждой строке требуется равенство".into());
                    }
                    from_ml_node(row, 0)
                })
                .collect::<Calc<Vec<_>>>()?;
            Operand::Plain(SymExpr::Func("\0system".into(), equations))
        } else {
            parse_operand(operand, 0)?
        };
        Ok(Self {
            operand,
            commands,
            native,
        })
    }

    pub(crate) fn system_row(&self) -> bool {
        self.native
            && matches!(self.commands.last(),Some(SymbolicCommand::Solve(names)) if names.len()>1)
    }

    fn native_argument(&self, command: &SymbolicCommand) -> bool {
        self.native
            && matches!(
                command,
                SymbolicCommand::Solve(_)
                    | SymbolicCommand::Coeffs(_)
                    | SymbolicCommand::Partial(_)
                    | SymbolicCommand::Series(..)
                    | SymbolicCommand::Assume(..)
                    | SymbolicCommand::Collect(_)
            )
    }

    pub fn collect_vars(&self, vars: &mut HashSet<String>) {
        let mut free = HashSet::new();
        self.operand.collect_vars(&mut free);
        for command in &self.commands {
            if self.native_argument(command) {
                match command {
                    SymbolicCommand::Solve(names) => free.extend(names.iter().cloned()),
                    SymbolicCommand::Coeffs(x)
                    | SymbolicCommand::Partial(x)
                    | SymbolicCommand::Series(x, ..)
                    | SymbolicCommand::Assume(x, _)
                    | SymbolicCommand::Collect(x) => {
                        free.insert(x.clone());
                    }
                    _ => {}
                }
                continue;
            }
            if let SymbolicCommand::Series(x, _, _)
            | SymbolicCommand::Partial(x)
            | SymbolicCommand::Collect(x)
            | SymbolicCommand::Coeffs(x)
            | SymbolicCommand::Assume(x, _)
            | SymbolicCommand::Laplace(x, _, _) = command
            {
                free.remove(x);
            } else if let SymbolicCommand::Solve(names) = command {
                for name in names {
                    free.remove(name);
                }
            }
        }
        vars.extend(free);
        for command in &self.commands {
            if let SymbolicCommand::Series(_, at, n) = command {
                at.collect_vars(vars);
                n.collect_vars(vars);
            }
            if let SymbolicCommand::Substitute(replacements) = command {
                for value in replacements.values() {
                    value.collect_vars(vars);
                }
            }
        }
    }

    pub fn evaluate(&self, env: &HashMap<String, SymExpr>) -> Calc<SymResult> {
        if let Operand::Plain(expr) = &self.operand {
            if self.commands.is_empty() {
                return eval_symbolic(expr, env);
            }
        }
        // The native worksheet mathcad15-symbolic.xmcd (region 7)
        // resolves existing worksheet values before substitute runs.
        let mut bindings = env.clone();
        for cmd in &self.commands {
            if self.native_argument(cmd) {
                match cmd {
                    SymbolicCommand::Solve(names)
                        if names.iter().any(|name| env.contains_key(name)) =>
                    {
                        return Err("solve: неизвестной уже присвоено значение на листе".into())
                    }
                    SymbolicCommand::Series(x, ..)
                    | SymbolicCommand::Partial(x)
                    | SymbolicCommand::Assume(x, _)
                        if env.contains_key(x) =>
                    {
                        return Err(format!("нет независимой переменной: {x} уже определена"))
                    }
                    _ => {}
                }
                continue;
            }
            if let SymbolicCommand::Series(x, _, _)
            | SymbolicCommand::Partial(x)
            | SymbolicCommand::Collect(x)
            | SymbolicCommand::Coeffs(x)
            | SymbolicCommand::Assume(x, _)
            | SymbolicCommand::Laplace(x, _, _) = cmd
            {
                bindings.remove(x);
            } else if let SymbolicCommand::Solve(names) = cmd {
                for name in names {
                    bindings.remove(name);
                }
            }
        }
        let (mut result, mut domain_source) = self.operand.evaluate(bindings)?;
        let mut signs = HashMap::new();
        for (index, command) in self.commands.iter().enumerate() {
            result = match command {
                SymbolicCommand::Series(x, center, order) => {
                    if index + 1 != self.commands.len() {
                        return Err("series должен завершать цепочку команд".into());
                    }
                    let at = substitute_bounded(center, env)?.simplify()?;
                    let n = substitute_bounded(order, env)?
                        .simplify()?
                        .exact()
                        .filter(|v| v.d == 1 && (1..=13).contains(&v.n))
                        .ok_or("series: порядок остатка должен быть от 1 до 13")?;
                    domain_source.simplify()?;
                    return series::taylor(
                        &result,
                        x,
                        &at,
                        n.n as usize,
                        domain_source.collect_domain(),
                        self.native,
                    );
                }
                SymbolicCommand::Coeffs(x) => {
                    if index + 1 != self.commands.len() {
                        return Err("coeffs должен завершать цепочку символьных команд".into());
                    }
                    domain_source.simplify()?;
                    if self.native && env.contains_key(x) {
                        let expr = result.simplify()?;
                        return Ok(SymResult {
                            display: expr.to_string(),
                            expr: Some(expr),
                            column: None,
                            domain: domain_source.collect_domain(),
                        });
                    }
                    let entries = polynomial::entries(&result, x)?;
                    if self.native && entries.len() == 1 {
                        return Ok(SymResult {
                            display: entries[0].to_string(),
                            expr: Some(entries[0].clone()),
                            column: None,
                            domain: domain_source.collect_domain(),
                        });
                    }
                    return Ok(SymResult {
                        display: format!(
                            "[{}]",
                            entries
                                .iter()
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                                .join("; ")
                        ),
                        column: Some(entries),
                        expr: None,
                        domain: domain_source.collect_domain(),
                    });
                }
                SymbolicCommand::Laplace(input, output, inverse) => {
                    if index + 1 != self.commands.len() {
                        return Err("преобразование Лапласа должно завершать цепочку".into());
                    }
                    return laplace::transform(&result, input, output, *inverse);
                }
                SymbolicCommand::Partial(x) => polynomial::partial(&result, x)?,
                SymbolicCommand::Solve(names) => {
                    if index + 1 != self.commands.len() {
                        return Err("solve должен завершать цепочку команд".into());
                    }
                    if let SymExpr::Func(tag, rows) = &result {
                        if tag == "\0system" {
                            return linear::system(rows, names, &domain_source);
                        }
                    }
                    if names.len() != 1 {
                        return Err("solve: задайте систему столбцом уравнений".into());
                    }
                    let x = &names[0];
                    let mut answer = equations::solve(&result, &domain_source, x)?;
                    if let Some(sign) = signs.get(x) {
                        answer = equations::filter_roots(answer, x, *sign, &result, self.native)?;
                    }
                    if self.native {
                        if let Some(mut roots) = answer.column.take() {
                            forms::native_order(&mut roots)?;
                            answer = forms::root_result(x, roots.clone(), answer.domain)?;
                            answer.column = None;
                            let entries = polynomial::with_multiplicities(&result, x, &roots)?;
                            if entries.len() > 1 {
                                answer.expr = None;
                                answer.column = Some(entries);
                            }
                        }
                    }
                    return Ok(answer);
                }
                SymbolicCommand::Complex(polar) => {
                    if self.commands.len() != 1 {
                        return Err("комплексная форма требует отдельной команды".into());
                    }
                    return forms::complex(&result, *polar);
                }
                SymbolicCommand::Assume(x, constraint) => {
                    let prior = signs.entry(x.clone()).or_insert(*constraint);
                    *prior = prior.intersect(*constraint)?;
                    sign::rewrite(result.simplify()?, &signs).simplify()?
                }
                SymbolicCommand::Simplify => result.simplify()?,
                SymbolicCommand::Expand => result.expand()?,
                SymbolicCommand::Factor => polynomial::factor(&result)?,
                SymbolicCommand::Collect(x) => polynomial::collect(&result, x)?,
                SymbolicCommand::Substitute(replacements) => {
                    let replacements = replacements
                        .iter()
                        .map(|(name, value)| Ok((name.clone(), substitute_bounded(value, env)?)))
                        .collect::<Calc<HashMap<_, _>>>()?;
                    // A subsequent substitution consumes assumptions on the
                    // replaced symbol. Never discard the original denominator.
                    for (name, value) in &replacements {
                        if let Some(constraint) = signs.remove(name) {
                            let concrete = value.simplify()?;
                            if !self.native && !constraint.accepts(&concrete)? {
                                return Err(format!(
                                    "substitute: нарушено условие {}",
                                    constraint.condition(name)
                                ));
                            }
                            if concrete.has_any_var() {
                                return Err(
                                    "substitute: для переменной с условием знака задайте число"
                                        .into(),
                                );
                            }
                        }
                    }
                    domain_source = substitute_bounded(&domain_source, &replacements)?;
                    domain_source.simplify()?;
                    substitute_bounded(&result, &replacements)?
                }
            };
        }
        domain_source.simplify()?;
        let mut restrictions = Vec::new();
        domain_source.gather_domain(&mut restrictions);
        let mut domain = Vec::new();
        for (expr, constraint) in restrictions {
            if let SymExpr::Var(name) = expr {
                if let Some(sign) = signs.get_mut(name) {
                    *sign = sign.intersect(constraint)?;
                    continue;
                }
            }
            domain.push(constraint.condition(expr));
        }
        if !signs.is_empty() {
            result = sign::rewrite(result.simplify()?, &signs);
        }
        for (x, sign) in signs {
            domain.push(sign.condition(x));
        }
        domain.sort();
        domain.dedup();
        let result = result.simplify()?;
        Ok(SymResult {
            display: result.to_string(),
            expr: Some(result),
            column: None,
            domain,
        })
    }
}

fn substitute_bounded(expr: &SymExpr, env: &HashMap<String, SymExpr>) -> Calc<SymExpr> {
    fn count(
        expr: &SymExpr,
        env: Option<&HashMap<String, SymExpr>>,
        remaining: &mut usize,
        depth: usize,
    ) -> Calc<()> {
        if depth > 64 || *remaining == 0 {
            return Err("слишком большое выражение после символьной подстановки".into());
        }
        *remaining -= 1;
        match expr {
            SymExpr::Var(name) => {
                if let Some(replacement) = env.and_then(|values| values.get(name)) {
                    count(replacement, None, remaining, depth)?;
                }
            }
            SymExpr::Add(items) | SymExpr::Mul(items) | SymExpr::Func(_, items) => {
                for item in items {
                    count(item, env, remaining, depth + 1)?;
                }
            }
            SymExpr::Pow(base, exponent) => {
                count(base, env, remaining, depth + 1)?;
                count(exponent, env, remaining, depth + 1)?;
            }
            SymExpr::Exact(_) | SymExpr::Num(_) => {}
        }
        Ok(())
    }

    count(expr, Some(env), &mut 16_384, 0)?;
    Ok(expr.substitute_map(env))
}

impl SymbolicCommand {
    fn from_xml(node: Xml<'_, '_>) -> Calc<Self> {
        let mut fields = elements(node);
        let field = fields.next().ok_or("пустая символьная команда")?;
        if fields.next().is_some() {
            return Err("неверная структура символьной команды".into());
        }
        let args: Vec<_> = if named(field, ML, "sequence") {
            elements(field).take(34).collect()
        } else {
            vec![field]
        };
        let (keyword, args) = args.split_first().ok_or("пустая символьная команда")?;
        let keyword = identifier(*keyword).map_err(|_| "не задано символьное ключевое слово")?;
        match (keyword.as_str(), args) {
            ("simplify", []) => Ok(Self::Simplify),
            ("expand", []) => Ok(Self::Expand),
            ("coeffs", [var]) => Ok(Self::Coeffs(identifier(*var)?)),
            ("series", [var, order]) => {
                let (x, at) = if named(*var, ML, "apply") {
                    let parts = elements(*var).collect::<Vec<_>>();
                    let [op, id, value] = parts.as_slice() else {
                        return Err("series: ожидается x = точка".into());
                    };
                    if !named(*op, ML, "equal") {
                        return Err("series: ожидается x = точка".into());
                    }
                    (identifier(*id)?, from_ml_node(*value, 0)?)
                } else {
                    (identifier(*var)?, SymExpr::Num(0.))
                };
                Ok(Self::Series(x, at, from_ml_node(*order, 0)?))
            }
            ("parfrac", [var]) => Ok(Self::Partial(identifier(*var)?)),
            ("solve", args) if (1..=32).contains(&args.len()) => {
                let mut vars = Vec::new();
                for &v in args {
                    let name = identifier(v)?;
                    if vars.contains(&name) {
                        return Err("solve: неизвестная встречается дважды".into());
                    }
                    vars.push(name);
                }
                Ok(Self::Solve(vars))
            }
            ("rectangular", []) => Ok(Self::Complex(false)),
            ("polar", []) => Ok(Self::Complex(true)),
            ("assume", [condition]) if named(*condition, ML, "apply") => {
                let (name, constraint) = Sign::parse(*condition)?;
                Ok(Self::Assume(name, constraint))
            }
            ("laplace" | "invlaplace", [source, dest]) => Ok(Self::Laplace(
                identifier(*source)?,
                identifier(*dest)?,
                keyword == "invlaplace",
            )),
            ("laplace", [source]) => Ok(Self::Laplace(identifier(*source)?, "s".into(), false)),
            ("invlaplace", [source]) => Ok(Self::Laplace(identifier(*source)?, "t".into(), true)),
            ("factor", []) => Ok(Self::Factor),
            ("collect", [var]) => Ok(Self::Collect(identifier(*var)?)),
            ("substitute", equations) if (1..=32).contains(&equations.len()) => {
                let mut replacements = HashMap::with_capacity(equations.len());
                for &equation in equations {
                    let mut terms = elements(equation);
                    let operator = terms
                        .next()
                        .ok_or("substitute: ожидается имя = выражение")?;
                    let name = terms.next().ok_or("substitute: отсутствует имя")?;
                    let value = terms.next().ok_or("substitute: отсутствует выражение")?;
                    if !named(equation, ML, "apply")
                        || !named(operator, ML, "equal")
                        || terms.next().is_some()
                    {
                        return Err("substitute: ожидается имя = выражение".into());
                    }
                    let name = identifier(name)?;
                    if replacements.insert(name, from_ml_node(value, 0)?).is_some() {
                        return Err("substitute: имя встречается дважды".into());
                    }
                }
                Ok(Self::Substitute(replacements))
            }
            ("simplify" | "expand" | "substitute" | "factor" | "collect" | "coeffs", _) => Err(
                format!("неподдерживаемые аргументы символьной команды {keyword}"),
            ),
            _ => Err(format!(
                "символьная команда {keyword} пока не поддерживается"
            )),
        }
    }
}

fn from_ml_node(node: Xml<'_, '_>, depth: usize) -> Calc<SymExpr> {
    parse_operand(node, depth)?.plain()
}

fn parse_operand(node: Xml<'_, '_>, depth: usize) -> Calc<Operand> {
    if depth > 64 || node.tag_name().namespace() != Some(ML) {
        return Err("неподдерживаемое символьное выражение".into());
    }
    match kind(node) {
        "real" => {
            let txt = node.text().ok_or("пустое число")?.trim();
            SymExpr::literal(txt).map(Operand::Plain)
        }
        "imag" | "complex" => {
            let mut real = SymExpr::Num(0.);
            let mut imag = SymExpr::Num(0.);
            if kind(node) == "imag" {
                imag = SymExpr::literal(node.text().unwrap_or("").trim())?;
            } else {
                let mut parts = elements(node).peekable();
                if parts.peek().is_some_and(|&n| named(n, ML, "real")) {
                    real = from_ml_node(parts.next().unwrap(), depth + 1)?;
                }
                if parts.peek().is_some_and(|&n| named(n, ML, "imag")) {
                    imag = SymExpr::literal(parts.next().unwrap().text().unwrap_or("").trim())?;
                }
                if parts.next().is_some() {
                    return Err("неверное комплексное число".into());
                }
            }
            Ok(Operand::Plain(SymExpr::Func(
                "complex".into(),
                vec![real, imag],
            )))
        }
        "id" => Ok(Operand::Plain(SymExpr::var(identifier(node)?))),
        "parens" | "eval" => {
            let child = elements(node).next().ok_or("пустое символьное выражение")?;
            parse_operand(child, depth + 1)
        }
        "symEval" => {
            let mut children = elements(node);
            let child = children.next().ok_or("пустое символьное выражение")?;
            if children.any(|node| !named(node, ML, "symResult")) {
                return Err("вложенные символьные команды пока не поддерживаются".into());
            }
            parse_operand(child, depth + 1)
        }
        "apply" => {
            let mut items = elements(node);
            let op = items.next().ok_or("нет операции")?;
            if op.tag_name().namespace() != Some(ML) {
                return Err("неподдерживаемое пространство имён оператора".into());
            }
            if matches!(kind(op), "derivative" | "integral" | "limit") {
                return calculus::Operator::parse(node, depth);
            }
            let mut args = Vec::new();
            for item in items {
                if named(item, ML, "sequence") {
                    for sub in elements(item) {
                        args.push(parse_operand(sub, depth + 1)?);
                    }
                } else {
                    args.push(parse_operand(item, depth + 1)?);
                }
            }
            let op_name = if named(op, ML, "id") {
                identifier(op)?
            } else {
                kind(op).to_owned()
            };
            Operand::call(op_name, args)
        }
        other => Err(format!("символьный движок пока не поддерживает <{other}>")),
    }
}

fn application(op_name: String, args: Vec<SymExpr>) -> SymExpr {
    match (op_name.as_str(), args.as_slice()) {
        ("plus", [a, b]) => SymExpr::add(a.clone(), b.clone()),
        ("minus", [a, b]) => SymExpr::sub(a.clone(), b.clone()),
        ("neg" | "minus", [a]) => SymExpr::neg(a.clone()),
        ("mult" | "scale", [a, b]) => SymExpr::mul(a.clone(), b.clone()),
        ("div", [a, b]) => SymExpr::div(a.clone(), b.clone()),
        ("pow", [a, b]) => SymExpr::pow(a.clone(), b.clone()),
        ("equal", [a, b]) => SymExpr::sub(a.clone(), b.clone()),
        ("absval", [a]) => SymExpr::Func("abs".into(), vec![a.clone()]),
        _ => SymExpr::Func(op_name, args),
    }
}

pub fn eval_symbolic(expr: &SymExpr, env: &HashMap<String, SymExpr>) -> Calc<SymResult> {
    let substituted = expr.substitute_map(env);
    let domain = substituted.collect_domain();
    if let SymExpr::Func(name, args) = &substituted {
        if name == "ssolve" {
            let [eq, SymExpr::Var(var)] = args.as_slice() else {
                return Err("ssolve требует уравнение и переменную: ssolve(expr, x)".into());
            };
            let roots = eq.solve(var)?;
            let display = if roots.len() == 1 {
                format!("{var} = {}", roots[0])
            } else {
                let list: Vec<String> = roots.iter().map(ToString::to_string).collect();
                format!("{var} ∈ {{{}}}", list.join("; "))
            };
            return Ok(SymResult {
                display,
                expr: (roots.len() == 1).then(|| roots[0].clone()),
                column: Some(roots),
                domain,
            });
        }
    }
    let simplified = substituted.simplify()?;
    let display = simplified.to_string();
    Ok(SymResult {
        display,
        expr: Some(simplified),
        column: None,
        domain,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_commands_preserve_coefficients_and_domains() {
        let xml =
            roxmltree::Document::parse(include_str!("../fixtures/symbolic-exact.xmcd")).unwrap();
        let results = xml
            .descendants()
            .filter(|&node| named(node, ML, "symEval"))
            .map(|node| {
                SymbolicProgram::from_xml(node)
                    .unwrap()
                    .evaluate(&HashMap::new())
                    .unwrap()
                    .to_string()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            results,
            [
                "1/2",
                "2·x / 3 + x^2 + 1/9",
                "1  [y ≠ 0]",
                "x^(-1/2)  [x > 0]",
                "0  [y ≠ 0]",
                "5/2",
                "1/10000000000000",
                "1",
                "1  [x − 1 ≠ 0]"
            ]
        );
    }

    #[test]
    fn cancelled_denominators_are_checked_after_substitution() {
        let xml =
            roxmltree::Document::parse(include_str!("../fixtures/symbolic-exact.xmcd")).unwrap();
        let env = HashMap::from([("y".to_string(), SymExpr::Num(0.))]);
        for i in [2, 4] {
            let node = xml
                .descendants()
                .filter(|&node| named(node, ML, "symEval"))
                .nth(i)
                .unwrap();
            let e = SymbolicProgram::from_xml(node)
                .unwrap()
                .evaluate(&env)
                .unwrap_err();
            assert!(e.contains("деление на ноль"), "{e}");
        }
    }

    #[test]
    fn cross_cancel_before_multiplication_and_report_overflow() {
        let huge = SymExpr::literal(&i128::MAX.to_string()).unwrap();
        let a = SymExpr::div(huge.clone(), SymExpr::Num(7.));
        let b = SymExpr::div(SymExpr::Num(7.), huge.clone());
        assert_eq!(SymExpr::mul(a, b).simplify().unwrap(), SymExpr::Num(1.));
        assert!(SymExpr::add(huge.clone(), SymExpr::Num(1.))
            .simplify()
            .is_err());
        assert!(SymExpr::pow(huge, SymExpr::Num(2.)).simplify().is_err());
        assert!(SymExpr::literal("170141183460469231731687303715884105728").is_err());
        assert_eq!(
            SymExpr::literal("9007199254740991").unwrap().to_string(),
            "9007199254740991"
        );
    }

    #[test]
    fn rational_roots_and_real_domain() {
        let ratio = |n, d| SymExpr::div(SymExpr::Num(n), SymExpr::Num(d));
        let sqrt = |x| SymExpr::Func("sqrt".into(), vec![x]);
        assert_eq!(sqrt(ratio(4., 9.)).simplify().unwrap().to_string(), "2/3");
        assert!(sqrt(ratio(-1., 3.)).simplify().is_err());
        assert!(SymExpr::pow(SymExpr::Num(0.), ratio(-1., 2.))
            .simplify()
            .is_err());
        assert!(SymExpr::pow(SymExpr::Num(-4.), ratio(-1., 2.))
            .simplify()
            .is_err());
        assert_eq!(
            SymExpr::pow(SymExpr::var("x"), ratio(1., 2.)).collect_domain(),
            vec!["x ≥ 0"]
        );
        assert_eq!(
            SymExpr::pow(ratio(-2., 3.), SymExpr::Num(-3.))
                .simplify()
                .unwrap()
                .to_string(),
            "-27/8"
        );
    }

    mod symbolic_analysis {
        use super::*;

        const CALC: &str = include_str!("../fixtures/symbolic-calculus.xmcd");
        const RATIONAL: &str = include_str!("../fixtures/symbolic-rational.xmcd");
        const FORMS: &str = include_str!("../fixtures/symbolic-forms.xmcd");
        const TRANSFORMS: &str = include_str!("../fixtures/symbolic-laplace.xmcd");
        const LIMITS: &str = include_str!("../fixtures/symbolic-limits.xmcd");

        fn program(sheet: &str, id: usize) -> SymbolicProgram {
            let doc = roxmltree::Document::parse(sheet).unwrap();
            let node = doc
                .descendants()
                .filter(|&v| named(v, ML, "symEval"))
                .nth(id - 1)
                .unwrap();
            SymbolicProgram::from_xml(node).unwrap()
        }
        fn base(operand: &Operand) -> &SymExpr {
            match operand {
                Operand::Plain(expr) => expr,
                Operand::Bind(_, body) => base(body),
                Operand::Call(..) => panic!("expected a single plain expression"),
            }
        }

        fn value(sheet: &str, id: usize) -> String {
            program(sheet, id)
                .evaluate(&HashMap::new())
                .unwrap()
                .to_string()
        }

        #[test]
        fn native_series_counts_from_leading_power() {
            let series = include_str!("../fixtures/mathcad15-sym-092/series.xmcd");
            assert_eq!(value(series, 2), "x − x^3 / 6 + O(x^4)");
            assert_eq!(value(series, 6), "1 + x + O(x^2)");
            assert!(value(series, 14).contains("(x − 1)^5 / 5 + O((x − 1)^6)"));
            assert_eq!(value(series, 16), "x^2 + x^3 + O(x^4)");
        }

        #[test]
        fn native_assume_boundary_and_arrow_scope() {
            let manual = include_str!("../fixtures/mathcad15-sym-092/manual92.xmcd");
            assert_eq!(value(manual, 3), "x ∈ {4·i; −4·i}");
            assert_eq!(value(manual, 4), "x ∈ {i; −i}");
            assert_eq!(value(manual, 7), "x = 2");
            assert_eq!(value(manual, 9), "0");
            assert!(program(manual, 10).evaluate(&HashMap::new()).is_err());
            assert_eq!(value(manual, 11), "0");
            let roots = include_str!("../fixtures/mathcad15-sym-092/roots.xmcd");
            assert_eq!(value(roots, 13), "x ∈ {2; -2}");
            let repeat = include_str!("../fixtures/mathcad15-sym-092/repeated.xmcd");
            for (i, n) in [(1, 4), (2, 4), (3, 2)] {
                let col = program(repeat, i)
                    .evaluate(&HashMap::new())
                    .unwrap()
                    .column
                    .unwrap();
                assert_eq!(col.len(), n);
                assert_eq!(col[0], col[1]);
                if n == 4 {
                    assert_eq!(col[2], col[3]);
                    assert_ne!(col[0], col[2]);
                }
            }
        }

        #[test]
        fn branches_intersect_domains_without_guessing_a_sign() {
            const BRANCHES: &str = include_str!("../fixtures/symbolic-branches.xmcd");
            let mut conflict = program(BRANCHES, 1);
            conflict.commands.extend(program(BRANCHES, 5).commands);
            assert!(conflict
                .evaluate(&HashMap::new())
                .unwrap_err()
                .contains("противоречивые"));
            let half = SymExpr::div(SymExpr::Num(1.), SymExpr::Num(2.));
            let x = SymExpr::var("x");
            let radical = SymExpr::pow(SymExpr::pow(x.clone(), SymExpr::Num(2.)), half);
            assert!(radical.collect_domain().is_empty());
            assert_eq!(radical.simplify().unwrap().to_string(), "abs(x)");
            assert_eq!(value(BRANCHES, 8), "1  [x > 0]");
            assert_eq!(value(BRANCHES, 10), "abs(x)  [x ≠ 0]");
        }

        #[test]
        fn nested_scopes_and_directional_limits() {
            const SHEET: &str = include_str!("../fixtures/symbolic-nested.xmcd");
            let env = HashMap::from([
                ("x".into(), SymExpr::Num(7.)),
                ("t".into(), SymExpr::Num(9.)),
            ]);
            for (i, expected) in ["−∞", "∞", "∞", "6·x", "1", "4·x", "2", "-1", "1"]
                .iter()
                .enumerate()
            {
                let p = program(SHEET, i + 1);
                let mut free = HashSet::new();
                p.collect_vars(&mut free);
                assert!(free.is_empty());
                assert_eq!(
                    &p.evaluate(&env).unwrap().to_string(),
                    expected,
                    "region {}",
                    i + 1
                );
            }
            let legacy = SHEET.replace(
                "</m:lambda><m:real>0</m:real>",
                "</m:lambda><m:point><m:real>0</m:real></m:point>",
            );
            assert_ne!(legacy, SHEET);
            assert_eq!(value(&legacy, 1), "−∞");
            assert_eq!(value(&legacy, 2), "∞");
            let both = SHEET.replace(" direction=\"left\"", "");
            assert!(program(&both, 8)
                .evaluate(&env)
                .unwrap_err()
                .contains("различны"));
        }

        #[test]
        fn analytic_series_and_removable_limits() {
            assert_eq!(
                value(CALC, 1),
                "x − x^3 / 6 + x^5 / 120 − x^7 / 5040 + O(x^8)"
            );
            assert_eq!(
                value(CALC, 2),
                "1 + x + x^2 / 2 + x^3 / 6 + x^4 / 24 + x^5 / 120 + O(x^6)"
            );
            assert_eq!(
                value(CALC, 3),
                "x − 1 − (x − 1)^2 / 2 + (x − 1)^3 / 3 − (x − 1)^4 / 4 + O((x − 1)^5)  [x > 0]"
            );
            assert_eq!(
                value(CALC, 15),
                "1 + x / 2 − x^2 / 8 + x^3 / 16 − 5·x^4 / 128 + O(x^5)  [1 + x ≥ 0]"
            );
            for (id, expected) in [(5, "2"), (6, "1"), (7, "1/2")] {
                assert_eq!(value(CALC, id), expected);
            }
            for (id, expected) in [
                (1, "3/2"),
                (2, "0"),
                (3, "−∞"),
                (4, "sin(1)"),
                (6, "1"),
                (8, "1"),
            ] {
                assert_eq!(value(LIMITS, id), expected);
            }
            let mut pole = program(CALC, 6);
            let Operand::Bind(_, body) = &mut pole.operand else {
                panic!()
            };
            **body = Operand::Plain(SymExpr::div(SymExpr::Num(1.), SymExpr::var("x")));
            assert!(pole
                .evaluate(&HashMap::new())
                .unwrap_err()
                .contains("полюс"));
        }

        #[test]
        fn derivatives_and_antiderivatives_are_consistent() {
            for (id, text) in [
                (8, "120·x^3"),
                (9, "2·x·cos(x^2)"),
                (11, "8/3"),
                (13, "ln(abs(x))  [x ≠ 0]"),
            ] {
                assert_eq!(value(CALC, id), text);
            }
            for id in [10, 12, 14] {
                let p = program(CALC, id);
                let primitive = p.evaluate(&HashMap::new()).unwrap().expr.unwrap();
                assert_eq!(
                    primitive.diff("x").unwrap(),
                    base(&p.operand).simplify().unwrap()
                );
            }
            let mut poles = program(RATIONAL, 9);
            let Operand::Bind(calculus::Operator::Integral(_, bounds), _) = &mut poles.operand
            else {
                panic!("expected a definite integral");
            };
            *bounds = Some((SymExpr::Num(-2.), SymExpr::Num(2.)));
            assert!(poles
                .evaluate(&HashMap::new())
                .unwrap_err()
                .contains("полюс"));
        }

        #[test]
        fn partial_fractions_preserve_exact_values() {
            for id in 1..=4 {
                let p = program(RATIONAL, id);
                let result = p.evaluate(&HashMap::new()).unwrap();
                assert!(!result.domain.is_empty());
                for k in [-4., -2., 2., 3., 5.] {
                    let at = |e: &SymExpr| e.substitute("x", &SymExpr::Num(k)).simplify().unwrap();
                    assert_eq!(at(base(&p.operand)), at(result.expr.as_ref().unwrap()));
                }
            }
        }

        #[test]
        fn rank_pivots_and_nonunique_systems() {
            assert_eq!(value(RATIONAL, 6), "x = 1/3, y = 1/3");
            assert_eq!(value(RATIONAL, 7), "x = 1, y = 2, z = 3");
            let q = |x| SymExpr::Num(x).exact().unwrap();
            let row = vec![q(1.), q(2.), q(3.)];
            assert!(linear::solve(vec![row.clone(), row.clone()], 2)
                .unwrap_err()
                .contains("бесконечно"));
            assert!(linear::solve(vec![row, vec![q(1.), q(2.), q(4.)]], 2)
                .unwrap_err()
                .contains("несовместна"));
        }

        #[test]
        fn signs_complex_quadrants_and_exclusions() {
            assert_eq!(value(FORMS, 2), "−x  [x < 0]");
            assert_eq!(value(FORMS, 3), "11 + 2·i");
            assert_eq!(value(FORMS, 4), "i");
            assert_eq!(value(FORMS, 5), "sqrt(2)·exp(i·(3π/4))");
            assert_eq!(value(FORMS, 8), "x ∈ {−i; i}");
            assert_eq!(value(FORMS, 9), "x = 2  [x ≠ 0]");
        }

        #[test]
        fn laplace_round_trip_and_convergence() {
            for id in 1..=5 {
                let p = program(TRANSFORMS, id);
                let f = p.evaluate(&HashMap::new()).unwrap();
                assert_eq!(f.domain.len(), 1);
                let inverse = laplace::transform(f.expr.as_ref().unwrap(), "s", "x", true).unwrap();
                assert_eq!(inverse.expr.unwrap(), base(&p.operand).simplify().unwrap());
            }
            assert_eq!(value(TRANSFORMS, 6), "−exp(−x) + 1  [x ≥ 0]");
        }
    }

    #[test]
    fn native_polynomial_commands_and_domains() {
        let xml =
            roxmltree::Document::parse(include_str!("../fixtures/symbolic-factor.xmcd")).unwrap();
        let results = xml
            .descendants()
            .filter(|&node| named(node, ML, "symEval"))
            .map(|node| {
                SymbolicProgram::from_xml(node)
                    .unwrap()
                    .evaluate(&HashMap::new())
                    .unwrap()
                    .to_string()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            results,
            [
                "(x − 2)·(x − 3)",
                "(2·x + 1)·(x − 1)^2",
                "(2·x + 1)·(2·x − 1) / 6",
                "−3·x^2 + 2·x^3 + 1",
                "(x − 2)·(x − 3)  [x ≠ 0]",
                "x^2 + 1",
                "(x + 1)·(x − 1)·(x^2 + 1)",
                "−5·x + x^2 + 6",
                "[1; 0; -3; 2]",
                "[-1/6; 0; 2/3]"
            ]
        );
    }

    #[test]
    fn polynomial_limits_and_degenerate_cases() {
        let x = SymExpr::var("x");
        let num = SymExpr::Num;
        let factor = |e| polynomial::factor(&e);
        for n in [0., 1., -5.] {
            assert_eq!(factor(num(n)).unwrap(), num(n));
        }
        assert!(factor(SymExpr::pow(x.clone(), num(13.))).is_err());
        let linear = SymExpr::add(x.clone(), SymExpr::var("y"));
        assert_eq!(factor(linear.clone()).unwrap(), linear);
        assert!(factor(SymExpr::div(num(1.), x.clone())).is_err());
        let repeated = SymExpr::pow(x.clone(), num(12.));
        assert_eq!(factor(repeated.clone()).unwrap(), repeated);
        let expr = SymExpr::mul(num(-6.), SymExpr::sub(SymExpr::pow(x.clone(), num(2.)), x));
        assert_eq!(
            factor(expr.clone()).unwrap().expand().unwrap(),
            expr.expand().unwrap()
        );
    }

    #[test]
    fn native_commands_match_mathcad_results() {
        let xml = roxmltree::Document::parse(include_str!("../fixtures/mathcad15-symbolic.xmcd"))
            .unwrap();
        let mut expected_count = 0;
        for node in xml.descendants().filter(|&node| named(node, ML, "symEval")) {
            let region = node.parent().unwrap().parent().unwrap();
            let mut env = HashMap::from([("n".into(), SymExpr::Num(3.))]);
            if region.attribute("region-id") == Some("7") {
                env.insert("x".into(), SymExpr::Num(7.));
            }
            let program = SymbolicProgram::from_xml(node).unwrap();
            let actual = program.evaluate(&env).unwrap().expr.unwrap();
            let result = elements(node)
                .find(|&node| named(node, ML, "symResult"))
                .unwrap();
            let expected = from_ml_node(elements(result).next().unwrap(), 0).unwrap();
            assert_eq!(
                actual,
                expected.simplify().unwrap(),
                "region {:?}",
                region.attribute("region-id")
            );
            expected_count += 1;
        }
        assert_eq!(expected_count, 6);
    }

    #[test]
    fn rejects_unknown_commands_and_modifiers_even_with_saved_results() {
        for (command, expected) in [
            ("<id>unknown</id>", "команда unknown пока не поддерживается"),
            (
                "<sequence><id>simplify</id><id>trig</id></sequence>",
                "аргументы символьной команды simplify",
            ),
        ] {
            let source = format!(
                r#"<symEval xmlns="{ML}"><real>2</real><command>{command}</command><symResult><real>2</real></symResult></symEval>"#
            );
            let xml = roxmltree::Document::parse(&source).unwrap();
            let error = SymbolicProgram::from_xml(xml.root_element()).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn simplifies_expands_differentiates_and_solves_symbolically() {
        // expand((x + 1)^2) -> x^2 + 2·x + 1
        let sq = SymExpr::pow(
            SymExpr::add(SymExpr::var("x"), SymExpr::Num(1.0)),
            SymExpr::Num(2.0),
        );
        let exp = sq.expand().unwrap();
        assert_eq!(exp.to_string(), "2·x + x^2 + 1");

        // diff(x^3 + 2*x, x) -> 3*x^2 + 2
        let poly = SymExpr::add(
            SymExpr::pow(SymExpr::var("x"), SymExpr::Num(3.0)),
            SymExpr::mul(SymExpr::Num(2.0), SymExpr::var("x")),
        );
        let d = poly.diff("x").unwrap();
        assert_eq!(d.to_string(), "3·x^2 + 2");

        // solve(2*x - 6, x) -> x = 3
        let lin = SymExpr::sub(
            SymExpr::mul(SymExpr::Num(2.0), SymExpr::var("x")),
            SymExpr::Num(6.0),
        );
        let roots = lin.solve("x").unwrap();
        assert_eq!(roots, vec![SymExpr::Num(3.0)]);

        // solve(x^2 - 5*x + 6, x) -> 2, 3
        let quad = SymExpr::Add(vec![
            SymExpr::pow(SymExpr::var("x"), SymExpr::Num(2.0)),
            SymExpr::mul(SymExpr::Num(-5.0), SymExpr::var("x")),
            SymExpr::Num(6.0),
        ]);
        let qroots = quad.solve("x").unwrap();
        assert_eq!(qroots, vec![SymExpr::Num(2.0), SymExpr::Num(3.0)]);
    }

    #[test]
    fn preserves_domain_constraints_on_simplification() {
        // (x / x) -> 1, domain: [x ≠ 0]
        let expr = SymExpr::div(SymExpr::var("x"), SymExpr::var("x"));
        let res = eval_symbolic(&expr, &HashMap::new()).unwrap();
        assert_eq!(res.display, "1");
        assert_eq!(res.domain, vec!["x ≠ 0"]);

        // ln(x) -> domain: [x > 0]
        let log_expr = SymExpr::Func("ln".into(), vec![SymExpr::var("x")]);
        let res2 = eval_symbolic(&log_expr, &HashMap::new()).unwrap();
        assert_eq!(res2.domain, vec!["x > 0"]);
    }
}
