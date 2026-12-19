//! Convert a completed symbolic result only at a numeric worksheet boundary.
//! Never parse localized display text or trust a saved symResult.
use super::{Calc, SymExpr as E, SymResult};
use crate::{
    eval::{Datum, Matrix},
    value::Value,
};
use std::sync::Arc;

impl SymResult {
    pub(crate) fn numeric(&self, row: bool) -> Calc<Datum> {
        if !self.domain.is_empty() {
            return Err(format!(
                "для численного результата проверьте условия: {}",
                self.domain.join(", ")
            ));
        }
        if let Some(column) = &self.column {
            let entries = column.iter().map(value).collect::<Calc<Vec<_>>>()?;
            return Ok(Datum::Matrix(Arc::new(Matrix::from_values(
                if row { 1 } else { entries.len() },
                if row { entries.len() } else { 1 },
                entries,
            )?)));
        }
        let expr = self
            .expr
            .as_ref()
            .ok_or("символьный ответ не задаёт числовое значение")?;
        Ok(value(expr)?.into())
    }
}

fn value(expr: &E) -> Calc<Value> {
    if let Some(n) = expr.number() {
        return Value::scalar(n);
    }
    match expr {
        E::Add(args) | E::Mul(args) => {
            let (op, initial) = if matches!(expr, E::Add(_)) {
                ("plus", 0.)
            } else {
                ("mult", 1.)
            };
            args.iter()
                .try_fold(Value::scalar(initial)?, |a, b| a.binary(op, value(b)?))
        }
        E::Pow(base, power) => value(base)?.binary("pow", value(power)?),
        E::Func(name, args) => match (name.as_str(), args.as_slice()) {
            ("complex", [a, b]) => {
                Value::complex(value(a)?.real_scalar()?, value(b)?.real_scalar()?)
            }
            ("sqrt" | "abs" | "exp" | "ln" | "sin" | "cos" | "tan" | "sinh" | "cosh", [arg]) => {
                value(arg)?.unary(name)
            }
            _ => Err(format!("нет численного значения символьной функции {name}")),
        },
        E::Var(name) => Err(format!(
            "в символьном ответе осталось имя {name} без численного значения"
        )),
        E::Num(_) | E::Exact(_) => unreachable!("numeric literal handled above"),
    }
}
