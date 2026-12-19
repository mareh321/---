//! Real sign constraints. Intersect possible signs before removing an absolute
//! value. A nonzero value alone does not determine the branch.
use super::{
    elements, from_ml_node, identifier, kind, named, Calc, HashMap, SymExpr as E, Xml, ML,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Sign(u8);

const NEG: u8 = 1;
const ZERO: u8 = 2;
const POS: u8 = 4;
const ANY: Sign = Sign(NEG | ZERO | POS);

impl Sign {
    pub(super) const POSITIVE: Self = Self(POS);
    pub(super) const NONNEGATIVE: Self = Self(POS | ZERO);
    pub(super) const NONZERO: Self = Self(POS | NEG);

    pub(super) fn parse(condition: Xml<'_, '_>) -> Calc<(String, Self)> {
        let terms = elements(condition).collect::<Vec<_>>();
        let [op, lhs, rhs] = terms.as_slice() else {
            return Err("assume: ожидается сравнение переменной с нулём".into());
        };
        if op.tag_name().namespace() != Some(ML) || elements(*op).next().is_some() {
            return Err("assume: неверный знак сравнения".into());
        }
        let (var, zero, reverse) = if named(*lhs, ML, "id") {
            (*lhs, *rhs, false)
        } else {
            (*rhs, *lhs, true)
        };
        if from_ml_node(zero, 0)? != E::Num(0.) {
            return Err("assume: ожидается сравнение переменной с нулём".into());
        }
        let (greater, less) = if reverse { (NEG, POS) } else { (POS, NEG) };
        let bits = match kind(*op) {
            "greaterThan" => greater,
            "lessThan" => less,
            "greaterOrEqual" => greater | ZERO,
            "lessOrEqual" => less | ZERO,
            "notEqual" => POS | NEG,
            _ => return Err("assume: неизвестное условие знака".into()),
        };
        Ok((identifier(var)?, Self(bits)))
    }

    pub(super) fn intersect(self, other: Self) -> Calc<Self> {
        let bits = self.0 & other.0;
        if bits == 0 {
            return Err(
                "assume: противоречивые условия знака или нарушение области определения".into(),
            );
        }
        Ok(Self(bits))
    }

    pub(super) fn condition(self, expr: impl std::fmt::Display) -> String {
        let op = match self.0 {
            NEG => "<",
            POS => ">",
            ZERO => "=",
            b if b == NEG | ZERO => "≤",
            b if b == POS | ZERO => "≥",
            b if b == POS | NEG => "≠",
            _ => unreachable!("only explicit sign constraints are printed"),
        };
        format!("{expr} {op} 0")
    }

    fn combine(self, rhs: Self, product: bool) -> Self {
        let mut result = 0;
        for a in [NEG, ZERO, POS] {
            for b in [NEG, ZERO, POS] {
                if self.0 & a == 0 || rhs.0 & b == 0 {
                    continue;
                }
                result |= if product {
                    if a == ZERO || b == ZERO {
                        ZERO
                    } else if a == b {
                        POS
                    } else {
                        NEG
                    }
                } else if a == ZERO {
                    b
                } else if b == ZERO || a == b {
                    a
                } else {
                    ANY.0
                };
            }
        }
        Self(result)
    }
}

// In a quadratic root, compare |a| and |b| sqrt(c) by their
// rational squares. If the comparison overflows, keep the sign unknown.
fn shifted_radical(args: &[E]) -> Option<Sign> {
    let [first, second] = args else {
        return None;
    };
    let (a, term) = if let Some(q) = first.exact() {
        (q, second)
    } else {
        (second.exact()?, first)
    };
    let (b, root) = match term {
        E::Mul(v) => {
            let [scale, root] = v.as_slice() else {
                return None;
            };
            (scale.exact()?, root)
        }
        _ => (E::Num(1.).exact()?, term),
    };
    let E::Func(f, parts) = root else {
        return None;
    };
    if f != "sqrt" || parts.len() != 1 {
        return None;
    }
    let c = parts[0].exact()?;
    if c.n < 0 || a.n.signum() == b.n.signum() {
        return None;
    }
    let difference = a.mul(a).ok()?.sub(b.mul(b).ok()?.mul(c).ok()?).ok()?;
    let n = match difference.n.cmp(&0) {
        std::cmp::Ordering::Greater => a.n,
        std::cmp::Ordering::Less => b.n,
        std::cmp::Ordering::Equal => 0,
    };
    Some(Sign(if n < 0 {
        NEG
    } else if n > 0 {
        POS
    } else {
        ZERO
    }))
}

fn infer(e: &E, known: &HashMap<String, Sign>) -> Sign {
    if let Some(n) = e.number() {
        return Sign(if n < 0. {
            NEG
        } else if n > 0. {
            POS
        } else {
            ZERO
        });
    }
    match e {
        E::Var(x) => known.get(x).copied().unwrap_or(ANY),
        E::Add(args) => shifted_radical(args).unwrap_or_else(|| {
            args.iter()
                .fold(Sign(ZERO), |a, b| a.combine(infer(b, known), false))
        }),
        E::Mul(args) => args
            .iter()
            .fold(Sign(POS), |a, b| a.combine(infer(b, known), true)),
        E::Pow(base, exp) => match exp.exact() {
            Some(q) if q.d == 1 && q.n % 2 == 0 => Sign::NONNEGATIVE,
            Some(q) if q.d == 1 => infer(base, known),
            _ => ANY,
        },
        E::Func(f, args)
            if args.len() == 1
                && (f == "exp" || f == "sqrt" && args[0].exact().is_some_and(|q| q.n > 0)) =>
        {
            Sign::POSITIVE
        }
        E::Func(f, args) if args.len() == 1 && matches!(f.as_str(), "sqrt" | "abs") => {
            Sign::NONNEGATIVE
        }
        _ => ANY,
    }
}

pub(super) fn nonnegative(e: &E) -> bool {
    infer(e, &HashMap::new()).0 & NEG == 0
}

pub(super) fn rewrite(e: E, known: &HashMap<String, Sign>) -> E {
    let visit = |v| rewrite(v, known);
    match e {
        E::Func(name, args) if name == "abs" && args.len() == 1 => {
            let arg = visit(args.into_iter().next().unwrap());
            let sign = infer(&arg, known);
            if sign.0 & NEG == 0 {
                arg
            } else if sign.0 & POS == 0 {
                E::neg(arg)
            } else {
                E::Func(name, vec![arg])
            }
        }
        E::Func(name, args) => E::Func(name, args.into_iter().map(visit).collect()),
        E::Add(args) => E::Add(args.into_iter().map(visit).collect()),
        E::Mul(args) => E::Mul(args.into_iter().map(visit).collect()),
        E::Pow(a, b) => E::pow(visit(*a), visit(*b)),
        other => other,
    }
}

// Keep a root only when its sign is proved. A floating-point approximation
// near zero must not decide a strict inequality.
impl Sign {
    pub(super) fn accepts(self, root: &E) -> Calc<bool> {
        if matches!(root,E::Func(f,_) if f=="complex") {
            return Ok(self == Self::NONZERO);
        }
        let possible = infer(root, &HashMap::new());
        if possible.0 & self.0 == 0 {
            return Ok(false);
        }
        if possible.0 & self.0 == possible.0 {
            return Ok(true);
        }
        Err("solve: знак корня не установлен, уточните параметры".into())
    }
}
